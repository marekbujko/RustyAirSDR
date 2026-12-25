// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The fine tuning of the FM broadcast receiver.

use super::WfmReceiver;
use rusty_air_sdr_core::{Hz, RetuneRequest};

/// The fine tuning moves the channel when the carrier is this far off (Hz),
/// up to `AFC_MAX` Hz.
const AFC_MIN: f32 = 3_000.0;
const AFC_MAX: f32 = 120_000.0;
/// Samples between two moves of the fine tuning (the mean of the
/// discriminator needs about a second to settle).
pub(super) const AFC_HOLD: u32 = 240_000;

impl WfmReceiver {
    /// The fine tuning: a move of the channel onto the carrier, when it is
    /// off by more than `AFC_MIN`.
    pub(super) fn afc_step(&mut self, n: usize) -> Option<RetuneRequest> {
        self.afc_hold = self.afc_hold.saturating_sub(n as u32);
        if !self.afc || self.afc_hold > 0 || !self.carrier() {
            return None;
        }
        let cfo = self.carrier_offset_hz();
        if !(AFC_MIN..=AFC_MAX).contains(&cfo.abs()) {
            return None;
        }
        self.afc_hold = AFC_HOLD;
        // the mean starts again from the new tuning
        self.dc = 0.0;
        Some(RetuneRequest::Offset(self.offset + f64::from(cfo)))
    }

    /// The channel is now at `offset`: the mean of the discriminator is of the old tuning for a while.
    pub(super) fn afc_tuned(&mut self, offset: Hz) {
        if offset != self.offset {
            self.afc_hold = self.afc_hold.max(AFC_HOLD / 2);
        }
    }
}
