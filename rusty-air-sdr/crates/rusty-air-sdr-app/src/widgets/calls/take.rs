// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Which decodes of a frame are of the calls before a stop or a retune, and which of the calls after it.

use super::{CallsPanel, RETUNE_HZ, SLOT_KEYS, field, get};
use rusty_air_sdr_core::{Decode, ModeId};

impl CallsPanel {
    /// The decodes of a frame, and what the receiver listens to at its end. What came at a stop, and the ends of calls
    /// that came with a new frequency (the receiver gives them before it leaves), are of the calls of before.
    pub fn take(&mut self, d: &[Decode], running: bool, mode: Option<ModeId>, tuned_hz: f64) {
        let left = |t: (Option<ModeId>, f64)| t.0 == mode && (t.1 - tuned_hz).abs() > retune_hz(mode);
        let before = match running {
            false => d.len(),
            true if self.tuned.is_some_and(left) => ends_before(d),
            true => 0,
        };
        self.push(&d[..before]);
        self.scope(running, mode, tuned_hz);
        self.push(&d[before..]);
    }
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

/// Keep a voice call and its trailing end event in the same session for exactly
/// the corrections the engine allows. Other modes can carry secondary calls.
pub(super) fn retune_hz(mode: Option<ModeId>) -> f64 {
    mode.filter(|&id| rusty_air_sdr_modes::outputs::of(id).calls)
        .and_then(rusty_air_sdr_modes::registry::info)
        .map_or(RETUNE_HZ, rusty_air_sdr_engine::same_signal_hz)
}
