// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The channel under the user's hand (worker/moves.rs), and the centre and the offset together: what starts the
//! receiver again and what does not. The tests count, they do not compare with the clock.

use std::sync::atomic::AtomicU64;
use super::tune::{HOME, LabelTap, TOP, WAIT, Way, live, live_with};
use super::*;

/// What the engine told the receiver.
#[derive(Default)]
struct Told {
    resets: AtomicU64,
    moved: AtomicU64,
    blocks: AtomicU64,
    heard: Mutex<Vec<Hz>>,
}

struct HandRx(Arc<Told>);

impl Receiver for HandRx {
    fn mode(&self) -> ModeId {
        ModeId("nfm")
    }
    fn process(&mut self, _iq: &[Complex32], _out: &mut RxOutput) {
        self.0.blocks.fetch_add(1, Ordering::SeqCst);
    }
    fn status(&self) -> RxStatus {
        RxStatus::default()
    }
    fn reset(&mut self) {
        self.0.resets.fetch_add(1, Ordering::SeqCst);
    }
    fn moved(&mut self) {
        self.0.moved.fetch_add(1, Ordering::SeqCst);
    }
    fn set_tuning(&mut self, center: Hz, offset: Hz) {
        self.0.heard.lock().unwrap().push(center + offset);
    }
}

fn hand(way: Way, ms: u64, fails: bool) -> (Engine, super::tune::Tunes, Arc<Told>) {
    let told = Arc::new(Told::default());
    let (mut f, _) = factories(tone_src(0.0), 0, None);
    let t = told.clone();
    f.make_receiver = Box::new(move |_| Some(Box::new(HandRx(t.clone())) as Box<dyn Receiver>));
    let (e, tunes) = live_with(way, ms, fails, 60e3, f);
    // the first tuning is over: from here on
    let n = told.blocks.load(Ordering::SeqCst);
    wait_for(&e, WAIT, |_| told.blocks.load(Ordering::SeqCst) > n + 3);
    told.resets.store(0, Ordering::SeqCst);
    told.moved.store(0, Ordering::SeqCst);
    told.heard.lock().unwrap().clear();
    (e, tunes, told)
}

fn counts(t: &Told) -> (u64, u64) {
    (t.resets.load(Ordering::SeqCst), t.moved.load(Ordering::SeqCst))
}

#[test]
fn a_drag_of_the_channel_does_not_start_the_receiver_again() {
    let (e, _, told) = hand(Way::ReadsOn, 0, false);
    for k in 1..=60 {
        e.send(Command::SetOffset(60e3 - 1_500.0 * f64::from(k)));
        std::thread::sleep(Duration::from_millis(8));
    }
    wait_for(&e, WAIT, |s| s.offset == -30e3);
    // at rest it forgets the signal of before
    wait_for(&e, WAIT, |_| counts(&told).1 > 0);
    assert_eq!(counts(&told).0, 0, "a small move is no other channel");
    // a tune to the same signal: nothing to forget
    let had = counts(&told);
    e.send(Command::SetOffset(-31e3));
    let s = wait_for(&e, WAIT, |s| s.offset == -31e3);
    wait_for(&e, WAIT, |n| n.spectrum_seq > s.spectrum_seq + 10);
    assert_eq!(counts(&told), had);
    // one step to a signal beside it, then to another channel
    e.send(Command::SetOffset(-51e3));
    wait_for(&e, WAIT, |_| counts(&told) == (0, had.1 + 1));
    e.send(Command::SetOffset(60e3));
    wait_for(&e, WAIT, |_| counts(&told) == (1, had.1 + 1));
}

#[test]
fn the_receiver_goes_on_when_the_centre_moves_and_the_channel_stays() {
    for way in [Way::Blocks, Way::ReadsOn] {
        let (e, tunes, told) = hand(way, 30, false);
        let seen = Arc::new(Mutex::new(Vec::new()));
        e.add_tap(Box::new(LabelTap(seen.clone()))).unwrap();
        for k in 1..=60 {
            let d = 1000.0 * f64::from(k);
            assert!(e.send(Command::SetTuning { center: HOME + d, offset: 60e3 - d }));
            std::thread::sleep(Duration::from_millis(16));
        }
        wait_for(&e, WAIT, |s| s.center == HOME + 60e3 && s.offset == 0.0);
        wait_for(&e, WAIT, |_| seen.lock().unwrap().last().is_some_and(|(t, _)| t.offset == 0.0));
        assert!(tunes.lock().unwrap().len() > 2);
        assert_eq!(counts(&told), (0, 0));
        assert!(told.heard.lock().unwrap().iter().all(|f| *f == HOME + 60e3), "{:?}", told.heard.lock().unwrap());
        // a recorder never gets a block with one of the two only
        assert!(seen.lock().unwrap().iter().all(|(t, _)| t.center + t.offset == HOME + 60e3));
        // the channel goes with the radio: another signal
        e.send(Command::SetTuning { center: HOME, offset: 0.0 });
        wait_for(&e, WAIT, |_| counts(&told).0 == 1);
    }
}

#[test]
fn a_pair_keeps_its_frequency_when_the_radio_refuses_or_takes_another_centre() {
    for way in [Way::Blocks, Way::ReadsOn] {
        let (e, _, told) = hand(way, 10, way == Way::ReadsOn);
        if way == Way::ReadsOn {
            // refused, 20 times: the centre stays, and so does the station
            for k in 1..=20 {
                let d = 1000.0 * f64::from(k);
                e.send(Command::SetTuning { center: HOME + d, offset: 60e3 - d });
                let s = wait_for(&e, WAIT, |s| s.center_done == Some(HOME + d));
                assert_eq!((s.center, s.offset), (HOME, 60e3));
            }
            assert_eq!(counts(&told), (0, 0));
            // another station of the band, and one that is not in it: the channel stays
            e.send(Command::SetTuning { center: HOME + 50e3, offset: -100e3 });
            let s = wait_for(&e, WAIT, |s| s.center_done == Some(HOME + 50e3));
            assert_eq!((s.center, s.offset), (HOME, -50e3));
            e.send(Command::SetTuning { center: HOME + 1e6, offset: 0.0 });
            let s = wait_for(&e, WAIT, |s| s.center_done == Some(HOME + 1e6));
            assert_eq!((s.center, s.offset), (HOME, -50e3));
        } else {
            e.send(Command::SetTuning { center: TOP + 40e3, offset: 20e3 });
            let s = wait_for(&e, WAIT, |s| s.center_done == Some(TOP + 40e3));
            assert_eq!((s.center, s.offset), (TOP, 60e3), "the nearest centre that it has");
        }
    }
}

#[test]
fn a_refused_pan_keeps_the_station_after_reopening() {
    // This radio refuses start_tune but accepts set_center_frequency on open.
    let (e, _) = live(Way::ReadsOn, 10, true, 60e3);
    e.send(Command::SetTuning { center: HOME + 20e3, offset: 40e3 });
    let s = wait_for(&e, WAIT, |s| s.center_done == Some(HOME + 20e3));
    assert_eq!((s.center, s.offset), (HOME, 60e3));
    e.send(Command::Stop);
    wait_for(&e, WAIT, |s| !s.running);
    e.send(Command::Start);
    let s = wait_for(&e, WAIT, |s| s.running && !s.spectrum.is_empty());
    assert_eq!((s.center, s.offset), (HOME, 60e3));
}

#[test]
fn an_in_band_scan_takes_over_from_a_queued_pan() {
    struct Scan;
    impl Tap for Scan {
        fn name(&self) -> &str { "in-band scan" }
        fn wants(&self) -> TapMask { TapMask::STATE }
        fn event(&mut self, ev: &TapEvent<'_>, ctx: &mut TapCtx) {
            if let TapEvent::Tuned(t) = ev
                && t.center == HOME + 20e3 && t.offset == 60e3
            {
                assert!(ctx.send(Command::SetOffset(-60e3)));
            }
        }
    }
    let (e, tunes) = live(Way::ReadsOn, 120, false, 60e3);
    e.add_tap(Box::new(Scan)).unwrap();
    e.send(Command::SetCenter(HOME + 20e3));
    e.send(Command::SetTuning { center: HOME + 40e3, offset: 40e3 });
    let s = wait_for(&e, WAIT, |s| s.tune_seq > 0 && s.center_done.is_some());
    assert_eq!((s.center, s.offset), (HOME + 20e3, -60e3));
    assert_eq!(*tunes.lock().unwrap(), vec![HOME + 20e3]);
}

#[test]
fn one_hz_steps_together_leave_the_digital_signal() {
    let (e, _, told) = hand(Way::Blocks, 0, false);
    e.send(Command::SetMode(ModeId("ais")));
    wait_for(&e, WAIT, |s| s.mode == Some(ModeId("ais")));
    let before = counts(&told);
    for step in [1.0, 2.0] {
        e.send(Command::SetOffset(60e3 + step));
        wait_for(&e, WAIT, |s| s.offset == 60e3 + step);
    }
    wait_for(&e, WAIT, |_| counts(&told).1 > before.1);
    assert_eq!(counts(&told), (before.0, before.1 + 1));
}

#[test]
fn the_next_station_is_another_signal_and_a_slot_is_of_one_frequency() {
    // (mode, a move on the same signal, a move to another one)
    for (mode, same, other) in [("fm", Some(20e3), 100e3), ("am", Some(1e3), 5e3), ("nfm", Some(1e3), 6_250.0), ("ais", None, 10.0)] {
        let (e, _, told) = hand(Way::Blocks, 0, false);
        e.send(Command::SetMode(ModeId(mode)));
        e.send(Command::SetOffset(50e3));
        let s = wait_for(&e, WAIT, |s| s.mode == Some(ModeId(mode)) && s.offset == 50e3);
        wait_for(&e, WAIT, |n| n.spectrum_seq > s.spectrum_seq + 15);
        let had = counts(&told);
        if let Some(d) = same {
            e.send(Command::SetOffset(50e3 - d));
            e.send(Command::SetOffset(50e3));
            let s = wait_for(&e, WAIT, |s| s.offset == 50e3);
            wait_for(&e, WAIT, |n| n.spectrum_seq > s.spectrum_seq + 15);
            assert_eq!(counts(&told), had, "{mode}");
        }
        e.send(Command::SetOffset(50e3 - other));
        wait_for(&e, WAIT, |_| counts(&told) == (had.0, had.1 + 1));
    }
}

#[test]
fn a_pair_without_a_source_is_kept_for_the_next_start() {
    let (e, _, _) = hand(Way::ReadsOn, 0, false);
    e.send(Command::Stop);
    wait_for(&e, WAIT, |s| !s.running);
    e.send(Command::SetTuning { center: 101e6, offset: -20e3 });
    e.send(Command::Start);
    let s = wait_for(&e, WAIT, |s| s.running && s.spectrum_seq > 0 && !s.spectrum.is_empty());
    assert_eq!((s.center, s.offset, s.center_done), (101e6, -20e3, Some(101e6)));
}

#[test]
fn the_user_hears_when_the_radio_is_there() {
    let (e, tunes, _) = hand(Way::ReadsOn, 500, false);
    e.send(Command::SetCenter(101e6));
    tunes.wait_begun(101e6);
    e.send(Command::SetCenter(HOME)); // where it still is
    wait_for(&e, WAIT, |s| s.center_done.is_none());
    let s = wait_for(&e, WAIT, |s| s.center_done.is_some());
    assert_eq!((s.center, s.center_done), (HOME, Some(HOME)), "not before the tune that waited is done");
    assert_eq!(*tunes.lock().unwrap(), vec![101e6, HOME]);
    // a radio that refuses
    let (e, _, _) = hand(Way::ReadsOn, 50, true);
    e.send(Command::SetCenter(101e6));
    let s = wait_for(&e, WAIT, |s| s.center_done == Some(101e6));
    assert_eq!(s.center, HOME);
    assert!(s.error.is_some());
}

#[test]
fn a_slow_radio_gets_pauses_between_its_tunes() {
    let (e, tunes) = live(Way::ReadsOn, 95, false, 60e3);
    let t0 = Instant::now();
    let mut k = 0;
    while tunes.lock().unwrap().len() < 8 {
        k += 1;
        e.send(Command::SetCenter(HOME + 100.0 * f64::from(k % 100)));
        std::thread::sleep(Duration::from_millis(8));
        assert!(t0.elapsed().as_secs_f64() < WAIT);
    }
    // 7 pauses of 142 ms and one tune: on a busy computer it takes longer
    assert!(t0.elapsed() >= Duration::from_millis(7 * 142), "{:?}", t0.elapsed());
}

#[test]
fn the_detail_of_before_stays_until_there_is_a_new_one() {
    let (e, tunes) = live(Way::ReadsOn, 40, false, 60e3);
    // zoom 10 near the carrier at 100.03 MHz
    e.send(Command::SetSpectrumView(Some((0.575, 0.675))));
    wait_for(&e, WAIT, |s| s.detail.is_some());
    let (mut last, mut seen) = (0, 0);
    let t0 = Instant::now();
    while tunes.lock().unwrap().len() < 6 || seen < 12 {
        assert!(t0.elapsed().as_secs_f64() < WAIT);
        let d = 200.0 * f64::from(seen % 20 + 1);
        e.send(Command::SetTuning { center: HOME + d, offset: 60e3 - d });
        std::thread::sleep(Duration::from_millis(16));
        let s = e.snapshot();
        let o = s.detail.as_deref().expect("no detail during a tune");
        if s.spectrum_seq == last {
            continue;
        }
        (last, seen) = (s.spectrum_seq, seen + 1);
        let i = (0..o.spectrum.len()).max_by(|&a, &b| o.spectrum[a].total_cmp(&o.spectrum[b])).unwrap();
        let part = o.span.0 + (i as f64 + 0.5) / o.spectrum.len() as f64 * (o.span.1 - o.span.0);
        let f = o.at.center + (part - 0.5) * 240e3;
        assert!((f - 100.03e6).abs() < 300.0, "{f} at {:?}", o.at);
    }
}
