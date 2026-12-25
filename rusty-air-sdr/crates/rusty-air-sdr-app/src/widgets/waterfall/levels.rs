// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The colours of the waterfall: which levels in dB they span.

use crate::colormap::level;
use crate::widgets::band_edges::{ROW_SHARE, floor_of};
use egui::Color32;

/// How the waterfall maps dB to colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WfLevels {
    /// The same dB range for every row (set by hand, or the automatic
    /// levels of the whole view): (bottom, top).
    Fixed(f32, f32),
    /// Each row from its own noise floor (automatic levels, "Levels per
    /// row"): the colours start `below` dB under the floor of the row as
    /// it is on the screen and span `span` dB. A gain change then shows at
    /// once, does not colour the old rows again, and the noise sits at the
    /// same colour however many bins a column of the screen takes.
    PerRow { below: f32, span: f32 },
}

impl WfLevels {
    /// The dB range for `row`, the columns of a row on the screen that the
    /// noise floor is taken from.
    pub fn for_row(&self, row: &[f32]) -> (f32, f32) {
        self.over(|| floor_of(row, ROW_SHARE))
    }

    /// The dB range for a row with the noise floor `floor`.
    pub fn over(&self, floor: impl FnOnce() -> Option<f32>) -> (f32, f32) {
        match *self {
            WfLevels::Fixed(lo, hi) => (lo, hi),
            WfLevels::PerRow { below, span } => match floor() {
                Some(f) => (f - below, f - below + span),
                // no data: all black
                None => (0.0, 1.0),
            },
        }
    }

    /// True when the colours of the rows drawn with `self` differ from the
    /// ones with `other` enough to draw them all again.
    pub(super) fn differs(&self, other: &WfLevels) -> bool {
        match (*self, *other) {
            (WfLevels::Fixed(a, b), WfLevels::Fixed(c, d)) => (a - c).abs() >= 1.0 || (b - d).abs() >= 1.0,
            (WfLevels::PerRow { below: a, span: b }, WfLevels::PerRow { below: c, span: d }) => (a - c).abs() >= 0.25 || (b - d).abs() >= 0.25,
            _ => true,
        }
    }
}

/// Colour one row with a 256-entry table.
pub(super) fn color_row(db: &[f32], lut: &[Color32; 256], min_db: f32, max_db: f32, out: &mut Vec<Color32>) {
    out.clear();
    out.extend(
        db.iter()
            .map(|&v| lut[(level(v, min_db, max_db) * 255.0 + 0.5) as usize]),
    );
}
