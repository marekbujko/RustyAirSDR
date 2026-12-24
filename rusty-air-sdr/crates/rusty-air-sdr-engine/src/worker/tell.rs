// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What the taps are told of the engine: a start, a stop, a source that was
//! closed and opened again, and the tuning. All taps are told of a change;
//! a new tap is told how things are, and the others then hear nothing.

use super::*;

impl Worker {
    /// Tell the taps what changed, and the new taps what is. The loop calls this between two blocks, and
    /// `step` when an opened source gives its first samples: `Started` comes before that block. A source that is
    /// open but gave nothing yet is not told: it can fail at its first read, again and again.
    pub(super) fn tell_state(&mut self) {
        let open = self.running && self.source.is_some();
        let reading = open && self.gave;
        if reading || !open {
            let reopened = std::mem::take(&mut self.reopened);
            let state = if reading { TapEvent::Started } else { TapEvent::Stopped };
            if reading != self.was_reading || (reading && reopened) {
                self.was_reading = reading;
                self.emit_state(&state);
            } else if reading {
                self.emit_fresh(&state);
            }
        }
        let t = self.tuning();
        if self.last_tuning != Some(t) {
            self.last_tuning = Some(t);
            self.emit_state(&TapEvent::Tuned(&t));
        } else {
            self.emit_fresh(&TapEvent::Tuned(&t));
        }
        self.taps.iter_mut().for_each(|t| t.fresh = false);
    }
    /// An event for the new taps only (they are the last ones of the list).
    fn emit_fresh(&mut self, ev: &TapEvent<'_>) {
        let Some(at) = self.taps.iter().position(|t| t.fresh) else { return };
        let mut new = self.taps.split_off(at);
        let err = dispatch(&mut new, ev, &mut self.tap_commands);
        self.taps.append(&mut new);
        self.after_dispatch(err);
    }
    /// Give an event that does not borrow the worker to the taps.
    pub(super) fn emit_state(&mut self, ev: &TapEvent<'_>) {
        let mut taps = std::mem::take(&mut self.taps);
        let err = dispatch(&mut taps, ev, &mut self.tap_commands);
        self.taps = taps;
        self.after_dispatch(err);
    }
    pub(super) fn after_dispatch(&mut self, err: Option<String>) {
        if let Some(e) = err {
            self.error = Some(e);
            self.taps_changed();
        }
    }
}
