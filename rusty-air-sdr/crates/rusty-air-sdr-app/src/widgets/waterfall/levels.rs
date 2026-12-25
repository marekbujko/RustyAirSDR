// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The colours of the waterfall: which levels in dB they span.

use crate::colormap::level;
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
    /// The dB range for `row`, the row as it is on the screen.
    pub fn for_row(&self, row: &[f32]) -> (f32, f32) {
        match *self {
            WfLevels::Fixed(lo, hi) => (lo, hi),
            WfLevels::PerRow { below, span } => match row_floor(row) {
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

/// The noise floor of a row as the screen shows it: its 10th percentile
/// (as OnAir's waterfall). Low enough that a band mostly filled by signals
/// still has its floor under them; the columns hold the most of their
/// bins, so this is the floor of what is drawn, not of the bins. None when
/// the row has no data.
pub fn row_floor(row: &[f32]) -> Option<f32> {
    let mut v: Vec<f32> = row.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    let k = v.len() / 10;
    let (_, f, _) = v.select_nth_unstable_by(k, f32::total_cmp);
    Some(*f)
}

/// Colour one row with a 256-entry table.
pub(super) fn color_row(db: &[f32], lut: &[Color32; 256], min_db: f32, max_db: f32, out: &mut Vec<Color32>) {
    out.clear();
    out.extend(
        db.iter()
            .map(|&v| lut[(level(v, min_db, max_db) * 255.0 + 0.5) as usize]),
    );
}
