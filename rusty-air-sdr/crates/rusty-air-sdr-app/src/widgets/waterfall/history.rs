// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The history of the waterfall: as dB rows (to save it as a picture), and at a retune.

use super::Waterfall;

impl Waterfall {
    /// The radio's centre went up by `part` of the band. What the next row is made from besides its own frame (the
    /// average in time, the frames of a slow row) must not mix two centres: the average starts again, and the frames
    /// of a slow row move with their frequencies (a row must still come when the retunes do not stop).
    pub fn retuned(&mut self, part: f64) {
        self.smooth = Default::default();
        self.group.shift(part);
        // the detail is of the old centre: it comes again from the band
        self.full_upload |= self.fine_on;
        (self.fine, self.fine_on) = (None, false);
    }

    /// The newest `n` rows of the history in dB (newest first), each
    /// [`Self::width`] columns (a picture of the waterfall to save).
    pub fn history(&self, n: usize) -> impl Iterator<Item = &[f32]> {
        (0..n.min(self.ring.height())).map(|age| self.ring.row_by_age(age))
    }
}
