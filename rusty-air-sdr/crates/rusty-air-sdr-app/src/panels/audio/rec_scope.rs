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
    /// follower goes from call to call with the second mode: that is one recording, but not when it began with the
    /// second mode of the user.
    pub(super) fn change(&mut self, s: &Snapshot, now: Instant) -> Option<&'static str> {
        let own = self.second.filter(|m| !m.call);
        // one that begins to play counts when it is active: before that it may turn out not to fit in the band
        let new = if own.is_some() { asked(s) } else { second(s) };
        let place = |m: Option<SecondSpec>| m.map(|m| (m.mode, m.freq));
        let same = place(new) == place(self.second);
        if same || (own.is_none() && new.is_none_or(|m| m.call)) {
            // a call in the place of the user's own second mode does not make the recording one of calls
            *self = Sound { second: if same { own.or(new) } else { new }, failed: None };
            return None;
        }
        let Some(old) = own else { return Some("The second mode plays now") };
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

    /// What plays at a time of a recording: the second mode of the user or of a call on this frequency, or none.
    fn plays(m: Option<(f64, bool)>) -> Snapshot {
        let mut s = Snapshot { running: true, ..Snapshot::default() };
        s.second.spec = m.map(|(freq, call)| SecondSpec { mode: ModeId("dmr"), freq, audio: true, call });
        s.second.active = m.is_some();
        s
    }

    /// The recording of the user's own second mode went on with a call, and then with the control channel.
    #[test]
    fn a_call_goes_on_only_in_a_recording_without_a_second_mode_of_the_user() {
        const OWN: Option<(f64, bool)> = Some((446e6, false));
        const CALL: Option<(f64, bool)> = Some((446e6, true));
        const NEXT: Option<(f64, bool)> = Some((447e6, true));
        let moved = Some("The frequency of the second mode changed");
        // what plays, one after the other, and what the last of them says
        for (steps, want) in [
            (vec![None, CALL, NEXT, None, CALL], None),
            (vec![CALL, None, NEXT], None),
            (vec![OWN, NEXT], moved),
            (vec![NEXT, OWN], Some("The second mode plays now")),
            // the same place is the same sound, but the recording stays that of the user
            (vec![OWN, CALL], None),
            (vec![OWN, CALL, NEXT], moved),
            (vec![CALL, OWN, NEXT], moved),
            (vec![OWN, CALL, None], Some("The second mode does not play any more")),
        ] {
            let t = Instant::now();
            let mut sound = Sound::of(&plays(steps[0]));
            let said: Vec<_> = steps[1..].iter().map(|m| sound.change(&plays(*m), t)).collect();
            let (last, before) = said.split_last().expect("two steps");
            assert!(before.iter().all(Option::is_none), "{steps:?}: {said:?}");
            assert_eq!(*last, want, "{steps:?}");
        }
    }

    /// After a change of the second mode there is no note until the next samples: one that does not fit seemed to play.
    #[test]
    fn a_second_mode_that_does_not_fit_does_not_end_the_recording() {
        for before in [None, Some((447e6, true))] {
            let mut sound = Sound::of(&plays(before));
            let t = Instant::now();
            let mut s = plays(Some((900e6, false)));
            s.second.active = false;
            assert_eq!(sound.change(&s, t), None, "{before:?}: not known yet");
            s.second.note = Some("does not fit in the captured band".into());
            assert_eq!(sound.change(&s, t), None, "{before:?}");
            assert_eq!(sound.change(&plays(Some((446e6, false))), t), Some("The second mode plays now"), "{before:?}");
        }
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
