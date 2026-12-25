// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A call on the air when its signal goes away in the engine (a retune, a lost or another source): it ends once.

use super::*;

/// A receiver with a call from the first block on; `flush` ends it. It learns the channel plan of the network, and
/// forgets it at a reset.
#[derive(Default)]
struct CallRx {
    on: bool,
    plan: bool,
}

impl Receiver for CallRx {
    fn mode(&self) -> ModeId {
        ModeId("dmr")
    }
    fn process(&mut self, _iq: &[Complex32], out: &mut RxOutput) {
        if !std::mem::replace(&mut self.on, true) {
            let plan = std::mem::replace(&mut self.plan, true);
            out.decodes.push(Decode::new(self.mode(), if plan { "start, plan known" } else { "start" }));
        }
    }
    fn status(&self) -> RxStatus {
        RxStatus::default()
    }
    fn reset(&mut self) {
        *self = CallRx::default();
    }
    fn flush(&mut self) -> RxOutput {
        let mut o = RxOutput::default();
        if std::mem::take(&mut self.on) {
            o.decodes.push(Decode::new(self.mode(), "end"));
        }
        o
    }
}

/// The decodes of an engine with a call on the air, after `act` and the next call.
fn after(act: impl FnOnce(&Engine, &std::sync::atomic::AtomicBool)) -> Vec<String> {
    let mut once = Some(act);
    first(3, |e, pulled| {
        if let Some(act) = once.take() {
            act(e, pulled);
        }
    })
}

/// The first `n` decodes, with one action per call start.
fn first(n: usize, mut act: impl FnMut(&Engine, &std::sync::atomic::AtomicBool)) -> Vec<String> {
    let mut src = tone_src(10e3);
    src.realtime = true;
    let (mut f, _) = factories(src.clone(), 0, None);
    f.make_receiver = Box::new(|_| Some(Box::new(CallRx::default()) as Box<dyn Receiver>));
    let pulled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let p2 = pulled.clone();
    f.open_source = Box::new(move |_, _| {
        let s = FakeSource { c: src.clone(), n: 0, center: 100e6 };
        Ok(Box::new(Pulled(s, p2.clone())) as Box<dyn Source>)
    });
    let mut c = cfg(ModeId("dmr"), 0.0, false);
    c.source = SourceKind::RtlTcp { host: "none".into(), port: 1 };
    let e = Engine::spawn_with(c, true, f);
    let mut got: Vec<String> = Vec::new();
    let t0 = Instant::now();
    while got.len() < n && t0.elapsed() < Duration::from_secs(4) {
        for d in e.take_decodes(100) {
            if d.summary.starts_with("start") {
                act(&e, &pulled);
            }
            got.push(d.summary);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    got
}

/// A frequency that the source refuses (the engine tunes a little beside it).
const NOT_TUNED: Hz = 9e9;

/// A source whose cable can be pulled for one read.
struct Pulled(FakeSource, Arc<std::sync::atomic::AtomicBool>);

impl Source for Pulled {
    fn sample_rate(&self) -> f64 {
        self.0.sample_rate()
    }
    fn center_frequency(&self) -> Hz {
        self.0.center_frequency()
    }
    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        if f > NOT_TUNED - 1e6 {
            return Err(Error::Device("no such frequency".into()));
        }
        self.0.set_center_frequency(f)
    }
    fn set_gain(&mut self, db: Option<f32>) -> Result<()> {
        self.0.set_gain(db)
    }
    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        if self.1.swap(false, Ordering::Relaxed) {
            return Err(Error::Device("cable pulled".into()));
        }
        self.0.read(out)
    }
    fn is_realtime(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        "fake".into()
    }
}

#[test]
fn a_call_ends_when_its_signal_goes_away() {
    let want = ["start", "end", "start"];
    assert_eq!(after(|e, _| assert!(e.send(Command::SetOffset(25e3)))), want, "offset");
    assert_eq!(after(|e, _| assert!(e.send(Command::SetCenter(101e6)))), want, "centre");
    // the same radio on the same frequency goes on with what it knows of the network
    let kept = ["start", "end", "start, plan known"];
    assert_eq!(after(|_, p| p.store(true, Ordering::Relaxed)), kept, "lost source");
    // the signal does not go away: a frequency that the radio refuses, a small step on the same signal
    assert_eq!(after(|e, _| assert!(e.send(Command::SetCenter(NOT_TUNED)))), ["start"], "a frequency the radio refuses");
    assert_eq!(after(|e, _| assert!(e.send(Command::SetOffset(500.0)))), ["start"], "the same signal");
    // the user drags the picture: the radio moves and the channel stays
    let drag = |e: &Engine, _: &std::sync::atomic::AtomicBool| {
        for d in [5e3, 10e3, 15e3] {
            assert!(e.send(Command::SetTuning { center: 100e6 + d, offset: -d }));
        }
    };
    assert_eq!(after(drag), ["start"], "a drag of the picture");
    let other = SourceKind::RtlTcp { host: "other".into(), port: 2 };
    assert_eq!(after(|e, _| assert!(e.send(Command::SetSource(other)))), want, "another source");
}

#[test]
fn a_call_that_began_in_a_drag_ends_at_a_jump_and_at_rest() {
    // the call of before, the one after the first step, and the one on the way: each has its end
    let want = ["start", "end", "start", "end", "start, plan known", "end", "start"];
    for to in [Some(60e3), None] {
        // The engine can coalesce pending offsets. Move again only once
        // the call at the preceding offset really exists.
        let mut drag = [Some(5e3), Some(10e3), to].into_iter().flatten();
        let got = first(7, |e, _| {
            if let Some(o) = drag.next() {
                assert!(e.send(Command::SetOffset(o)));
            }
        });
        assert_eq!(got, want, "{to:?}");
    }
}
