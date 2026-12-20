// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The history of the waterfall as dB rows (to save it as a picture).

use super::Waterfall;

impl Waterfall {
    /// The newest `n` rows of the history in dB (newest first), each
    /// [`Self::width`] columns (a picture of the waterfall to save).
    pub fn history(&self, n: usize) -> impl Iterator<Item = &[f32]> {
        (0..n.min(self.ring.height())).map(|age| self.ring.row_by_age(age))
    }
}
