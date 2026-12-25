// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Automatic gain at every open of a radio: set again when the user chose it,
//! and never over a gain in the radio's arguments when nobody did.

use super::*;
use std::sync::Mutex;

/// A radio that opens with the gain of its arguments ("30", or "" for
/// automatic gain), and writes down its opens and what it is told.
struct GainSource {
    inner: FakeSource,
    gain: Option<f32>,
    /// The cable is pulled when this is set (it is then set back).
    pull: Arc<Mutex<bool>>,
    log: Log,
}

type Log = Arc<Mutex<Vec<String>>>;

impl Source for GainSource {
    fn sample_rate(&self) -> f64 {
        self.inner.sample_rate()
    }
    fn center_frequency(&self) -> Hz {
        self.inner.center_frequency()
    }
    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        self.inner.set_center_frequency(f)
    }
    fn set_gain(&mut self, db: Option<f32>) -> Result<()> {
        self.gain = db;
        self.log.lock().unwrap().push(format!("{db:?}"));
        Ok(())
    }
    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        if std::mem::take(&mut *self.pull.lock().unwrap()) {
            return Err(Error::Device("cable pulled".into()));
        }
        self.inner.read(out)
    }
    fn is_realtime(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        "radio".into()
    }
    /// What the radio has now, for the snapshot.
    fn notes(&self) -> Vec<String> {
        vec![format!("{:?}", self.gain)]
    }
}

struct Bench {
    e: Engine,
    log: Log,
    pull: Arc<Mutex<bool>>,
}

fn device(args: &str) -> SourceKind {
    SourceKind::Device {
        driver: "radio".into(),
        args: args.into(),
    }
}

impl Bench {
    fn new(args: &str) -> Bench {
        let (log, pull) = (Log::default(), Arc::new(Mutex::new(false)));
        let (l2, p2) = (log.clone(), pull.clone());
        let (mut f, _) = factories(tone_src(0.0), 0, None);
        f.rate_follows_mode = |_| true;
        f.open_source = Box::new(move |k: &SourceKind, _r: &crate::deps::OpenRequest| {
            let SourceKind::Device { args, .. } = k else {
                return Err(Error::Unsupported("another source".into()));
            };
            l2.lock().unwrap().push("open".into());
            let c = FakeCfg {
                realtime: true,
                ..tone_src(0.0)
            };
            Ok(Box::new(GainSource {
                inner: FakeSource {
                    c,
                    n: 0,
                    center: 100e6,
                },
                gain: args.parse().ok(),
                pull: p2.clone(),
                log: l2.clone(),
            }))
        });
        let mut c = cfg(ModeId("ais"), 0.0, false);
        c.source = device(args);
        let e = Engine::spawn_with(c, true, f);
        Bench { e, log, pull }
    }

    /// Waits until the radio is open for the `n`th time with this gain;
    /// gives all that happened to it.
    fn wait(&self, n: usize, gain: &str) -> Vec<String> {
        let opens = || {
            let log = self.log.lock().unwrap();
            log.iter().filter(|l| *l == "open").count()
        };
        wait_for(&self.e, 10.0, |s| opens() == n && s.source_notes == [gain]);
        self.log.lock().unwrap().clone()
    }

    fn send(&self, c: Command) {
        assert!(self.e.send(c));
    }

    fn stop_and_start(&self) {
        self.send(Command::Stop);
        wait_for(&self.e, 5.0, |s| !s.running && s.source_notes.is_empty());
        self.send(Command::Start);
    }
}

#[test]
fn automatic_gain_is_set_again_at_every_open() {
    let b = Bench::new("30");
    // nobody asked for automatic gain: the arguments rule, at each open
    assert_eq!(b.wait(1, "Some(30.0)"), ["open"]);
    b.stop_and_start();
    assert_eq!(b.wait(2, "Some(30.0)"), ["open", "open"]);
    // a gain by hand, then automatic
    b.send(Command::SetGain(Some(10.0)));
    b.wait(2, "Some(10.0)");
    b.send(Command::SetGain(None));
    b.wait(2, "None");
    b.log.lock().unwrap().clear();
    // Stop and Start, another rate, a failure: automatic each time
    b.stop_and_start();
    assert_eq!(b.wait(1, "None"), ["open", "None"]);
    b.send(Command::SetSampleRate(Some(1e6)));
    assert_eq!(b.wait(2, "None")[2..], ["open", "None"]);
    *b.pull.lock().unwrap() = true;
    assert_eq!(b.wait(3, "None")[4..], ["open", "None"]);
    // a gain by hand is kept in the same way
    b.send(Command::SetGain(Some(20.0)));
    b.stop_and_start();
    assert_eq!(b.wait(4, "Some(20.0)")[7..], ["open", "Some(20.0)"]);
}

/// The same before and after the radio is open: no race at the first start.
#[test]
fn automatic_gain_asked_before_the_open_is_set_at_the_open() {
    let b = Bench::new("30");
    b.wait(1, "Some(30.0)");
    b.send(Command::Stop);
    wait_for(&b.e, 5.0, |s| !s.running && s.source_notes.is_empty());
    b.send(Command::SetGain(None));
    b.send(Command::Start);
    assert_eq!(b.wait(2, "None"), ["open", "open", "None"]);
}

#[test]
fn automatic_gain_of_one_radio_leaves_the_arguments_of_the_next() {
    let b = Bench::new("");
    b.wait(1, "None");
    b.send(Command::SetGain(None));
    b.send(Command::SetSource(device("25")));
    let log = b.wait(2, "Some(25.0)");
    assert_eq!(log.last().map(String::as_str), Some("open"));
}
