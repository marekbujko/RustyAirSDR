// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The waterfall: a ring of spectrum rows in an egui texture, newest on top.
//! A row is added only when `Snapshot::spectrum_seq` changes. The ring keeps
//! the levels in dB for the whole band, so a new colour map, range, zoom or
//! pan draws the old rows again. The texture holds only the part on the screen.

pub use super::waterfall_detail::DetailRow;
use super::waterfall_detail::Fine;
use super::waterfall_look::RowSmoother;
use super::waterfall_rate::{RowCombine, RowGroup};
use crate::colormap::{ColorMap, level};
use egui::{Color32, ColorImage, Rect, TextureHandle, TextureOptions, Ui, pos2};
use std::ops::Range;

/// Widest texture we make (the view is reduced to this many columns).
pub const MAX_COLUMNS: usize = 4096;
/// Widest history row (a larger spectrum is reduced to this many columns).
pub const RING_COLUMNS: usize = 4096;
/// Tallest history in rows.
pub const MAX_ROWS: usize = 2048;
const MIN_ROWS: usize = 16;

/// Reduce `src` to `dst` columns, keeping the maximum of each group of bins
/// (a narrow carrier must not vanish). If `dst >= src.len()` the input is copied.
pub fn reduce_max(src: &[f32], dst: usize) -> Vec<f32> {
    if dst == 0 || src.is_empty() {
        return Vec::new();
    }
    if dst >= src.len() {
        return src.to_vec();
    }
    (0..dst)
        .map(|i| {
            let a = i * src.len() / dst;
            let b = ((i + 1) * src.len() / dst).max(a + 1);
            src[a..b]
                .iter()
                .copied()
                .filter(|v| !v.is_nan())
                .fold(f32::NEG_INFINITY, f32::max)
        })
        .collect()
}

/// The ring of rows (levels in dB). `head` is the newest row; older rows
/// follow it downwards and wrap at the end.
#[derive(Debug, Clone)]
pub struct Ring {
    width: usize,
    height: usize,
    db: Vec<f32>,
    head: usize,
}

impl Ring {
    pub fn new(width: usize, height: usize) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        Ring {
            width,
            height,
            db: vec![f32::NEG_INFINITY; width * height],
            head: 0,
        }
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn head(&self) -> usize {
        self.head
    }

    /// Add a row (it must be `width` long; extra values are cut, missing ones are -inf).
    pub fn push(&mut self, row: &[f32]) {
        self.head = (self.head + self.height - 1) % self.height;
        let dst = &mut self.db[self.head * self.width..(self.head + 1) * self.width];
        for (i, d) in dst.iter_mut().enumerate() {
            *d = row.get(i).copied().unwrap_or(f32::NEG_INFINITY);
        }
    }

    /// An empty ring of `width` columns with the height and the newest row
    /// of this one (a row added to both is then at the same place in both).
    pub fn like(&self, width: usize) -> Ring {
        Ring { head: self.head, ..Ring::new(width, self.height) }
    }

    pub fn stored_row_mut(&mut self, r: usize) -> &mut [f32] {
        &mut self.db[r * self.width..(r + 1) * self.width]
    }

    /// The row in storage order `r`.
    pub fn stored_row(&self, r: usize) -> &[f32] {
        &self.db[r * self.width..(r + 1) * self.width]
    }

    /// The row `age` steps old (0 = newest).
    pub fn row_by_age(&self, age: usize) -> &[f32] {
        self.stored_row((self.head + age) % self.height)
    }

    /// Moves every row `cols` columns to the right (to the left when
    /// negative). The columns that become free are -inf.
    pub fn shift(&mut self, cols: isize) {
        let w = self.width;
        if cols == 0 {
            return;
        }
        if cols.unsigned_abs() >= w {
            self.db.fill(f32::NEG_INFINITY);
            return;
        }
        let k = cols.unsigned_abs();
        for row in self.db.chunks_exact_mut(w) {
            if cols > 0 {
                row.copy_within(..w - k, k);
                row[..k].fill(f32::NEG_INFINITY);
            } else {
                row.copy_within(k.., 0);
                row[w - k..].fill(f32::NEG_INFINITY);
            }
        }
    }

    /// Change the count of rows, keeping the newest ones.
    pub fn set_height(&mut self, height: usize) {
        let height = height.max(1);
        if height == self.height {
            return;
        }
        let mut n = Ring::new(self.width, height);
        for age in 0..height.min(self.height) {
            n.db[age * self.width..(age + 1) * self.width].copy_from_slice(self.row_by_age(age));
        }
        *self = n;
    }
}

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
    fn differs(&self, other: &WfLevels) -> bool {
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
fn color_row(db: &[f32], lut: &[Color32; 256], min_db: f32, max_db: f32, out: &mut Vec<Color32>) {
    out.clear();
    out.extend(
        db.iter()
            .map(|&v| lut[(level(v, min_db, max_db) * 255.0 + 0.5) as usize]),
    );
}

/// The waterfall widget state.
pub struct Waterfall {
    ring: Ring,
    texture: Option<TextureHandle>,
    last_seq: Option<u64>,
    /// The map and the levels of the colours in the texture.
    colored: Option<(ColorMap, WfLevels)>,
    lut: [Color32; 256],
    full_upload: bool,
    scratch: Vec<Color32>,
    /// The columns of the ring that the texture shows, and its width.
    shown: (Range<usize>, usize),
    /// The finer history of the part of the band that the engine sends a
    /// detail for, and whether the texture shows it.
    fine: Option<Fine>,
    fine_on: bool,
    /// The smoothing in time of the band's rows and of the detail's.
    smooth: [RowSmoother; 2],
    /// Frames a row (1: a row for every frame), how they are put together,
    /// and the running row.
    rate: (u64, RowCombine),
    group: RowGroup,
    /// Rows since the history was cleared, and rows since the speed last
    /// changed while older rows were on screen (their time scale differs).
    speed_rows: (u64, Option<u64>),
}

impl Default for Waterfall {
    fn default() -> Self {
        Waterfall {
            ring: Ring::new(1, MIN_ROWS),
            texture: None,
            last_seq: None,
            colored: None,
            lut: ColorMap::Turbo.lut(),
            full_upload: true,
            scratch: Vec::new(),
            shown: (0..1, 1),
            fine: None,
            fine_on: false,
            smooth: Default::default(),
            rate: (1, RowCombine::Peak),
            group: RowGroup::default(),
            speed_rows: (0, None),
        }
    }
}

/// The columns of a ring of `width` columns that touch the part `lo..hi`
/// of the band (fractions, 0 = the low edge). At least one column.
pub fn view_columns(width: usize, lo: f64, hi: f64) -> Range<usize> {
    let w = width.max(1);
    let (lo, hi) = if lo.is_finite() && hi.is_finite() && hi > lo { (lo, hi) } else { (0.0, 1.0) };
    let a = ((lo * w as f64).floor().max(0.0) as usize).min(w - 1);
    let b = ((hi * w as f64).ceil().max(0.0) as usize).clamp(a + 1, w);
    a..b
}

impl Waterfall {
    /// Columns of the history.
    pub fn width(&self) -> usize {
        self.ring.width()
    }

    /// The newest `n` rows of the history in dB (newest first), each
    /// [`Self::width`] columns (a picture of the waterfall to save).
    pub fn history(&self, n: usize) -> impl Iterator<Item = &[f32]> {
        (0..n.min(self.ring.height())).map(|age| self.ring.row_by_age(age))
    }

    /// The columns on the screen and the width of the texture (tests).
    #[cfg(test)]
    pub fn shown(&self) -> (Range<usize>, usize) {
        self.shown.clone()
    }

    /// Moves the history `cols` columns to the right (the view moved to
    /// lower frequencies) or to the left (negative), so the old rows stay
    /// at their frequencies after a retune.
    pub fn shift(&mut self, cols: isize) {
        if cols != 0 {
            self.ring.shift(cols);
            self.group.reset();
            // the detail is of the old centre: it comes again from the band
            (self.fine, self.fine_on) = (None, false);
            self.full_upload = true;
        }
    }

    /// Forget the history (new source or FFT size).
    pub fn clear(&mut self) {
        self.ring = Ring::new(self.ring.width(), self.ring.height());
        self.group.reset();
        (self.fine, self.fine_on) = (None, false);
        self.full_upload = true;
        self.speed_rows = (0, None);
    }

    /// Rows made since the speed last changed, when rows of the old speed
    /// are still on screen (the time scale holds only for the newer ones).
    pub fn rows_since_speed_change(&self) -> Option<u64> {
        self.speed_rows.1
    }

    /// The history that the texture shows.
    fn active(&self) -> &Ring {
        match &self.fine {
            Some(f) if self.fine_on => &f.ring,
            _ => &self.ring,
        }
    }

    /// True when the finer history is on the screen (tests).
    #[cfg(test)]
    pub fn fine_shown(&self) -> bool {
        self.fine_on && self.fine.is_some()
    }

    /// Colour the part of a row that is on the screen.
    fn render_row(&mut self, stored: usize, levels: WfLevels) {
        let (cols, tex_w) = self.shown.clone();
        let row = self.active().stored_row(stored);
        let part = row.get(cols).unwrap_or(row);
        let shown = reduce_max(part, tex_w);
        let (lo, hi) = levels.for_row(&shown);
        color_row(&shown, &self.lut, lo, hi, &mut self.scratch);
        self.scratch.resize(tex_w, Color32::BLACK);
    }

    /// A row for every `frames` spectrum frames (1: every frame), put
    /// together as `how` says ([`super::waterfall_rate`]).
    pub fn set_row_rate(&mut self, frames: u64, how: RowCombine) {
        if frames.max(1) != self.rate.0 && self.speed_rows.0 > 0 {
            self.speed_rows.1 = Some(0);
        }
        self.rate = (frames.max(1), how);
    }

    /// As [`Waterfall::feed`], with the rows averaged over time first
    /// (`tau` seconds at `fps` frames a second; 0: as they are), then put
    /// together into slower rows when [`Waterfall::set_row_rate`] says so.
    pub fn feed_smoothed(&mut self, spectrum: &[f32], seq: u64, detail: Option<DetailRow<'_>>, tau: f32, fps: f32) -> bool {
        if spectrum.is_empty() || self.last_seq == Some(seq) {
            return false;
        }
        let mut sm = std::mem::take(&mut self.smooth);
        let [band, fine] = &mut sm;
        let row = band.smooth(spectrum, (0.0, 1.0), tau, fps);
        let detail = detail.map(|d| if d.fresh { DetailRow { db: fine.smooth(d.db, d.span, tau, fps), ..d } } else { d });
        let added = if self.rate.0 > 1 {
            let mut group = std::mem::take(&mut self.group);
            let added = match group.add(row, seq, detail, self.rate.0, self.rate.1) {
                Some((row, detail)) => self.feed(row, seq, detail),
                None => false,
            };
            self.group = group;
            added
        } else {
            self.feed(row, seq, detail)
        };
        self.smooth = sm;
        added
    }

    /// Add the spectrum of the whole band as a row if `seq` is new. Returns
    /// true if a row was added. The history keeps up to [`RING_COLUMNS`]
    /// columns, so a zoom or a pan shows the old rows too. `detail`: the
    /// finer spectrum of the part on the screen, when the engine sends one;
    /// its rows go to a second history, which [`Waterfall::paint`] shows
    /// when it covers the view.
    pub fn feed(&mut self, spectrum: &[f32], seq: u64, detail: Option<DetailRow<'_>>) -> bool {
        if spectrum.is_empty() || self.last_seq == Some(seq) {
            return false;
        }
        self.last_seq = Some(seq);
        let row = reduce_max(spectrum, spectrum.len().min(RING_COLUMNS));
        if row.len() != self.ring.width() {
            self.ring = Ring::new(row.len(), self.ring.height());
            self.fine = None;
            self.full_upload = true;
            self.speed_rows = (0, None);
        }
        let detail = detail.filter(|d| !d.db.is_empty());
        match &detail {
            Some(d) if !self.fine.as_ref().is_some_and(|f| f.is_for(d)) => {
                self.fine = Some(Fine::rebuild(&self.ring, spectrum.len(), self.fine.take(), d));
                self.full_upload |= self.fine_on;
            }
            None if self.fine.is_some() => {
                self.full_upload |= self.fine_on;
                (self.fine, self.fine_on) = (None, false);
            }
            _ => {}
        }
        self.ring.push(&row);
        self.speed_rows.0 += 1;
        self.speed_rows.1 = self.speed_rows.1.map(|n| n + 1).filter(|&n| n < self.ring.height() as u64);
        if let (Some(f), Some(d)) = (self.fine.as_mut(), &detail) {
            f.push(&row, spectrum.len(), d);
        }
        if !self.full_upload
            && let (true, Some((_, levels))) = (self.texture.is_some(), self.colored)
        {
            let head = self.active().head();
            self.render_row(head, levels);
            let img = ColorImage::new([self.shown.1, 1], std::mem::take(&mut self.scratch));
            if let Some(tex) = self.texture.as_mut() {
                tex.set_partial([0, head], img, TextureOptions::LINEAR);
            }
        }
        true
    }

    fn upload(&mut self, ui: &Ui) {
        let Some((_, levels)) = self.colored else {
            return;
        };
        let (w, h) = (self.shown.1, self.active().height());
        let mut px = Vec::with_capacity(w * h);
        for r in 0..h {
            self.render_row(r, levels);
            px.extend_from_slice(&self.scratch);
        }
        let img = ColorImage::new([w, h], px);
        match &mut self.texture {
            Some(t) if t.resolution() == [w, h] => t.set(img, TextureOptions::LINEAR),
            _ => self.texture = Some(ui.ctx().load_texture("rusty-air-sdr-waterfall", img, TextureOptions::LINEAR)),
        }
        self.full_upload = false;
    }

    /// Draw into `rect` the part `view` of the band (fractions of the band,
    /// low and high edge). The history has one row per physical pixel of
    /// height, and the texture at most one column per pixel of width.
    pub fn paint(&mut self, ui: &Ui, rect: Rect, view: (f64, f64), map: ColorMap, levels: WfLevels) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::BLACK);
        if rect.width() < 1.0 || rect.height() < 1.0 {
            return;
        }
        let ppp = ui.ctx().pixels_per_point();
        let max_side = ui.ctx().input(|i| i.max_texture_side).max(64);
        let rows = ((rect.height() * ppp).round() as usize).clamp(MIN_ROWS, MAX_ROWS.min(max_side));
        if rows != self.ring.height() {
            self.ring.set_height(rows);
            if let Some(f) = self.fine.as_mut() {
                f.ring.set_height(rows);
            }
            self.full_upload = true;
        }
        // the finer history when it covers the view, else the whole band
        let local = self.fine.as_ref().and_then(|f| f.local(view));
        if local.is_some() != self.fine_on {
            self.fine_on = local.is_some();
            self.full_upload = true;
        }
        let view = local.unwrap_or(view);
        let cols = view_columns(self.active().width(), view.0, view.1);
        let px = ((rect.width() * ppp) as usize).clamp(1, MAX_COLUMNS.min(max_side));
        let shown = (cols.clone(), cols.len().min(px));
        if shown != self.shown {
            self.shown = shown;
            self.full_upload = true;
        }
        let recolor = match self.colored {
            Some((m, l)) => m != map || l.differs(&levels),
            None => true,
        };
        if recolor {
            if self.colored.map(|c| c.0) != Some(map) {
                self.lut = map.lut();
            }
            self.colored = Some((map, levels));
            self.full_upload = true;
        }
        if self.full_upload || self.texture.is_none() {
            self.upload(ui);
        }
        let Some(tex) = &self.texture else { return };
        // the texture covers whole columns: it can reach past the view edges
        let w = self.active().width() as f64;
        let span = (view.1 - view.0).max(1e-12);
        let x_of = |col: usize| rect.left() + ((col as f64 / w - view.0) / span) as f32 * rect.width();
        let (left, right) = (x_of(cols.start), x_of(cols.end));
        // storage rows head..h are the newest and go on top, then 0..head
        let h = self.active().height() as f32;
        let head = self.active().head() as f32;
        let split = rect.top() + rect.height() * (h - head) / h;
        let white = Color32::WHITE;
        painter.image(
            tex.id(),
            Rect::from_min_max(pos2(left, rect.top()), pos2(right, split)),
            Rect::from_min_max(pos2(0.0, head / h), pos2(1.0, 1.0)),
            white,
        );
        if head > 0.0 {
            painter.image(
                tex.id(),
                Rect::from_min_max(pos2(left, split), pos2(right, rect.bottom())),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, head / h)),
                white,
            );
        }
    }
}

#[cfg(test)]
mod tests;
