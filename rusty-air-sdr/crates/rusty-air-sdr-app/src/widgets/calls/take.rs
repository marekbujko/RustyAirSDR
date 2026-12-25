// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Which decodes of a frame are of the calls before a stop or a retune, and which of the calls after it; the time that
//! passes for a call on the air; and which grants are of one call.

use super::{CHANNEL_KEYS, Call, CallsPanel, RETUNE_HZ, SLOT_KEYS, field, get};
use rusty_air_sdr_core::{Decode, ModeId};
use std::time::SystemTime;

impl CallsPanel {
    /// The decodes of a frame, and what the receiver listens to at its end. What came at a stop, and the ends of calls
    /// that came with a new frequency (the receiver gives them before it leaves), are of the calls of before.
    pub fn take(&mut self, d: &[Decode], running: bool, mode: Option<ModeId>, tuned_hz: f64) {
        let left = |t: (Option<ModeId>, f64)| t.0 == mode && (t.1 - tuned_hz).abs() > RETUNE_HZ;
        let before = match running {
            false => d.len(),
            true if self.tuned.is_some_and(left) => ends_before(d),
            true => 0,
        };
        self.push(&d[..before]);
        self.scope(running, mode, tuned_hz);
        self.push(&d[before..]);
    }

    /// End the calls that have been silent, and count the others; `now` is the wall clock.
    pub fn tick(&mut self, now: SystemTime) {
        for c in self.calls.iter_mut().filter(|c| c.active) {
            if now.duration_since(c.last).is_ok_and(|d| d > c.idle_after()) {
                c.active = false;
                // its end did not come, so it lasted as long as its sound that the recorder holds
                c.live_s = self.desk.as_ref().and_then(|d| d.lock().tapes.get(&c.id).map(|t| t.secs)).unwrap_or(0.0);
            } else {
                c.live_s = now.duration_since(c.start).map_or(0.0, |d| d.as_secs_f64());
            }
        }
        for c in self.calls.iter_mut().filter(|c| !c.active) {
            c.playing = false;
        }
        self.tick_listen(now);
    }
}

/// The grant `d` is of the call `c`, of which only grants came: the same two ends on the same channel.
pub(super) fn same_grant(c: &Call, d: &Decode, from: &str, to: &str, call_id: &str) -> bool {
    let slot = field(d, &SLOT_KEYS).map_or("", |f| f.1);
    let channel = CHANNEL_KEYS.iter().find_map(|k| get(d, k)).unwrap_or("");
    c.channel == channel && c.slot == slot && c.from == from && c.to == to && c.call_id == call_id
}

/// How many of the decodes, up to the last end of a call of before. The first end of each slot can be of such a call;
/// a second one is of a call that began in this frame.
fn ends_before(d: &[Decode]) -> usize {
    let (mut slots, mut n) = (Vec::new(), 0);
    for (i, d) in d.iter().enumerate().filter(|(_, d)| get(d, "duration_s").is_some()) {
        let slot = (d.mode, field(d, &SLOT_KEYS).map(|f| f.1));
        if !slots.contains(&slot) {
            slots.push(slot);
            n = i + 1;
        }
    }
    n
}
