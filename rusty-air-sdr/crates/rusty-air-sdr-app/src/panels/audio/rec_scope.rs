// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Which sound "Record audio" saves, and the copy on a second output plays,
//! while more than one thing can play. The recorder
//! saves the tuned channel, also while Scan channels play in its place; a
//! second mode that plays is saved instead of the first. Without a line on
//! the screen the user would expect the file to hold what is heard.

use rusty_air_sdr_core::Hz;
use rusty_air_sdr_engine::{SecondSpec, Snapshot};
use rusty_air_sdr_modes::registry;
use std::time::{Duration, Instant};

/// The hover text of "Record audio".
pub(super) const TIP: &str = "Record the sound of the tuned channel. The channels of Scan > Channels have their own Rec.";

/// Who takes the sound, as the start of the line.
pub(super) const RECORD: &str = "Record audio saves";
pub(super) const COPY: &str = "The copy plays";

/// The second mode, while its sound plays (and is recorded) in place of the sound of the first.
fn second(s: &Snapshot) -> Option<SecondSpec> {
    s.second.spec.filter(|m| m.audio && s.second.active && s.running)
}

/// The second mode of [`second`], also while it begins: just after Start, and just after a change of it. The first
/// samples start it, or `note` says why it does not run.
fn asked(s: &Snapshot) -> Option<SecondSpec> {
    s.second.spec.filter(|m| m.audio && s.running && (s.second.active || s.second.note.is_none()))
}

/// A second mode that failed and plays again within this time did not stop: the file goes on.
const RESTART: Duration = Duration::from_secs(1);

/// Whose sound an audio recording holds: the second mode (None: the first), to see when that changes.
#[derive(Debug, Default)]
pub(super) struct Sound {
    second: Option<SecondSpec>,
    /// The second mode does not play since this time, though nobody switched it off.
    failed: Option<Instant>,
}

impl Sound {
    /// For a recording that starts now.
    pub(super) fn of(s: &Snapshot) -> Self {
        Sound { second: asked(s), failed: None }
    }

    /// Why the sound is not that of the start of the recording any more, as the start of a sentence. A trunk
    /// follower goes from call to call with the second mode: that is one recording.
    pub(super) fn change(&mut self, s: &Snapshot, now: Instant) -> Option<&'static str> {
        let new = asked(s);
        let place = |m: Option<SecondSpec>| m.map(|m| (m.mode, m.freq));
        let call = new.or(self.second).is_some_and(|m| m.call);
        if call || place(new) == place(self.second) {
            *self = Sound { second: new, failed: None };
            return None;
        }
        let Some(old) = self.second else { return Some("The second mode plays now") };
        let Some(new) = new else {
            let failed = s.second.spec == Some(old) && now.duration_since(*self.failed.get_or_insert(now)) < RESTART;
            return (!failed).then_some("The second mode does not play any more");
        };
        Some(if new.mode == old.mode { "The frequency of the second mode changed" } else { "The second mode changed" })
    }
}

/// The mode and the frequency of the sound that is recorded, for the name of its file; `mode` and `freq` are the tuned ones.
pub(super) fn recorded<'a>(s: &Snapshot, mode: &'a str, freq: Hz) -> (&'a str, Hz) {
    asked(s).map_or((mode, freq), |m| (m.mode.0, m.freq))
}

/// What `who` takes now; None when only the tuned channel can play.
fn text(s: &Snapshot, who: &str) -> Option<String> {
    if let Some(m) = second(s) {
        return Some(format!("{who} the second mode ({}, {:.5} MHz), which plays now.", registry::name(m.mode), m.freq / 1e6));
    }
    (!s.listen.is_empty()).then(|| {
        let own = if who == RECORD { ": each of those has its own Rec" } else { "" };
        format!("{who} the tuned channel, not the channels of Scan > Channels{own}.")
    })
}

/// The line under the Record audio button and under the switch of the copy.
pub(super) fn line(ui: &mut egui::Ui, s: &Snapshot, who: &str) {
    if let Some(t) = text(s, who) {
        ui.add(egui::Label::new(egui::RichText::new(t).weak()).wrap());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_air_sdr_core::ModeId;
    use rusty_air_sdr_engine::{ListenState, SecondSpec};

    /// A receiver that failed is built again after half a second; the later pauses are longer.
    #[test]
    fn a_short_failure_of_the_second_mode_is_no_change_and_a_long_one_is() {
        let mut s = Snapshot { running: true, ..Snapshot::default() };
        s.second.spec = Some(SecondSpec { mode: ModeId("nfm"), freq: 446e6, audio: true, call: false });
        s.second.active = true;
        let mut failed = s.clone();
        (failed.second.active, failed.second.note) = (false, Some("receiver NFM failed".into()));
        let mut sound = Sound::of(&s);
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        for (ms, now) in [(0, &failed), (600, &failed), (700, &s), (5000, &failed), (5900, &failed)] {
            assert_eq!(sound.change(now, at(ms)), None, "{ms}");
        }
        assert_eq!(sound.change(&failed, at(6100)), Some("The second mode does not play any more"));
    }

    #[test]
    fn says_what_is_saved_when_more_can_play() {
        let mut s = Snapshot { running: true, ..Snapshot::default() };
        assert_eq!(text(&s, RECORD), None);
        s.listen = vec![ListenState::default()];
        assert!(text(&s, RECORD).unwrap().contains("own Rec"));
        assert_eq!(text(&s, COPY).unwrap(), "The copy plays the tuned channel, not the channels of Scan > Channels.");
        s.second.spec = Some(SecondSpec { mode: ModeId("dmr"), freq: 446e6, audio: true, call: false });
        assert!(text(&s, RECORD).unwrap().contains("own Rec"), "the second mode does not run");
        s.second.active = true;
        assert!(text(&s, RECORD).unwrap().contains("446.00000 MHz"));
        s.running = false; // a stopped engine leaves the second mode active
        assert!(!text(&s, RECORD).unwrap().contains("plays now"));
    }
}
