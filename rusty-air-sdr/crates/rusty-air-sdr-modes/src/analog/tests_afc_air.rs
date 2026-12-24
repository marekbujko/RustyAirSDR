// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The fine tuning (AFC) on a simulated piece of the FM band: stations with
//! a programme like noise, a strong neighbour, noise and an echo, cut out by
//! the engine's channel filter, and each move the receiver asks for is made
//! as the engine makes it (closed loop).

use super::*;
use rusty_air_sdr_core::{Complex32, Receiver, RetuneRequest, RxOutput};
use rusty_air_sdr_dsp::{Biquad, Channelizer};
use std::f64::consts::TAU;

const WIDE: f64 = 960_000.0;
const CENTER: f64 = 100e6;

/// Gaussian noise (Box-Muller on an xorshift).
struct Rng(u64);
impl Rng {
    fn gauss(&mut self) -> Complex32 {
        let s = &mut self.0;
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        let u = ((*s & 0xffff_ffff) as f32 + 0.5) / 4_294_967_296.0;
        let v = (*s >> 32) as f32 / 4_294_967_296.0;
        Complex32::from_polar((-u.ln()).sqrt(), std::f32::consts::TAU * v)
    }
}

/// One station of the simulated band.
#[derive(Clone, Copy)]
struct Station {
    /// Hz from the centre of the capture.
    at: f64,
    db: f32,
    /// Pilot amplitude (0: a mono station).
    pilot: f64,
    /// A swing of the carrier of (Hz of deviation, Hz of rate): bass far
    /// below the audio band.
    sway: (f64, f64),
    /// An echo: (samples of delay, amplitude).
    echo: (usize, f32),
    /// Loudness: 1 for a deviation of up to 75 kHz.
    loud: f64,
    /// Loud and quiet parts of the programme: depth 0 ..= 1.
    swell: f64,
    /// Fading: (dB each way, Hz).
    fade: (f32, f64),
}

const PLAIN: Station = Station {
    at: 0.0,
    db: 0.0,
    pilot: 0.09,
    sway: (0.0, 1.0),
    echo: (0, 0.0),
    loud: 1.0,
    swell: 0.0,
    fade: (0.0, 0.0),
};

/// The band: noise (dB in 960 kHz) and stations.
fn band(noise_db: f32, stations: &[Station], secs: f64, seed: u64) -> Vec<Complex32> {
    let n = (secs * WIDE) as usize;
    let mut rng = Rng(seed | 1);
    let k = 10f32.powf(noise_db / 20.0);
    let mut out: Vec<Complex32> = (0..n).map(|_| rng.gauss() * k).collect();
    for s in stations {
        let amp = 10f32.powf(s.db / 20.0);
        let fs = WIDE as f32;
        let mut hp = [0.0f32; 2];
        let mut low = [
            Biquad::lowpass(fs, 2_500.0, 0.7),
            Biquad::lowpass(fs, 2_500.0, 0.7),
        ];
        let mut cut = [
            Biquad::lowpass(fs, 14_000.0, 0.7),
            Biquad::lowpass(fs, 14_000.0, 0.7),
        ];
        let mut phase = 0.0f64;
        let mut x = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / WIDE;
            let g = rng.gauss();
            let mut lr = [g.re, g.im];
            for c in 0..2 {
                // about 0.3 rms, no DC (30 Hz high-pass), limited
                let v = low[c].process_sample(lr[c]) * 6.0;
                hp[c] += (v - hp[c]) * (std::f32::consts::TAU * 30.0 / fs);
                lr[c] = cut[c].process_sample((v - hp[c]).clamp(-1.0, 1.0));
            }
            let (l, r) = (f64::from(lr[0]), f64::from(lr[1]));
            let (s1, c1) = (TAU * 19_000.0 * t).sin_cos();
            let mut m = 0.45 * (l + r);
            if s.pilot > 0.0 {
                m += 0.45 * (l - r) * 2.0 * s1 * c1 + s.pilot * s1;
            }
            let swell =
                1.0 - s.swell * (0.5 + 0.25 * ((TAU * 0.31 * t).sin() + (TAU * 1.13 * t).sin()));
            let hz = s.at + 75_000.0 * s.loud * swell * m + s.sway.0 * (TAU * s.sway.1 * t).sin();
            phase = (phase + TAU * hz / WIDE) % TAU;
            x.push(Complex32::from_polar(
                amp * 10f32.powf(s.fade.0 / 20.0 * (TAU * s.fade.1 * t).sin() as f32),
                phase as f32,
            ));
        }
        for i in 0..n {
            let echo = if s.echo.0 > 0 && i >= s.echo.0 {
                x[i - s.echo.0] * s.echo.1
            } else {
                Complex32::default()
            };
            out[i] += x[i] + echo;
        }
    }
    out
}

/// The rule that makes the moves.
#[derive(Clone, Copy, PartialEq)]
enum Rule {
    /// The rule of before: the last 10 ms look like a carrier and the mean
    /// of 0.3 s is 3 kHz off, once a second. The simulated band must be able
    /// to upset it, or the test shows nothing.
    Before,
    /// The receiver's own.
    Now,
}

/// The moves of one run: (seconds, Hz from the frequency the user chose).
fn listen(x: &[Complex32], offset: f64, rule: Rule) -> Vec<(f64, f64)> {
    let mut rx = WfmReceiver::new();
    rx.set_param("afc", if rule == Rule::Now { "true" } else { "false" })
        .unwrap();
    rx.set_tuning(CENTER, offset);
    let mut ch = Channelizer::new(WIDE, FM_RATE, -offset);
    let mut iq = Vec::new();
    let mut moves = Vec::new();
    let (mut at, mut next) = (offset, 0.5);
    for (i, c) in x.chunks(9_600).enumerate() {
        ch.process(c, &mut iq);
        let mut out = RxOutput::default();
        rx.process(&iq, &mut out);
        let t = (i + 1) as f64 * 0.01;
        let cfo = rx.carrier_offset_hz();
        let ask = match (rule, out.retune) {
            (Rule::Now, Some(RetuneRequest::Offset(o))) => Some(o),
            (Rule::Before, _)
                if t >= next && rx.carrier() && (3e3..=120e3).contains(&cfo.abs()) =>
            {
                next = t + 1.0;
                Some(at + f64::from(cfo))
            }
            _ => None,
        };
        if let Some(o) = ask {
            at = o;
            moves.push((t, o - offset));
            ch.set_shift(-o);
            rx.set_tuning(CENTER, o);
        }
    }
    moves
}

/// The moves with the rule of before and with the rule of now.
fn both(name: &str, x: &[Complex32]) -> [Vec<(f64, f64)>; 2] {
    let r = [listen(x, 0.0, Rule::Before), listen(x, 0.0, Rule::Now)];
    eprintln!("{name}: before {:.1?}, now {:.1?}", r[0], r[1]);
    r
}

fn at(at: f64, db: f32) -> Station {
    Station { at, db, ..PLAIN }
}

/// The skirts of a strong neighbour are in the channel in its loud parts.
#[test]
fn a_strong_neighbour_does_not_move_a_weak_station() {
    for (hz, loud, weak, least) in [
        (-300e3, 3.0, -50.0, 1),
        (-200e3, 1.3, -35.0, 3),
        (-200e3, 1.3, -40.0, 3),
    ] {
        let nb = Station {
            loud,
            swell: 0.9,
            ..at(hz, 0.0)
        };
        let x = band(-58.0, &[at(0.0, weak), nb], 10.0, 7);
        let [before, now] = both(&format!("neighbour {hz} {weak} dB"), &x);
        assert!(before.len() >= least, "{before:?}");
        assert!(now.is_empty(), "{now:?}");
    }
}

/// A neighbour 25 dB stronger with a usual deviation is no problem at all.
#[test]
fn a_neighbour_of_25_db_leaves_the_weak_station_alone() {
    for hz in [-300e3, 200e3] {
        let x = band(-45.0, &[at(0.0, -25.0), at(hz, 0.0)], 3.0, 9);
        let [_, now] = both(&format!("neighbour {hz} 25 dB"), &x);
        assert!(now.is_empty(), "{now:?}");
    }
}

/// A weak station that fades and another one 100 kHz lower, towards a
/// neighbour that is 25 dB stronger and 300 kHz away.
#[test]
fn a_fading_station_beside_another_weak_one_is_not_left() {
    for (rate, below) in [(0.4, 0.0), (0.4, 3.0), (0.1, 3.0)] {
        let weak = Station {
            fade: (6.0, rate),
            ..at(0.0, -25.0 - below)
        };
        let x = band(-55.0, &[weak, at(-100e3, -25.0), at(-300e3, 0.0)], 12.0, 7);
        let [before, now] = both(&format!("fading {rate} Hz, {below} dB below"), &x);
        assert!(before.len() >= 3, "{before:?}");
        assert!(now.is_empty(), "{now:?}");
    }
}

#[test]
fn an_empty_channel_does_not_move() {
    let cases = [
        ("noise only", band(-20.0, &[], 3.0, 3)),
        (
            "strong station 200 kHz lower",
            band(-45.0, &[at(-200e3, 0.0)], 3.0, 4),
        ),
        // the next channel of the raster is a station the user did not choose
        (
            "stronger station 50 kHz higher",
            band(-45.0, &[at(0.0, -12.0), at(50e3, 0.0)], 3.0, 6),
        ),
        (
            "strong station 100 kHz higher",
            band(-45.0, &[at(100e3, 0.0)], 3.0, 5),
        ),
    ];
    for (name, x) in &cases {
        let [_, now] = both(name, x);
        assert!(now.is_empty(), "{name}: {now:?}");
    }
}

/// A station off the channel: one move onto it in about a second, also with
/// noise, without a pilot and with an echo.
#[test]
fn a_station_off_the_channel_gets_one_move() {
    let mono = Station {
        pilot: 0.0,
        ..at(20e3, 0.0)
    };
    let echo = Station {
        pilot: 0.03,
        echo: (12, 0.25),
        ..at(20e3, 0.0)
    };
    for (name, noise, s) in [
        ("5 kHz off", -45.0, at(5e3, 0.0)),
        ("20 kHz off", -45.0, at(20e3, 0.0)),
        ("40 kHz off", -45.0, at(-40e3, 0.0)),
        ("20 kHz off, 10 dB over the noise", -4.0, at(20e3, 0.0)),
        ("mono, 20 kHz off", -45.0, mono),
        ("echo and weak pilot, 20 kHz off", -30.0, echo),
    ] {
        let [_, now] = both(name, &band(noise, &[s], 3.0, 11));
        assert_eq!(now.len(), 1, "{name}: {now:?}");
        assert!(
            (now[0].1 - s.at).abs() < 300.0 && now[0].0 < 1.3,
            "{name}: {now:?}"
        );
    }
}

/// A station with much noise or a strong echo: its envelope is not steady, but
/// the pilot tells that it is a carrier.
#[test]
fn a_disturbed_station_with_a_pilot_gets_its_move() {
    let echo = Station {
        echo: (12, 0.5),
        ..at(20e3, 0.0)
    };
    for (name, noise, s) in [
        ("6 dB over the noise", 0.0, at(20e3, 0.0)),
        ("strong echo", -30.0, echo),
    ] {
        let [_, now] = both(name, &band(noise, &[s], 6.0, 11));
        assert_eq!(now.len(), 1, "{name}: {now:?}");
        assert!((now[0].1 - s.at).abs() < 1_500.0, "{name}: {now:?}");
    }
}

/// The hunting cases for a long time: not one slow move either.
#[test]
fn weak_stations_do_not_wander_for_long() {
    let weak = Station {
        fade: (6.0, 0.13),
        ..at(0.0, -28.0)
    };
    let cases = [
        ("fading pair", band(-55.0, &[weak, at(-100e3, -25.0), at(-300e3, 0.0)], 20.0, 21)),
        ("station 50 kHz higher", band(-45.0, &[at(0.0, -12.0), at(50e3, 0.0)], 20.0, 22)),
    ];
    for (name, x) in &cases {
        let now = listen(x, 0.0, Rule::Now);
        assert!(now.is_empty(), "{name}: {now:?}");
    }
}

/// Bass far below the audio band swings the mean by 8 kHz each way.
#[test]
fn slow_bass_is_not_a_tuning_error() {
    let x = band(
        -45.0,
        &[Station {
            sway: (8e3, 0.5),
            ..PLAIN
        }],
        6.0,
        13,
    );
    let [before, now] = both("slow bass", &x);
    assert!(before.len() >= 4, "{before:?}");
    assert!(now.is_empty(), "{now:?}");
}
