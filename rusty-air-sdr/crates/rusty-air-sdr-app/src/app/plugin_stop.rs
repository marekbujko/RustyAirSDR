// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A mode of a plugin that failed (docs/PLUGINS.md, section 9). The engine runs on, but this receiver gives nothing
//! more until it is made again. For the user that is an error, as a source that failed is: it goes into the error of
//! the snapshot, so the status bar, the phone's line with Retry and the right panel show it as one.

use super::RustyAirSdrApp;
use egui::Ui;
use rusty_air_sdr_core::RxStatus;
use rusty_air_sdr_engine::Snapshot;
use std::sync::Arc;

/// Why the plugin mode stopped; `None` while it runs, and for each other mode.
pub(crate) fn reason(st: &RxStatus) -> Option<&str> {
    st.text.strip_prefix(rusty_air_sdr_plugin::STOPPED).map(str::trim)
}

/// The snapshot with the failure of its plugin mode as its error. An error of the source stays.
fn marked(mut snap: Arc<Snapshot>) -> Arc<Snapshot> {
    if snap.running
        && snap.error.is_none()
        && let Some(why) = reason(&snap.receiver_status)
    {
        let name = snap.mode.map_or("The mode", rusty_air_sdr_modes::registry::name);
        let error = format!("{name} stopped: {why}. Retry starts it again; Tools > Plugins shows the plugin.");
        Arc::make_mut(&mut snap).error = Some(error);
    }
    snap
}

impl RustyAirSdrApp {
    /// Called after each `poll`.
    pub(super) fn mark_stopped_plugin(&mut self) {
        self.snap = marked(std::mem::take(&mut self.snap));
    }

    /// Above the state line of the right panel: the error with Retry. The phone has the two in the line under its top
    /// bar. False: the plugin did not stop.
    pub(super) fn stopped_plugin_line(&mut self, ui: &mut Ui) -> bool {
        let Some(e) = self.snap.error.clone().filter(|_| reason(&self.snap.receiver_status).is_some()) else {
            return false;
        };
        if self.mobile.on {
            return true;
        }
        crate::widgets::tone::Tone::Error.label(ui, format!("Error: {e}"));
        if ui.button("Retry").clicked() {
            self.stop();
            self.start();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_air_sdr_core::ModeId;

    #[test]
    fn a_stopped_plugin_is_an_error_and_a_running_one_is_not() {
        let mut s = Snapshot { running: true, mode: Some(ModeId("acme")), ..Snapshot::default() };
        s.receiver_status.text = "waiting for a burst".into();
        assert_eq!(marked(Arc::new(s.clone())).error, None);
        s.receiver_status.text = "plugin stopped: it panicked at src/lib.rs:7: no table".into();
        let e = marked(Arc::new(s.clone())).error.clone().unwrap();
        assert!(e.starts_with("acme stopped: it panicked at src/lib.rs:7: no table. Retry"), "{e}");
        // the source is the first cause
        s.error = Some("no such device".into());
        assert_eq!(marked(Arc::new(s.clone())).error.as_deref(), Some("no such device"));
        (s.error, s.running) = (None, false);
        assert_eq!(marked(Arc::new(s)).error, None);
    }
}
