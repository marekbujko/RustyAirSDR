// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The recorder does the IQ requests of other panels
//! (`Requests::record_iq`, see `panels::iq_request`) and the Record key.

use super::*;

impl RecorderPanel {
    /// Start or stop the IQ recording when a panel asked for it.
    pub(super) fn take_record_iq(&mut self, cx: &PanelCtx<'_>) {
        match crate::panels::iq_request::take() {
            Some(true) if !self.iq.active() => self.start_iq(cx),
            Some(false) if self.iq.active() => self.iq.stop(),
            _ => {}
        }
        if crate::panels::iq_request::take_audio_toggle() {
            if self.audio.active() {
                self.stop_audio();
            } else if !cx.snapshot.running {
                (self.error, self.error_iq) = (record_slot::STOPPED.to_owned(), true);
            } else {
                self.start_audio(cx.mode.0, cx.center + cx.offset, cx.snapshot);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_air_sdr_core::{ModeId, Station};

    #[test]
    fn the_record_key_of_a_stopped_receiver_says_why_it_records_nothing() {
        let mut p = RecorderPanel::default();
        let (snap, st) = (rusty_air_sdr_engine::Snapshot::default(), Station::default());
        let mut req = crate::panels::Requests::default();
        let cx = PanelCtx {
            snapshot: &snap,
            new_decodes: &[],
            new_text: &[],
            mode: ModeId("nfm"),
            center: 446e6,
            offset: 0.0,
            station: &st,
            identify: None,
            identify_all: None,
            whole_span: false,
            follow_calls: false,
            muted: false,
            source: None,
            new_memories: &[],
            requests: &mut req,
        };
        crate::panels::iq_request::post_audio_toggle();
        p.take_record_iq(&cx);
        assert!(!p.audio.active() && p.error == record_slot::STOPPED);
    }

    /// The file was named after the tuned channel, also while the sound of a second mode was saved in it.
    #[test]
    fn the_audio_file_has_the_mode_and_the_frequency_of_the_sound_in_it() {
        use rusty_air_sdr_engine::{SecondSpec, Snapshot};
        let dir = std::env::temp_dir().join(format!("rec-second-name-test-{}", std::process::id()));
        let st = Station::default();
        let failed = Some("does not fit in the captured band".to_owned());
        // the last one: just after Start, the second mode begins with the first samples
        for (audio, active, note) in [(true, true, None), (false, true, None), (true, false, failed), (true, false, None)] {
            let mut p = RecorderPanel::default();
            p.s.dir = dir.to_string_lossy().into_owned();
            let mut snap = Snapshot { running: true, sample_rate: 2.4e6, ..Default::default() };
            snap.second.spec = Some(SecondSpec { mode: ModeId("nfm"), freq: 88.9e6, audio, call: false });
            snap.second.active = active;
            let second = audio && note.is_none();
            snap.second.note = note;
            let mut req = crate::panels::Requests::default();
            let cx = PanelCtx {
                snapshot: &snap,
                new_decodes: &[],
                new_text: &[],
                mode: ModeId("fm"),
                center: 89.0e6,
                offset: 0.6e6,
                station: &st,
                identify: None,
                identify_all: None,
                whole_span: false,
                follow_calls: false,
                muted: false,
                source: None,
                new_memories: &[],
                requests: &mut req,
            };
            crate::panels::iq_request::post_audio_toggle();
            p.take_record_iq(&cx);
            assert!(p.audio.active(), "{}", p.error);
            let name = p.audio.stats().path.file_name().expect("a name").to_string_lossy().into_owned();
            let (mode, freq) = if second { ("nfm", 88.9e6) } else { ("fm", 89.6e6) };
            let want = audio_file_name(mode, freq, Utc::now());
            let start = |n: &str| n.split("MHz").next().map(str::to_owned);
            assert_eq!(start(&name), start(&want));
            // a change is still a change of the tuned channel: the recording goes on in the next frame
            assert!(!p.keep_or_stop(&cx) && p.audio.active());
            p.stop_audio();
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_request_of_a_panel_starts_and_stops_the_iq_recording() {
        let dir = std::env::temp_dir().join(format!("iq-request-test-{}", std::process::id()));
        let mut p = RecorderPanel::default();
        p.s.dir = dir.to_string_lossy().into_owned();
        p.s.sigmf = false;
        let snap = rusty_air_sdr_engine::Snapshot { sample_rate: 2.4e6, ..Default::default() };
        let st = Station::default();
        let mut req = crate::panels::Requests::default();
        let cx = PanelCtx {
            snapshot: &snap,
            new_decodes: &[],
            new_text: &[],
            mode: ModeId("nfm"),
            center: 446e6,
            offset: 0.0,
            station: &st,
            identify: None,
            identify_all: None,
            whole_span: false,
            follow_calls: false,
            muted: false,
            source: None,
            new_memories: &[],
            requests: &mut req,
        };
        crate::panels::iq_request::post(Some(true));
        p.take_record_iq(&cx);
        assert!(p.iq.active(), "{}", p.error);
        p.take_record_iq(&cx);
        assert!(p.iq.active());
        crate::panels::iq_request::post(Some(false));
        p.take_record_iq(&cx);
        assert!(!p.iq.active());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_iq_recording_ends_with_the_receiver_but_waits_for_its_start() {
        let dir = std::env::temp_dir().join(format!("iq-stop-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("folder");
        let mut p = RecorderPanel::default();
        let start = |p: &mut RecorderPanel, name: &str| p.iq.start(&dir.join(name), IqRecOptions::default()).expect("starts");
        start(&mut p, "a.sigmf-data");
        p.end_iq_with_receiver(false);
        assert!(p.iq.active(), "asked for before the start");
        p.end_iq_with_receiver(true);
        assert!(p.iq.active());
        p.end_iq_with_receiver(false);
        assert!(!p.iq.active(), "the receiver stopped");
        // the next one waits for a start again
        start(&mut p, "b.sigmf-data");
        p.end_iq_with_receiver(false);
        assert!(p.iq.active());
        p.iq.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_empty_folder_field_shows_the_default_folder() {
        let mut p = RecorderPanel::default();
        p.s.dir = " ".into();
        assert_eq!(p.folder(), default_dir("Recordings"));
        p.s.dir = "/tmp/x".into();
        assert_eq!(p.folder(), "/tmp/x");
    }
}
