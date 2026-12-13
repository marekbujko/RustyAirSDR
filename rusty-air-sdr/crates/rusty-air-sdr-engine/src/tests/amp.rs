// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! `Command::SetAmp`: the user's amp switch is for the radio it was set on.

use super::*;
use std::sync::Mutex;

/// A radio with an amp; every `set_amp` is written down with the driver's name.
struct AmpSource {
    inner: FakeSource,
    name: String,
    on: bool,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Source for AmpSource {
    fn sample_rate(&self) -> f64 {
        self.inner.sample_rate()
    }
    fn center_frequency(&self) -> Hz {
        self.inner.center_frequency()
    }
    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        self.inner.set_center_frequency(f)
    }
    fn set_gain(&mut self, _db: Option<f32>) -> Result<()> {
        Ok(())
    }
    fn controls(&self) -> rusty_air_sdr_core::SourceControls {
        rusty_air_sdr_core::SourceControls {
            amp: true,
            amp_on: self.on,
            ..Default::default()
        }
    }
    fn set_amp(&mut self, on: bool) -> Result<()> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("{} {on}", self.name));
        self.on = on;
        Ok(())
    }
    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        self.inner.read(out)
    }
    fn is_realtime(&self) -> bool {
        self.inner.is_realtime()
    }
    fn describe(&self) -> String {
        self.name.clone()
    }
}

fn device(driver: &str) -> SourceKind {
    SourceKind::Device {
        driver: driver.into(),
        args: String::new(),
    }
}

fn amp_on(s: &crate::Snapshot) -> Option<bool> {
    s.controls.map(|c| c.amp_on)
}

#[test]
fn the_amp_stays_off_on_another_radio() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let c2 = calls.clone();
    let (mut f, counts) = factories(tone_src(0.0), 1, None);
    let c3 = counts.clone();
    f.open_source = Box::new(move |k: &SourceKind, _r: &crate::deps::OpenRequest| {
        c3.opens.fetch_add(1, Ordering::SeqCst);
        let name = match k {
            SourceKind::Device { driver, .. } => driver.clone(),
            _ => "test".into(),
        };
        Ok(Box::new(AmpSource {
            inner: FakeSource {
                c: tone_src(0.0),
                n: 0,
                center: 100e6,
            },
            name,
            on: false,
            calls: c2.clone(),
        }))
    });
    let mut c = cfg(ModeId("ais"), 0.0, false);
    c.source = device("hackrf");
    let e = Engine::spawn_with(c, true, f);
    wait_for(&e, 5.0, |s| amp_on(s) == Some(false));
    // the user switches the HackRF's amp on
    assert!(e.send(Command::SetAmp(true)));
    wait_for(&e, 5.0, |s| amp_on(s) == Some(true));
    // Start again on the same radio: it opens with the amp on again
    let opens = counts.opens.load(Ordering::SeqCst);
    assert!(e.send(Command::SetSource(device("hackrf"))));
    wait_for(&e, 5.0, |s| {
        counts.opens.load(Ordering::SeqCst) > opens && amp_on(s) == Some(true)
    });
    assert_eq!(*calls.lock().unwrap(), ["hackrf true", "hackrf true"]);
    // another radio: its amp is never switched on, though no "off" came
    let opens = counts.opens.load(Ordering::SeqCst);
    assert!(e.send(Command::SetSource(device("airspyhf"))));
    wait_for(&e, 5.0, |s| {
        counts.opens.load(Ordering::SeqCst) > opens && s.source == "airspyhf" && amp_on(s).is_some()
    });
    assert_eq!(amp_on(&e.snapshot()), Some(false));
    // and back on the first radio: off too, until the user switches it on
    let opens = counts.opens.load(Ordering::SeqCst);
    assert!(e.send(Command::SetSource(device("hackrf"))));
    wait_for(&e, 5.0, |s| {
        counts.opens.load(Ordering::SeqCst) > opens && s.source == "hackrf" && amp_on(s).is_some()
    });
    assert_eq!(amp_on(&e.snapshot()), Some(false));
    assert_eq!(*calls.lock().unwrap(), ["hackrf true", "hackrf true"]);
}
