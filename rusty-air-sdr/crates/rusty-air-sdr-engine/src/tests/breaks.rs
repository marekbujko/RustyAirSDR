// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What the taps are told when the samples do not go on where they were: a
//! `Started` before the first block of each opened source, and never one
//! for another reason.

use super::*;

/// The number of the source that is open, for each block, and the state events between.
struct BreakTap {
    counts: Arc<Counts>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Tap for BreakTap {
    fn name(&self) -> &str {
        "breaks"
    }
    fn wants(&self) -> TapMask {
        TapMask::IQ | TapMask::STATE
    }
    fn event(&mut self, ev: &TapEvent<'_>, _ctx: &mut TapCtx) {
        let what = match ev {
            TapEvent::Iq { .. } => format!("source {}", self.counts.opens.load(Ordering::SeqCst)),
            TapEvent::Started => "started".into(),
            TapEvent::Stopped => "stopped".into(),
            TapEvent::Tuned(_) => "tuned".into(),
            _ => return,
        };
        let mut seen = self.seen.lock().unwrap();
        if seen.last() != Some(&what) {
            seen.push(what);
        }
    }
}

fn break_tap(counts: &Arc<Counts>) -> (Box<BreakTap>, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    (Box::new(BreakTap { counts: counts.clone(), seen: seen.clone() }), seen)
}

/// Sends `c` at once, before the engine takes any of them, and gives what a tap was told until source `n` gives samples.
fn told(c: Vec<Command>, n: usize) -> Vec<String> {
    // a radio: the engine takes commands only between two blocks
    let (f, counts) = factories(FakeCfg { realtime: true, ..tone_src(1000.0) }, 0, None);
    let e = Engine::spawn_with(cfg(ModeId("ais"), 0.0, false), true, f);
    let (tap, seen) = break_tap(&counts);
    e.add_tap(tap).unwrap();
    wait_for(&e, 5.0, |_| has(&seen, "source 1"));
    // in one batch, or with a `Stopped` between when the engine takes the first one alone
    for c in c {
        assert!(e.send(c));
    }
    let last = format!("source {n}");
    wait_for(&e, 5.0, |_| has(&seen, &last));
    let mut v = no_tuning(&seen);
    v.retain(|s| s != "stopped");
    v
}

/// Without the tuning: the engine also moves the radio beside its DC spike.
fn no_tuning(seen: &Mutex<Vec<String>>) -> Vec<String> {
    let mut v: Vec<_> = seen.lock().unwrap().iter().filter(|s| *s != "tuned").cloned().collect();
    v.dedup();
    v
}

#[test]
fn a_source_that_opens_again_at_once_is_told_before_its_samples() {
    let want = ["started", "source 1", "started", "source 2"];
    assert_eq!(told(vec![Command::Stop, Command::Start], 2), want);
    assert_eq!(told(vec![Command::SetSource(SourceKind::TestSignal(ModeId("fm")))], 2), want);
}

#[test]
fn another_rate_of_the_radio_is_told_before_its_samples() {
    let (mut f, counts) = factories(tone_src(1000.0), 0, None);
    let c2 = counts.clone();
    f.open_source = Box::new(move |_k: &SourceKind, r: &crate::deps::OpenRequest| {
        c2.opens.fetch_add(1, Ordering::SeqCst);
        let c = FakeCfg { rate: r.rate.max(RATE), realtime: true, ..tone_src(0.0) };
        Ok(Box::new(FakeSource { c, n: 0, center: 100e6 }) as Box<dyn Source>)
    });
    f.rate_follows_mode = |_| true;
    let mut c = cfg(ModeId("ais"), 0.0, false);
    c.source = SourceKind::RtlTcp { host: "fake".into(), port: 1 };
    let e = Engine::spawn_with(c, true, f);
    let (tap, seen) = break_tap(&counts);
    e.add_tap(tap).unwrap();
    wait_for(&e, 5.0, |_| has(&seen, "source 1"));
    assert!(e.send(Command::SetSampleRate(Some(1.2e6))));
    wait_for(&e, 5.0, |_| has(&seen, "source 2"));
    assert_eq!(no_tuning(&seen), ["started", "source 1", "started", "source 2"]);
}

#[test]
fn a_new_tap_is_told_the_state_and_the_others_nothing() {
    let (f, counts) = factories(tone_src(1000.0), 0, None);
    let e = Engine::spawn_with(cfg(ModeId("ais"), 0.0, false), true, f);
    let (a, first) = break_tap(&counts);
    e.add_tap(a).unwrap();
    wait_for(&e, 5.0, |_| has(&first, "source 1"));
    let (b, second) = break_tap(&counts);
    e.add_tap(b).unwrap();
    wait_for(&e, 5.0, |_| has(&second, "source 1"));
    assert_eq!(no_tuning(&first), ["started", "source 1"]);
    assert_eq!(no_tuning(&second), ["started", "source 1"]);
    assert_eq!(second.lock().unwrap()[..2], ["started", "tuned"]);
    // a stop is told once to all; a tap that comes then learns only where the engine is tuned
    assert!(e.send(Command::Stop));
    wait_for(&e, 5.0, |_| has(&first, "stopped") && has(&second, "stopped"));
    let (c, third) = break_tap(&counts);
    e.add_tap(c).unwrap();
    wait_for(&e, 5.0, |_| has(&third, "tuned"));
    assert_eq!(*third.lock().unwrap(), ["tuned"]);
}

/// A radio that opens but gives nothing: no history is thrown away for it at each try.
#[test]
fn a_source_that_gives_no_sample_is_not_told_as_started() {
    let (mut f, counts) = factories(tone_src(1000.0), 0, None);
    let c2 = counts.clone();
    // the first and the fifth open give samples (the first one for a while), the others fail at the first read
    f.open_source = Box::new(move |_k: &SourceKind, _r: &crate::deps::OpenRequest| {
        let n = c2.opens.fetch_add(1, Ordering::SeqCst) + 1;
        let c = FakeCfg { realtime: true, fail_read: (2..5).contains(&n), len: None, ..tone_src(1000.0) };
        Ok(Box::new(FakeSource { c, n: 0, center: 100e6 }) as Box<dyn Source>)
    });
    let mut c = cfg(ModeId("ais"), 0.0, false);
    c.source = SourceKind::RtlTcp { host: "fake".into(), port: 1 };
    let e = Engine::spawn_with(c, true, f);
    let (tap, seen) = break_tap(&counts);
    e.add_tap(tap).unwrap();
    wait_for(&e, 5.0, |_| has(&seen, "source 1"));
    for n in 2..=5 {
        // each Start tries at once
        assert!(e.send(Command::Stop) && e.send(Command::Start));
        wait_for(&e, 5.0, |s| counts.opens.load(Ordering::SeqCst) == n && (s.failed || n == 5));
    }
    wait_for(&e, 5.0, |_| has(&seen, "source 5"));
    assert_eq!(no_tuning(&seen), ["started", "source 1", "stopped", "started", "source 5"]);
}
