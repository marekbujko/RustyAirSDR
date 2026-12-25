// SPDX-License-Identifier: GPL-3.0-or-later

//! The finer history of the waterfall for a zoomed view.
//!
//! The engine publishes a finer spectrum of the part of the band on the
//! screen (`Snapshot::detail`). The waterfall keeps a second ring for that
//! part: [`Fine`]. It has a row for each row of the ring of the whole band
//! (the same height and the same newest row). When the part changes (a pan, a
//! retune) the columns that the old part has too are copied, and only the
//! others are made from the rows of the whole band. Old rows are then as sharp
//! as they were recorded; new rows are sharp.

use super::waterfall::{RING_COLUMNS, Ring};
use std::ops::Range;

/// What a level of noise changes by when the FFT grows from `from` to `to`
/// bins (dB): the bins get narrower, so each holds less noise.
pub fn noise_gain_db(from: usize, to: usize) -> f32 {
    if from == 0 || to == 0 { 0.0 } else { -10.0 * (to as f32 / from as f32).log10() }
}

/// True when the part `span` of the band holds the part `view` (fractions).
pub fn covers(span: (f64, f64), view: (f64, f64)) -> bool {
    span.1 > span.0 && span.0 <= view.0 + 1e-9 && span.1 >= view.1 - 1e-9
}

/// Which columns of a row (`src` columns of the part `src_span`) go into each column of another one (`dst` columns of
/// the part `dst_span`): the ones that it covers, or the nearest one when the row is coarser. None outside `src_span`.
struct Columns {
    first: usize,
    from: Vec<(u32, u32)>,
}

impl Columns {
    fn new(src: usize, src_span: (f64, f64), dst: usize, dst_span: (f64, f64), part: Range<usize>) -> Columns {
        let (sw, dw) = (src_span.1 - src_span.0, dst_span.1 - dst_span.0);
        let mut c = Columns { first: part.start, from: Vec::new() };
        if src == 0 || dst == 0 || !(sw > 0.0 && dw > 0.0) {
            return c;
        }
        let col = dw / dst as f64;
        let k = src as f64 / sw;
        for i in part {
            let lo = dst_span.0 + i as f64 * col;
            let mid = lo + col / 2.0;
            if mid < src_span.0 || mid >= src_span.1 {
                // before the source: not yet; after it: no more
                if c.from.is_empty() {
                    c.first = i + 1;
                    continue;
                }
                break;
            }
            let a = (((lo - src_span.0) * k + 1e-6).floor().max(0.0) as usize).min(src - 1);
            let b = (((lo + col - src_span.0) * k - 1e-6).ceil().max(0.0) as usize).clamp(a + 1, src);
            c.from.push((a as u32, b as u32));
        }
        c
    }

    /// The maximum of the columns (a narrow carrier must not vanish), plus `add_db`.
    fn draw(&self, src: &[f32], add_db: f32, dst: &mut [f32]) {
        for (d, &(a, b)) in dst.iter_mut().skip(self.first).zip(&self.from) {
            *d = src[a as usize..b as usize].iter().fold(f32::NEG_INFINITY, |m, v| m.max(*v)) + add_db;
        }
    }
}

/// Draw the row `src` (it covers the part `src_span` of the band) into
/// `dst` (the part `dst_span`), plus `add_db`. A column of `dst` gets the
/// maximum of the columns of `src` that it covers (the nearest one when
/// `src` is coarser). Columns of `dst` outside `src_span` keep their value.
pub fn remap(src: &[f32], src_span: (f64, f64), dst_span: (f64, f64), add_db: f32, dst: &mut [f32]) {
    Columns::new(src.len(), src_span, dst.len(), dst_span, 0..dst.len()).draw(src, add_db, dst);
}

/// The finer spectrum of one frame (`Snapshot::detail`).
#[derive(Debug, Clone, Copy)]
pub struct DetailRow<'a> {
    pub db: &'a [f32],
    /// The part of the band it covers (fractions), where the radio was then.
    pub span: (f64, f64),
    /// Size of its FFT (bins over the whole band).
    pub fft: usize,
    /// It was made with the spectrum frame that is fed now.
    pub fresh: bool,
    /// How far above the centre of now the radio was, in widths of the band (0: no retune since).
    pub moved: f64,
}

impl DetailRow<'_> {
    /// Its bins, for a centre that went up by `pos` widths of the band since the start.
    pub fn window(&self, pos: f64) -> Window {
        let n = self.fft as f64;
        let first = ((pos + self.moved) * n).round() as i64 + (self.span.0 * n).round() as i64;
        Window { fft: self.fft, first, bins: self.db.len() }
    }
}

/// Bins of an FFT over the whole band. They are counted from the low edge of the band at the start of the history, so
/// a bin keeps its number when the radio moves, and the rows do not drift however often it does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub fft: usize,
    pub first: i64,
    pub bins: usize,
}

impl Window {
    /// Bins of one column: the columns of two parts of the same FFT lie on each other.
    fn step(&self) -> i64 {
        self.bins.div_ceil(RING_COLUMNS).next_power_of_two() as i64
    }

    /// The columns.
    fn columns(&self) -> Range<i64> {
        let k = self.step();
        self.first.div_euclid(k)..(self.first + self.bins.max(1) as i64 - 1).div_euclid(k) + 1
    }

    /// Count of the columns.
    pub fn width(&self) -> usize {
        let c = self.columns();
        (c.end - c.start) as usize
    }

    pub fn moved(self, bins: i64) -> Window {
        Window { first: self.first + bins, ..self }
    }

    /// How far to the right a column of this part is in the part `to`. None when their columns are not the same.
    pub fn columns_right(&self, to: &Window) -> Option<i64> {
        (self.fft == to.fft && self.step() == to.step()).then(|| self.columns().start - to.columns().start)
    }

    /// The part of the band that the columns cover (fractions).
    fn span(&self, pos: f64) -> (f64, f64) {
        let (c, w) = (self.columns(), self.step() as f64 / self.fft.max(1) as f64);
        (c.start as f64 * w - pos, c.end as f64 * w - pos)
    }
}

/// The history of a part of the band, finer than the ring of the band.
#[derive(Debug, Clone)]
pub struct Fine {
    pub ring: Ring,
    pub win: Window,
}

impl Fine {
    /// The history for the bins `win` from `coarse` (the ring of the whole band, made with an FFT of `coarse_fft`
    /// bins) and from the fine history before.
    pub fn rebuild(coarse: &Ring, coarse_fft: usize, pos: f64, old: Option<Fine>, win: Window) -> Fine {
        let cols = win.columns();
        let w = win.width();
        let mut ring = coarse.like(w);
        let old = old.filter(|o| o.ring.height() == ring.height() && o.ring.head() == ring.head());
        let span = win.span(pos);
        // the columns that are only copied: `from` in the old row, `to` in the new one
        let (mut to, mut from) = (0..0, 0);
        let mut drawn = None;
        if let Some(o) = &old {
            if o.win.fft == win.fft && o.win.step() == win.step() {
                // a column at the end can have a part of its bins only
                let edge = i64::from(win.step() > 1);
                let have = o.win.columns();
                let (a, b) = ((have.start + edge).max(cols.start), (have.end - edge).min(cols.end));
                if b > a {
                    to = (a - cols.start) as usize..(b - cols.start) as usize;
                    from = (a - have.start) as usize;
                }
            } else {
                drawn = Some((Columns::new(o.ring.width(), o.win.span(pos), w, span, 0..w), noise_gain_db(o.win.fft, win.fft)));
            }
        }
        let gain = noise_gain_db(coarse_fft, win.fft);
        let rest = [0..to.start, to.end..w].map(|r| Columns::new(coarse.width(), (0.0, 1.0), w, span, r));
        for r in 0..ring.height() {
            let (src, dst) = (coarse.stored_row(r), ring.stored_row_mut(r));
            for c in &rest {
                c.draw(src, gain, dst);
            }
            if let Some(o) = &old {
                let row = o.ring.stored_row(r);
                dst[to.clone()].copy_from_slice(&row[from..from + to.len()]);
                if let Some((c, gain)) = &drawn {
                    c.draw(row, *gain, dst);
                }
            }
        }
        Fine { ring, win }
    }

    /// Add the row of a frame: the detail when it is of this frame, else
    /// the row of the whole band (`coarse`, from an FFT of `coarse_fft` bins).
    pub fn push(&mut self, coarse: &[f32], coarse_fft: usize, pos: f64, d: &DetailRow<'_>) {
        let mut row = vec![f32::NEG_INFINITY; self.ring.width()];
        if d.fresh && d.window(pos) == self.win {
            let (k, first) = (self.win.step(), self.win.columns().start);
            for (i, v) in d.db.iter().enumerate() {
                let c = &mut row[((self.win.first + i as i64).div_euclid(k) - first) as usize];
                *c = c.max(*v);
            }
        } else {
            remap(coarse, (0.0, 1.0), self.win.span(pos), noise_gain_db(coarse_fft, self.win.fft), &mut row);
        }
        self.ring.push(&row);
    }

    /// The part `part` of this history as a part of the band.
    pub fn in_band(&self, part: (f64, f64), pos: f64) -> (f64, f64) {
        let (lo, hi) = self.win.span(pos);
        (lo + part.0 * (hi - lo), lo + part.1 * (hi - lo))
    }

    /// The part `view` of the band as a part of this history, when the history covers it. A view over the edge of the
    /// band has nothing there.
    pub fn local(&self, view: (f64, f64), pos: f64) -> Option<(f64, f64)> {
        let span = self.win.span(pos);
        let w = span.1 - span.0;
        covers(span, in_band(view)).then(|| ((view.0 - span.0) / w, (view.1 - span.0) / w))
    }
}

/// The part of `view` that is in the band (fractions). A view beside the band: as it is.
pub fn in_band(view: (f64, f64)) -> (f64, f64) {
    let v = (view.0.max(0.0), view.1.min(1.0));
    if v.1 > v.0 { v } else { view }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remap_rows() {
        // coarser to finer: each source column fills the columns under it
        let src = [1.0, 2.0, 3.0, 4.0];
        let mut dst = [0.0f32; 4];
        remap(&src, (0.0, 1.0), (0.25, 0.75), 0.0, &mut dst);
        assert_eq!(dst, [2.0, 2.0, 3.0, 3.0]);
        // finer to coarser: the maximum, plus the gain
        let mut dst = [0.0f32; 2];
        remap(&[1.0, 5.0, 2.0, f32::NAN], (0.0, 1.0), (0.0, 1.0), -3.0, &mut dst);
        assert_eq!(dst, [2.0, -1.0]);
        // only the part that the source covers is written
        let mut dst = [9.0f32; 4];
        remap(&[1.0, 2.0], (0.5, 1.0), (0.0, 1.0), 0.0, &mut dst);
        assert_eq!(dst, [9.0, 9.0, 1.0, 2.0]);
        // the same grid: a copy
        let mut dst = [0.0f32; 3];
        remap(&[7.0, 8.0, 9.0], (0.2, 0.5), (0.2, 0.5), 0.0, &mut dst);
        assert_eq!(dst, [7.0, 8.0, 9.0]);
        // nothing to do
        remap(&[], (0.0, 1.0), (0.0, 1.0), 0.0, &mut dst);
        remap(&[1.0], (0.5, 0.5), (0.0, 1.0), 0.0, &mut dst);
        remap(&[1.0], (0.0, 1.0), (0.0, 1.0), 0.0, &mut []);
        assert_eq!(dst, [7.0, 8.0, 9.0]);
    }

    #[test]
    fn gains_and_covers() {
        assert!((noise_gain_db(8192, 131_072) + 12.04).abs() < 0.01);
        assert_eq!(noise_gain_db(4096, 4096), 0.0);
        assert_eq!(noise_gain_db(0, 4096), 0.0);
        assert!(covers((0.25, 0.75), (0.25, 0.5)));
        assert!(covers((0.0, 1.0), (0.0, 1.0)));
        assert!(!covers((0.25, 0.75), (0.2, 0.5)));
        assert!(!covers((0.5, 0.5), (0.5, 0.5)));
    }

    #[test]
    fn the_fine_history_is_made_from_what_there_is() {
        // the band: 8 columns, 2 rows; a carrier in column 5 of the older row
        let mut coarse = Ring::new(8, 2);
        let mut old_row = [-90.0f32; 8];
        old_row[5] = -20.0;
        coarse.push(&old_row);
        coarse.push(&[-90.0; 8]);
        // the detail: the upper half of the band, 8 bins of an FFT of 16
        let db = [-93.0f32, -93.0, -93.0, -30.0, -93.0, -93.0, -93.0, -93.0];
        let d = DetailRow { db: &db, span: (0.5, 1.0), fft: 16, fresh: true, moved: 0.0 };
        let mut f = Fine::rebuild(&coarse, 8, 0.0, None, d.window(0.0));
        assert_eq!((f.ring.width(), f.ring.height(), f.ring.head()), (8, 2, coarse.head()));
        // the old row is the coarse one, twice as wide and 3 dB down
        let want: Vec<f32> = [-90.0, -90.0, -20.0, -20.0, -90.0, -90.0, -90.0, -90.0].iter().map(|v| v - 3.0103).collect();
        assert!(f.ring.row_by_age(1).iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-3));
        // a fresh frame is sharp; one that is not of this frame is the coarse row
        coarse.push(&[-90.0; 8]);
        f.push(&[-90.0; 8], 8, 0.0, &d);
        assert_eq!(f.ring.row_by_age(0), &db);
        coarse.push(&old_row);
        f.push(&old_row, 8, 0.0, &DetailRow { fresh: false, ..d });
        assert!((f.ring.row_by_age(0)[2] + 23.0103).abs() < 1e-3);
        assert_eq!(f.ring.head(), coarse.head());

        // the view moves: the rows that the old history has stay sharp
        coarse.push(&[-90.0; 8]);
        f.push(&[-90.0; 8], 8, 0.0, &d);
        let d2 = DetailRow { db: &db, span: (0.25, 0.75), fft: 16, fresh: true, moved: 0.0 };
        let g = Fine::rebuild(&coarse, 8, 0.0, Some(f), d2.window(0.0));
        let newest = g.ring.row_by_age(0);
        // columns 0..4 are from the band (0.25..0.5), columns 4..8 are the old detail (0.5..0.75)
        assert!(newest[..4].iter().all(|v| (v + 93.0103).abs() < 1e-3));
        assert_eq!(&newest[4..], &db[..4]);
        assert_eq!(g.local((0.25, 0.5), 0.0), Some((0.0, 0.5)));
        assert_eq!(g.local((0.2, 0.5), 0.0), None);
    }
}
