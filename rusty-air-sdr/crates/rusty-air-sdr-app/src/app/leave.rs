// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! One receiver while the window draws nothing (`crate::away`): what it
//! does, one run without the window, and the stop from outside.

use super::RustyAirSdrApp;
use crate::away::Work;
use rusty_air_sdr_core::SourceKind;
use std::time::{Duration, Instant};

/// Most time for the last files when the process ends (Android waits some seconds).
const LAST_FILES: Duration = Duration::from_secs(2);

impl RustyAirSdrApp {
    pub(crate) fn work(&self) -> Work {
        let alone = self.panels.iter().any(|p| p.uses_radio());
        let (running, what) = self.rx_summary();
        Work {
            receiving: running || alone,
            recording: self.recording(),
            radio: !matches!(self.sent.source, None | Some(SourceKind::TestSignal(_) | SourceKind::File { .. })),
            what,
        }
    }

    pub(crate) fn run_hidden(&mut self) {
        let ctx = self.egui_ctx.clone();
        self.background(&ctx);
    }

    /// The Stop button of the notification: the recordings first, then the receiver.
    pub(crate) fn stop_all(&mut self) {
        for p in &mut self.panels {
            p.stop_all();
        }
        self.stop();
    }

    /// The process ends: every file is closed.
    pub(crate) fn finish(&mut self) {
        eframe::App::on_exit(self, None);
        let end = Instant::now() + LAST_FILES;
        while self.recording() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::app::Options;
    use crate::away::Workers;
    use crate::receivers::Receivers;
    use std::time::{Duration, Instant};

    /// Runs the receivers without a window until `f` holds.
    fn until(rx: &mut Receivers, what: &str, f: impl Fn(&Receivers) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !f(rx) {
            assert!(Instant::now() < end, "{what}: {:?}", rx.work());
            rx.run_hidden();
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn receivers() -> Receivers {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        Receivers::new(&cc, Options { autostart: true, ..Options::default() })
    }

    #[test]
    fn the_receivers_work_and_stop_without_the_window() {
        let mut rx = receivers();
        until(&mut rx, "it receives", |r| r.work().receiving);
        let w = rx.work();
        assert!(!w.recording && !w.radio && w.what.contains("MHz"), "{w:?}");
        crate::panels::iq_request::post(Some(true));
        until(&mut rx, "it records", |r| r.work().recording);
        assert_eq!(rx.work().title(), "Receiving and recording");
        // the Stop button of the notification
        rx.stop_all();
        assert!(!rx.work().recording, "the recording ends at once");
        until(&mut rx, "it stopped", |r| !r.work().any());
        // the user swipes the app away
        crate::panels::iq_request::post_audio_toggle();
        rx.finish();
        assert!(!rx.work().recording);
    }
}
