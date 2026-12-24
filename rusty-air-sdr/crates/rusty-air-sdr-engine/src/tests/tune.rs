// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tuning by hand (worker/tune.rs): the picture goes on during a drag, each frame has the frequencies it was made
//! at, and the last centre is always tuned.

use super::*;
use crate::{Snapshot, Tuning};

const FS: f64 = 240_000.0;
const ON_AIR: Hz = 100.03e6;
const HOME: Hz = 100e6;

#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// `set_center_frequency` waits, as most drivers.
    Blocks,
    /// `start_tune` returns at once; the samples end when the tuner moves, after 0.6 of the time.
    ReadsOn,
}

type Tunes = Arc<Mutex<Vec<Hz>>>;

/// A radio in real time with a carrier at `ON_AIR` and blocks of 5 ms.
struct Live {
    way: Way,
    takes: Duration,
    fails: bool,
    /// The centre that the caller knows, and the running tune.
    center: Hz,
    going: Option<(Hz, Instant)>,
    t0: Instant,
    /// Samples taken or lost since `t0`.
    pos: u64,
    phase: f64,
    tunes: Tunes,
}

impl Live {
    fn now(&self) -> u64 {
        (self.t0.elapsed().as_secs_f64() * FS) as u64 / 1200 * 1200
    }
}

impl Source for Live {
    fn sample_rate(&self) -> f64 {
        FS
    }
    fn center_frequency(&self) -> Hz {
        self.center
    }
    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        assert!(self.going.is_none(), "a tune in a tune");
        std::thread::sleep(self.takes);
        self.tunes.lock().unwrap().push(f);
        self.center = f;
        self.pos = self.now();
        Ok(f)
    }
    fn start_tune(&mut self, f: Hz) -> Result<Option<Hz>> {
        if self.way == Way::Blocks {
            return self.set_center_frequency(f).map(Some);
        }
        assert!(self.going.is_none(), "a tune in a tune");
        self.going = Some((f, Instant::now()));
        Ok(None)
    }
    fn poll_tune(&mut self) -> Option<Result<Hz>> {
        let (f, _) = self.going.take_if(|g| g.1.elapsed() >= self.takes)?;
        self.pos = self.now();
        if self.fails {
            return Some(Err(Error::Device("no answer".into())));
        }
        self.tunes.lock().unwrap().push(f);
        self.center = f;
        Some(Ok(f))
    }
    fn set_gain(&mut self, _db: Option<f32>) -> Result<()> {
        Ok(())
    }
    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        let mut end = self.now();
        if let Some((_, t)) = self.going {
            let moves = t + self.takes.mul_f64(0.6);
            end = end.min((moves.duration_since(self.t0).as_secs_f64() * FS) as u64);
        }
        let k = (end.saturating_sub(self.pos) as usize).min(out.len());
        let step = std::f64::consts::TAU * (ON_AIR - self.center) / FS;
        for o in &mut out[..k] {
            self.phase = (self.phase + step) % std::f64::consts::TAU;
            *o = Complex32::new(0.5 * self.phase.cos() as f32, 0.5 * self.phase.sin() as f32);
        }
        self.pos += k as u64;
        Ok(k)
    }
    fn is_realtime(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        "live".into()
    }
}

fn live(way: Way, ms: u64, fails: bool, offset: Hz) -> (Engine, Tunes) {
    let tunes = Tunes::default();
    let (mut f, _) = factories(tone_src(0.0), 0, None);
    let t2 = tunes.clone();
    f.open_source = Box::new(move |_k: &SourceKind, _r: &crate::deps::OpenRequest| {
        Ok(Box::new(Live {
            way,
            takes: Duration::from_millis(ms),
            fails,
            center: HOME,
            going: None,
            t0: Instant::now(),
            pos: 0,
            phase: 0.0,
            tunes: t2.clone(),
        }) as Box<dyn Source>)
    });
    let mut c = cfg(ModeId("nfm"), offset, false);
    c.source = SourceKind::RtlUsb { index: 0 };
    c.spectrum_fps = 30.0;
    let e = Engine::spawn_with(c, true, f);
    wait_for(&e, 5.0, |s| s.spectrum_seq > 3);
    tunes.lock().unwrap().clear();
    (e, tunes)
}

/// The frequency of the strongest bin of the picture.
fn peak_hz(s: &Snapshot) -> Hz {
    let n = s.spectrum.len();
    let i = (0..n).max_by(|&a, &b| s.spectrum[a].total_cmp(&s.spectrum[b])).unwrap();
    s.picture().center + (i as f64 - (n / 2) as f64) * FS / n as f64
}

/// A drag of 1.5 s with a new centre each 16 ms; gives the frames a second. Each frame must show the carrier where it
/// is, and the last centre must be tuned soon after the end.
fn drag(way: Way, ms: u64) -> f64 {
    let (e, tunes) = live(way, ms, false, 60e3);
    let (first, t0) = (e.snapshot().spectrum_seq, Instant::now());
    let (mut seq, mut last) = (first, HOME);
    let check = |s: &Snapshot| {
        let f = peak_hz(s);
        assert!((f - ON_AIR).abs() < 600.0, "a carrier of {ON_AIR} is shown at {f} ({:?})", s.spectrum_at);
    };
    while t0.elapsed() < Duration::from_millis(1500) {
        last += 500.0;
        assert!(e.send(Command::SetCenter(last)));
        std::thread::sleep(Duration::from_millis(16));
        let s = e.snapshot();
        if s.spectrum_seq != seq {
            seq = s.spectrum_seq;
            check(&s);
        }
    }
    let rows = (seq - first) as f64 / t0.elapsed().as_secs_f64();
    let end = Instant::now();
    let s = wait_for(&e, 5.0, |s| s.center == last);
    assert!(end.elapsed() < Duration::from_millis(3 * ms + 500), "{:?}", end.elapsed());
    assert_eq!(tunes.lock().unwrap().last(), Some(&last));
    check(&wait_for(&e, 5.0, |n| n.spectrum_seq > s.spectrum_seq + 1));
    assert!(tunes.lock().unwrap().len() < 90, "not a tune for each command");
    rows
}

#[test]
fn a_drag_of_a_slow_radio_makes_rows() {
    let rows = drag(Way::Blocks, 95);
    assert!(rows > 4.0, "{rows} rows a second");
}

#[test]
fn a_radio_that_reads_on_makes_more_rows() {
    let rows = drag(Way::ReadsOn, 95);
    assert!(rows > 10.0, "{rows} rows a second");
}

#[test]
fn a_fast_radio_makes_rows_at_the_frame_rate() {
    let rows = drag(Way::Blocks, 0);
    assert!(rows > 12.0 && rows < 33.0, "{rows} rows a second");
}

/// Compares the frequency of the samples with the tuning they are given with.
struct LabelTap(Arc<Mutex<Vec<(Tuning, f64)>>>);

impl Tap for LabelTap {
    fn name(&self) -> &str {
        "labels"
    }
    fn wants(&self) -> TapMask {
        TapMask::IQ
    }
    fn event(&mut self, ev: &TapEvent<'_>, _ctx: &mut TapCtx) {
        if let TapEvent::Iq { samples, tuning } = ev {
            let mut a = Complex32::default();
            for w in samples.windows(2) {
                a += w[1] * w[0].conj();
            }
            let f = f64::from(a.arg()) / std::f64::consts::TAU * FS;
            self.0.lock().unwrap().push((**tuning, tuning.center + f));
        }
    }
}

#[test]
fn a_recorder_gets_the_centre_and_the_samples_together() {
    for way in [Way::Blocks, Way::ReadsOn] {
        let (e, _) = live(way, 40, false, 60e3);
        let seen = Arc::new(Mutex::new(Vec::new()));
        e.add_tap(Box::new(LabelTap(seen.clone()))).unwrap();
        for k in 1..=30 {
            // the channel stays on its frequency: the offset goes the other way
            let d = 1000.0 * f64::from(k);
            e.send(Command::SetCenter(HOME + d));
            e.send(Command::SetOffset(60e3 - d));
            std::thread::sleep(Duration::from_millis(16));
        }
        wait_for(&e, 5.0, |s| s.center == HOME + 30e3 && s.offset == 30e3);
        std::thread::sleep(Duration::from_millis(50));
        let seen = seen.lock().unwrap();
        assert!(seen.len() > 20);
        for (t, f) in seen.iter() {
            // the DC removal moves the measure a little
            assert!((f - ON_AIR).abs() < 1500.0, "{t:?}: {f}");
        }
        let moved = seen.iter().filter(|(t, _)| (t.center + t.offset - HOME - 60e3).abs() > 1.0).count();
        assert!(way == Way::Blocks || moved == 0, "{moved} blocks of another channel");
        assert_eq!(seen.last().unwrap().0.center, HOME + 30e3);
    }
}

#[test]
fn a_stop_and_an_end_during_a_tune_are_safe() {
    let (e, tunes) = live(Way::ReadsOn, 300, false, 60e3);
    e.send(Command::SetCenter(101e6));
    std::thread::sleep(Duration::from_millis(30));
    e.send(Command::SetCenter(102e6)); // waits
    e.send(Command::SetOffset(-50e3));
    e.send(Command::Stop);
    wait_for(&e, 5.0, |s| !s.running);
    wait_idle(&e);
    // the next start is where the user wanted to be
    e.send(Command::Start);
    let s = wait_for(&e, 5.0, |s| s.running && s.spectrum_seq > 0 && !s.spectrum.is_empty());
    assert_eq!((s.center, s.offset), (102e6, -50e3));
    assert_eq!(tunes.lock().unwrap().last(), Some(&102e6));
    // a mode change, a gain and the end of the engine while it tunes
    e.send(Command::SetCenter(103e6));
    std::thread::sleep(Duration::from_millis(30));
    e.send(Command::SetGain(Some(10.0)));
    e.send(Command::SetMode(ModeId("am")));
    wait_for(&e, 5.0, |s| s.mode == Some(ModeId("am")) && s.center == 103e6);
    e.send(Command::SetCenter(104e6));
    std::thread::sleep(Duration::from_millis(30));
    let t = Instant::now();
    drop(e);
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_tune_that_fails_late_is_told() {
    let (e, _) = live(Way::ReadsOn, 40, true, 60e3);
    e.send(Command::SetCenter(101e6));
    let s = wait_for(&e, 5.0, |s| s.error.is_some());
    assert!(s.error.as_deref().is_some_and(|m| m.starts_with("tune: ") && m.contains("no answer")), "{:?}", s.error);
    assert_eq!(s.center, HOME, "the samples are still of the old centre");
    wait_for(&e, 5.0, |n| n.spectrum_seq > s.spectrum_seq + 2);
}

#[test]
fn a_tap_that_tunes_waits_for_the_end_and_takes_the_place_of_the_user() {
    let (e, tunes) = live(Way::ReadsOn, 60, false, 60e3);
    e.send(Command::SetCenter(101e6));
    std::thread::sleep(Duration::from_millis(20));
    e.send(Command::SetCenter(102e6)); // waits for the first
    let (mut t, seen) = count_tap(TapMask::STATUS);
    t.command = Some(Command::SetCenter(103e6));
    e.add_tap(t).unwrap();
    let s = wait_for(&e, 5.0, |s| s.center == 103e6);
    assert!(s.tune_seq > 0);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(e.snapshot().center, 103e6);
    assert_eq!(*tunes.lock().unwrap(), vec![101e6, 103e6]);
    assert!(has(&seen, "status"));
}

#[test]
fn the_tune_beside_the_dc_spike_waits_until_the_channel_rests() {
    for way in [Way::Blocks, Way::ReadsOn] {
        let (e, tunes) = live(way, 60, false, 80e3);
        let mut seq = e.snapshot().spectrum_seq;
        let first = seq;
        for k in 0..60 {
            e.send(Command::SetOffset(80e3 - 1500.0 * f64::from(k)));
            std::thread::sleep(Duration::from_millis(16));
            seq = e.snapshot().spectrum_seq;
        }
        assert!(tunes.lock().unwrap().is_empty(), "the radio moved under the finger");
        assert!(seq - first > 12, "{}", seq - first);
        // at rest near the centre: the spike goes out of the channel
        let s = wait_for(&e, 5.0, |s| s.dc_shift != 0.0);
        assert!((s.offset + s.dc_shift).abs() > 25e3 && s.center == HOME);
        assert_eq!(tunes.lock().unwrap().len(), 1);
        let s = wait_for(&e, 5.0, |n| n.spectrum_seq > s.spectrum_seq + 2);
        assert!((peak_hz(&s) - ON_AIR).abs() < 600.0, "{}", peak_hz(&s));
    }
}
