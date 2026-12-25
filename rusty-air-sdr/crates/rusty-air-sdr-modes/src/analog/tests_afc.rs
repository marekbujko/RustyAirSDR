// SPDX-License-Identifier: GPL-3.0-or-later
//! The fine tuning (AFC) of the FM broadcast receiver.

use super::wfm_afc::Afc;
use super::*;
use rusty_air_sdr_core::{Complex32, Generator, Receiver, RetuneRequest, RxOutput};

/// The test signal moved by `shift` Hz, at 240 kHz.
fn shifted(shift: f64, secs: f64) -> Vec<Complex32> {
    let mut g = FmGenerator::new(FmGenConfig::default());
    let mut v = vec![Complex32::default(); (secs * FM_RATE) as usize];
    for c in v.chunks_mut(4096) {
        g.generate(c);
    }
    for (i, s) in v.iter_mut().enumerate() {
        let p = std::f64::consts::TAU * shift * i as f64 / FM_RATE;
        *s *= Complex32::new(p.cos() as f32, p.sin() as f32);
    }
    v
}

/// The retune requests of the receiver over `x`.
fn asks(rx: &mut WfmReceiver, x: &[Complex32]) -> Vec<RetuneRequest> {
    let mut v = Vec::new();
    for c in x.chunks(4096) {
        let mut out = RxOutput::default();
        rx.process(c, &mut out);
        v.extend(out.retune);
    }
    v
}

#[test]
fn fm_afc_moves_onto_a_carrier_off_the_channel() {
    let mut rx = WfmReceiver::new();
    rx.set_tuning(100e6, 1000.0);
    let a = asks(&mut rx, &shifted(15_000.0, 1.5));
    let [RetuneRequest::Offset(o)] = a[..] else {
        panic!("not one retune: {a:?}");
    };
    assert!((o - 16_000.0).abs() < 300.0, "moved to {o}");
}

/// The engine makes the move: the station stays locked and gives its RDS name.
#[test]
fn fm_afc_keeps_the_pilot_and_rds_over_its_move() {
    let x = shifted(20_000.0, 8.0);
    let mut rx = WfmReceiver::new();
    rx.set_tuning(100e6, 0.0);
    let (mut at, mut moves, mut name) = (0.0f64, 0, false);
    for (i, c) in x.chunks(2400).enumerate() {
        let iq: Vec<Complex32> = c
            .iter()
            .enumerate()
            .map(|(k, v)| {
                let n = (i * 2400 + k) as f64;
                let p = -std::f64::consts::TAU * (at * n / FM_RATE).fract();
                v * Complex32::new(p.cos() as f32, p.sin() as f32)
            })
            .collect();
        let mut out = RxOutput::default();
        rx.process(&iq, &mut out);
        name |= out.decodes.iter().any(|d| d.summary.contains("ONAIR RS"));
        if let Some(RetuneRequest::Offset(o)) = out.retune {
            (at, moves) = (o, moves + 1);
            rx.set_tuning(100e6, o);
        }
        if i > 150 {
            assert!(rx.pilot_locked(), "unlocked at block {i}");
        }
    }
    assert_eq!(moves, 1);
    assert!(name, "no RDS name");
}

#[test]
fn fm_afc_keeps_a_carrier_in_tune_and_can_be_off() {
    let mut rx = WfmReceiver::new();
    assert!(asks(&mut rx, &shifted(1_000.0, 1.5)).is_empty());
    let mut rx = WfmReceiver::new();
    rx.set_param("afc", "false").unwrap();
    assert!(rx.set_param("afc", "maybe").is_err());
    assert!(asks(&mut rx, &shifted(20_000.0, 1.5)).is_empty());
    rx.reset();
    assert_eq!(
        rx.params()
            .iter()
            .find(|p| p.key == "afc")
            .map(|p| p.value.as_str()),
        Some("false")
    );
    assert_eq!(rx.station_width(), Some(200_000.0));
}

#[test]
fn fm_afc_does_not_follow_noise() {
    let mut s = 7u64;
    let x: Vec<Complex32> = (0..360_000)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            // Gaussian noise (Box-Muller): a Rayleigh envelope
            let u = ((s & 0xffff_ffff) as f32 + 0.5) / 4_294_967_296.0;
            let v = (s >> 32) as f32 / 4_294_967_296.0;
            Complex32::from_polar(0.1 * (-2.0 * u.ln()).sqrt(), std::f32::consts::TAU * v)
        })
        .collect();
    let mut rx = WfmReceiver::new();
    assert!(asks(&mut rx, &x).is_empty());
    assert!(!rx.carrier());
}

// ---- the rule itself, on made-up measurements

/// Feed `secs` of a steady (or unsteady) envelope with an error of `hz`, and
/// make the moves it asks for when `obey`; `hz` is relative to the carrier's
/// place, `carrier` Hz above the centre.
struct Bench {
    afc: Afc,
    offset: f64,
    carrier: f64,
    obey: bool,
    moves: Vec<f64>,
}

impl Bench {
    fn new(offset: f64, carrier: f64) -> Bench {
        let mut afc = Afc::default();
        afc.tuned(100e6, offset);
        Bench {
            afc,
            offset,
            carrier,
            obey: true,
            moves: Vec::new(),
        }
    }
    /// The error the discriminator shows is `f(carrier - channel)`.
    fn run(&mut self, secs: f64, steady: bool, f: impl Fn(f64) -> f64) {
        for i in 0..(secs * FM_RATE) as usize {
            let env = if steady || i % 2 == 0 { 1.0 } else { 0.2 };
            self.afc.sample(env, f(self.carrier - self.offset) as f32);
            if let Some(o) = self.afc.take_request() {
                self.moves.push(o);
                if self.obey {
                    self.offset = o;
                    self.afc.tuned(100e6, o);
                }
            }
        }
    }
}

#[test]
fn afc_moves_that_do_not_help_are_taken_back_once() {
    // the error is 12 kHz wherever the channel is
    let mut b = Bench::new(1_000.0, 0.0);
    b.run(60.0, true, |_| 12_000.0);
    assert_eq!(b.moves, [13_000.0, 1_000.0]);
    // a move that nobody makes (a second receiver) is asked for once
    let mut b = Bench::new(0.0, 12_000.0);
    b.obey = false;
    b.run(60.0, true, |e| e);
    assert_eq!(b.moves, [12_000.0]);
}

#[test]
fn afc_keeps_a_good_move_over_a_fade() {
    for fade in [4.0, 6.0, 60.0] {
        let mut b = Bench::new(0.0, 12_000.0);
        b.run(1.1, true, |e| e);
        // the fade says nothing about the move, however long it is
        b.run(fade, false, |e| e);
        assert_eq!(b.moves, [12_000.0], "{fade} s");
        // the station is back, in tune, and a later drift is still followed
        b.run(2.0, true, |e| e);
        b.carrier = 20_000.0;
        b.run(6.0, true, |e| e);
        assert!(
            b.moves.len() == 2 && (b.moves[1] - 20_000.0).abs() < 200.0,
            "{fade} s: {:?}",
            b.moves
        );
    }
}

#[test]
fn afc_after_a_fade_goes_back_once_and_only_for_a_lasting_error() {
    let mut b = Bench::new(0.0, 12_000.0);
    b.run(1.1, true, |e| e);
    b.run(30.0, false, |e| e);
    // another station for 3 s at a time, between fades: no move
    for _ in 0..10 {
        b.run(3.0, true, |_| -30_000.0);
        b.run(3.0, false, |e| e);
    }
    assert_eq!(b.moves, [12_000.0]);
    // it stays: back to the user's frequency, and nothing more in five minutes
    for _ in 0..10 {
        b.run(20.0, true, |_| -30_000.0);
        b.run(10.0, false, |e| e);
    }
    assert_eq!(b.moves, [12_000.0, 0.0]);
}

#[test]
fn afc_finds_the_station_after_another_one_too_far_away() {
    let mut b = Bench::new(0.0, 12_000.0);
    b.run(20.0, true, |_| 60_000.0);
    assert!(b.moves.is_empty());
    b.run(1.6, true, |e| e);
    assert_eq!(b.moves, [12_000.0]);
}

#[test]
fn afc_goes_on_when_a_move_helps_in_part() {
    // the measurement shows 70 % of the error
    let mut b = Bench::new(0.0, 40_000.0);
    b.run(10.0, true, |e| 0.7 * e);
    assert!((2..=3).contains(&b.moves.len()), "{:?}", b.moves);
    assert!((b.offset - 40_000.0).abs() < 4_300.0, "{:?}", b.moves);
}

#[test]
fn afc_stays_within_45_khz_of_the_users_frequency() {
    let mut b = Bench::new(0.0, 46_000.0);
    b.run(20.0, true, |e| e);
    assert!(b.moves.is_empty());
    // in steps too: 30 kHz, then 25 more, is too far, and it goes back
    let mut b = Bench::new(0.0, 0.0);
    b.run(1.1, true, |_| 40_000.0);
    b.run(20.0, true, |_| 15_000.0);
    assert_eq!(b.moves, [40_000.0, 0.0]);
}

#[test]
fn afc_holds_a_station_in_tune_and_follows_only_a_lasting_drift() {
    let mut b = Bench::new(0.0, 1_000.0);
    b.run(2.0, true, |e| e);
    for _ in 0..4 {
        // 3 s of 8 kHz, then in tune again
        b.run(3.0, true, |_| 8_000.0);
        b.run(1.0, true, |e| e);
    }
    // 4 kHz for long, and 30 kHz for long (another station), do nothing
    b.run(20.0, true, |_| 4_000.0);
    b.run(20.0, true, |_| 30_000.0);
    assert!(b.moves.is_empty(), "{:?}", b.moves);
    // the radio drifts by 8 kHz: one move after about 5 s
    b.carrier = 8_000.0;
    b.run(4.5, true, |e| e);
    assert!(b.moves.is_empty());
    b.run(3.0, true, |e| e);
    assert_eq!(b.moves, [8_000.0]);
    // the next one needs twice as long
    b.carrier = 0.0;
    b.run(8.0, true, |e| e);
    assert_eq!(b.moves.len(), 1);
    b.run(5.0, true, |e| e);
    assert_eq!(b.moves, [8_000.0, 0.0]);
}

#[test]
fn afc_starts_again_when_the_user_tunes() {
    let mut b = Bench::new(0.0, 60_000.0);
    b.run(3.0, true, |e| e);
    assert!(b.moves.is_empty());
    // another channel, in the middle of a measurement
    b.offset = 45_000.0;
    b.afc.restart();
    b.afc.tuned(100e6, b.offset);
    b.run(1.1, true, |e| e);
    assert_eq!(b.moves, [60_000.0]);
    // back to the first click: `restart` tells it is the user's
    b.offset = 45_000.0;
    b.afc.restart();
    b.afc.tuned(100e6, b.offset);
    b.run(1.1, true, |e| e);
    assert_eq!(b.moves, [60_000.0, 60_000.0]);
    // the radio's centre moves and the channel stays: no new start
    b.run(1.1, true, |e| e);
    b.afc.tuned(100.2e6, b.offset - 200e3);
    b.run(3.0, true, |_| 8_000.0);
    assert_eq!(b.moves.len(), 2);
}

/// A drag of the picture: the radio's centre moves many times a second and the channel stays on its station.
#[test]
fn afc_goes_on_while_the_radio_moves_under_the_channel() {
    // a tuner with steps: the channel is up to 20 Hz beside its place
    let mut b = Bench::new(200e3, 212_000.0);
    let drag = |b: &mut Bench, secs: f64| {
        for k in 1..=(secs * 10.0) as i32 {
            let d = 5_000.0 * f64::from(k % 20);
            b.afc.tuned(100e6 + d, b.offset - d + f64::from(k % 5) * 5.0);
            // (`Bench::run` counts from 100 MHz: only the error matters here)
            b.run(0.1, true, |e| e);
        }
        b.afc.tuned(100e6, b.offset);
    };
    b.obey = false;
    drag(&mut b, 1.5);
    // the move was asked for in the drag, and the engine did not make it: it is asked for again after the drag
    assert!(!b.moves.is_empty(), "the measurement goes on in the drag");
    b.obey = true;
    b.moves.clear();
    b.run(2.0, true, |e| e);
    assert_eq!(b.moves.len(), 1, "{:?}", b.moves);
    assert!((b.offset - 212e3).abs() < 200.0, "{}", b.offset);
    // on the station: a drag does not start the search again, and the user's frequency is still the one chosen
    b.moves.clear();
    drag(&mut b, 3.0);
    assert!(b.moves.is_empty(), "{:?}", b.moves);
    b.run(1.0, true, |e| e);
    b.run(4.9, true, |_| 12_000.0);
    assert!(b.moves.is_empty(), "a station in tune is held, not looked for again: {:?}", b.moves);
}
