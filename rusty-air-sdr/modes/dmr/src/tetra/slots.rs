// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The voice of every timeslot, for recording: the receiver plays one timeslot ([`Voice`] in `voice`), but calls on
//! the other timeslots of the carrier can be on the air at the same time. Each timeslot has a voice path of its own
//! here, whose sound goes to [`RxOutput::streams`] under its timeslot number ("1" to "4"), the way the call decodes
//! name it (`timeslot`), so that the app can save each call. A call that is not played is told in the decodes as
//! "not played", with its call identifier, so that the Calls tab lists it with its timeslot.

use super::rx::TetraReceiver;
use super::voice::{CallEncryption, Slot, Voice, VoiceEvent};
use rusty_air_sdr_core::codec::StreamAudio;
use rusty_air_sdr_core::{Decode, RxOutput};

/// The voice paths of the four timeslots.
pub struct SlotVoices {
    voice: [Voice; 4],
    call: [Option<i32>; 4],
}

impl Default for SlotVoices {
    fn default() -> Self {
        let voice = std::array::from_fn(|i| {
            let mut v = Voice::default();
            v.want_tn = i + 1;
            v
        });
        SlotVoices { voice, call: [None; 4] }
    }
}

impl SlotVoices {
    /// The timeslots whose voice is followed now.
    pub fn followed(&self, tn: usize) -> bool {
        tn >= 1 && self.voice.get(tn - 1).is_some_and(|v| v.timeslot() == tn)
    }

    /// The sound of `seconds` of input of each timeslot.
    pub fn take_audio(&mut self, seconds: f64, out: &mut RxOutput) {
        for (i, v) in self.voice.iter_mut().enumerate() {
            if let Some(block) = v.take_audio(seconds) {
                out.streams.push(StreamAudio { stream: (i + 1).to_string(), block });
            }
        }
    }

    /// The end of the input.
    pub fn flush(&mut self, out: &mut RxOutput) -> Vec<VoiceEvent> {
        let mut ev = Vec::new();
        for (i, v) in self.voice.iter_mut().enumerate() {
            let (e, a) = v.flush();
            ev.extend(e);
            if let Some(block) = a {
                out.streams.push(StreamAudio { stream: (i + 1).to_string(), block });
            }
        }
        ev
    }
}

impl TetraReceiver {
    /// One frame of timeslot `tn` for its own voice path (see `Voice::frame`).
    pub(super) fn slot_frame(&mut self, tn: usize, speech: i64, slot: Slot, enc: CallEncryption, scr: u32, now: f64) {
        let unknown = self.voice.play_unknown;
        let Some(v) = tn.checked_sub(1).and_then(|i| self.slots.voice.get_mut(i)) else { return };
        v.play_unknown = unknown;
        if let Some(e) = v.frame(tn, speech, slot, enc, scr, now) {
            self.slot_event(e, now);
        }
    }

    /// After each block: the timeslots that went quiet.
    pub(super) fn slots_end_of_block(&mut self, now: f64) {
        for i in 0..4 {
            if let Some(e) = self.slots.voice[i].end_of_block(now) {
                self.slot_event(e, now);
            }
        }
    }

    /// The end of the input.
    pub(super) fn slots_flush(&mut self, out: &mut RxOutput) {
        for e in self.slots.flush(out) {
            self.slot_event(e, f64::MAX);
        }
    }

    /// A call on a timeslot that is not played: told in the decodes (the played one has its own).
    fn slot_event(&mut self, e: VoiceEvent, now: f64) {
        let tn = match e {
            VoiceEvent::Start { tn } | VoiceEvent::End { tn, .. } => tn,
        };
        let i = tn.saturating_sub(1).min(3);
        if let VoiceEvent::Start { .. } = e {
            self.slots.call[i] = self.calls.slot_call(tn, now);
        }
        let call = self.slots.call[i];
        if matches!(e, VoiceEvent::End { .. }) {
            self.slots.call[i] = None;
        }
        if self.voice.timeslot() == tn {
            return;
        }
        let mut d = match e {
            VoiceEvent::Start { .. } => {
                Decode::new(super::ID, format!("TETRA clear voice on timeslot {tn} (not played)"))
                    .field("timeslot", tn)
                    .field("voice", "on")
            }
            VoiceEvent::End { sec, frames, .. } => Decode::new(
                super::ID,
                format!("TETRA end of voice on timeslot {tn} (not played), {sec:.1} s, {frames} speech frames"),
            )
            .field("timeslot", tn)
            .field("duration_s", format!("{sec:.2}"))
            .field("voice_frames", frames),
        };
        if let Some(id) = call {
            d = d.field("call_id", id);
        }
        let d = self.with_network(d);
        self.decodes += 1;
        self.out.push(d);
    }
}

#[cfg(test)]
mod tests {
    use super::super::voice::Slot;
    use super::super::voice_tests::{CLEAR, SCR, Set, burst};
    use rusty_air_sdr_core::codec::install_local;
    use std::sync::Arc;

    #[test]
    fn calls_on_two_timeslots_at_once_each_give_their_sound() {
        let _g = install_local(Arc::new(Set));
        let mut rx = super::TetraReceiver::new();
        let b = burst();
        for n in 0..20 {
            let now = f64::from(n) * 0.056;
            for tn in [1, 2] {
                if let Some(e) = rx.voice.frame(tn, i64::from(n), Slot::Traffic(&b), CLEAR, SCR, now) {
                    rx.voice_event(e, now);
                }
                rx.slot_frame(tn, i64::from(n), Slot::Traffic(&b), CLEAR, SCR, now);
            }
        }
        // one timeslot plays; both give their own sound
        assert_eq!(rx.voice.timeslot(), 1);
        let mut out = rusty_air_sdr_core::RxOutput::default();
        rx.slots.take_audio(2.0, &mut out);
        let mut got: Vec<(String, usize)> = out.streams.iter().map(|s| (s.stream.clone(), s.block.samples.len())).collect();
        got.sort();
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!((got[0].0.as_str(), got[1].0.as_str()), ("1", "2"));
        assert!(got.iter().all(|g| g.1 > 8000), "{got:?}");
        // the timeslot that is not played is told once, as not played; the played one by the receiver's own decode
        let summaries: Vec<&str> = rx.out.iter().map(|d| d.summary.as_str()).collect();
        assert_eq!(summaries, ["TETRA clear voice on timeslot 1", "TETRA clear voice on timeslot 2 (not played)"]);
    }
}
