// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The noise floor of a spectrum without the receiver's filter edges.
//!
//! The filter of some radios takes the ends of the band 40 dB and more
//! under the noise, over 8 % of the band and more on each side. The floor
//! is a low quantile of the bins (a band mostly filled by signals still
//! has its noise there), so it would sit on such an edge or on its slope.
//! [`BandEdges`] finds the edges in the frames of the whole band, and
//! [`floor_of`] takes the quantile of the bins between them. The spectrum,
//! the waterfall and "Identify signal" all use these two.

use std::ops::Range;

/// The share of the bins under the noise floor of the spectrum's trace.
pub const TRACE_SHARE: usize = 5;
/// The same for a row of the waterfall (as OnAir's waterfall). Its columns
/// hold the most of their bins, so this is the floor of what is drawn.
pub const ROW_SHARE: usize = 10;

/// The part of the band between the edges: all of it.
pub const WHOLE: (f64, f64) = (0.0, 1.0);

/// Blocks that the band is divided into to look for the edges.
const BLOCKS: usize = 128;
/// Least bins a block: fewer are too noisy to compare.
const BLOCK_BINS: usize = 4;
/// An edge goes in from the end of the band up to where the level is this
/// near to the inner band, dB.
const NEAR_DB: f32 = 3.0;
/// Blocks inside an edge that may be higher (a spur, an alias).
const GAP: usize = 2;
/// What an edge can be: at most this share of the band, and somewhere at
/// least this deep under the inner band, dB. The quiet part beside a wide
/// signal (a DAB block in 2.048 MS/s leaves 12.5 % on each side) looks the
/// same as an edge, so a wider one must be deeper than a signal is strong.
const EDGE: [(f32, f32); 2] = [(0.105, 25.0), (0.15, 35.0)];
/// An edge that was found stays with this much more width and less depth.
const KEEP: (f32, f32) = (0.02, 6.0);
/// An edge that is not seen any more stays this many frames.
const KEEP_FRAMES: u32 = 30;
/// Weight of a new frame in the average of the blocks (about 0.3 s).
const WEIGHT: f32 = 0.1;
/// A level for a bin without power.
const NO_POWER_DB: f32 = -200.0;

/// The filter edges at the two ends of a band, followed over the frames.
#[derive(Debug, Default)]
pub struct BandEdges {
    /// Level of each block (the mean of its dB), averaged over the frames.
    avg: Vec<f32>,
    /// Bins, rate and part with signal: another band starts from nothing.
    band: (usize, u64, (u64, u64)),
    center: u64,
    /// Blocks of the low and the high edge, and frames since each was seen.
    edge: [(usize, u32); 2],
}

impl BandEdges {
    /// Forget the band (another source).
    pub fn reset(&mut self) {
        *self = BandEdges::default();
    }

    /// Take a frame `db` of the whole band. `valid`: the part of the band
    /// that holds signal (fractions). `steps`: the frames since the last
    /// one taken. Returns the part between the edges (fractions).
    pub fn update(&mut self, db: &[f32], valid: (f64, f64), rate: f64, center: f64, steps: u32) -> (f64, f64) {
        let band = (db.len(), rate.to_bits(), (valid.0.to_bits(), valid.1.to_bits()));
        if band != self.band {
            *self = BandEdges { band, ..BandEdges::default() };
        }
        let bins = part_bins(db.len(), WHOLE, valid);
        let n = BLOCKS.min(bins.len() / BLOCK_BINS);
        if n < 16 {
            return valid;
        }
        let part = &db[bins];
        let level = |i: usize| mean_db(&part[i * part.len() / n..(i + 1) * part.len() / n]);
        // after a retune the average starts again; the edges are the radio's and stay
        if self.avg.len() != n || self.center != center.to_bits() {
            self.avg = (0..n).map(level).collect();
            self.center = center.to_bits();
        } else {
            let k = 1.0 - (1.0 - WEIGHT).powi(steps.clamp(1, 1000) as i32);
            for (i, a) in self.avg.iter_mut().enumerate() {
                *a += k * (level(i) - *a);
            }
        }
        // the noise of the inner band, or the signal that fills it
        let out = (n as f32 * EDGE[1].0) as usize;
        let mut inner = self.avg[out..n - out].to_vec();
        let k = inner.len() / TRACE_SHARE;
        let inner = *inner.select_nth_unstable_by(k, f32::total_cmp).1;
        let low = edge(self.avg.iter(), n, inner, self.edge[0].0 > 0);
        let high = edge(self.avg.iter().rev(), n, inner, self.edge[1].0 > 0);
        for ((held, unseen), new) in self.edge.iter_mut().zip([low, high]) {
            if new > 0 {
                *unseen = 0;
                // a step of one block is the noise on the slope
                if *held == 0 || held.abs_diff(new) > 1 {
                    *held = new;
                }
            } else {
                *unseen = unseen.saturating_add(steps);
                if *unseen > KEEP_FRAMES {
                    *held = 0;
                }
            }
        }
        let w = (valid.1 - valid.0) / n as f64;
        (valid.0 + self.edge[0].0 as f64 * w, valid.1 - self.edge[1].0 as f64 * w)
    }
}

/// The part between the edges of one frame of a whole band (fractions).
pub fn inner_band(db: &[f32]) -> (f64, f64) {
    BandEdges::default().update(db, WHOLE, 0.0, 0.0, 1)
}

/// Blocks of the edge at the start of `levels` (`n` of them), 0: none.
fn edge<'a>(levels: impl Iterator<Item = &'a f32>, n: usize, inner: f32, held: bool) -> usize {
    let (wider, less) = if held { KEEP } else { (0.0, 0.0) };
    let most = n as f32 * (EDGE[1].0 + wider);
    let (mut end, mut deepest) = (0, 0.0f32);
    for (i, &v) in levels.enumerate() {
        if inner - v > NEAR_DB {
            end = i + 1;
            deepest = deepest.max(inner - v);
        } else if i - end >= GAP {
            break;
        }
        if end as f32 > most {
            return 0;
        }
    }
    let is = EDGE.iter().any(|&(share, depth)| end as f32 <= n as f32 * (share + wider) && deepest >= depth - less);
    if is { end } else { 0 }
}

/// The mean of the levels in dB (a carrier in one bin hardly moves it).
fn mean_db(v: &[f32]) -> f32 {
    let (sum, n) = v.iter().filter(|x| !x.is_nan()).fold((0.0f32, 0u32), |(s, n), &x| (s + x.clamp(NO_POWER_DB, 200.0), n + 1));
    if n == 0 { NO_POWER_DB } else { sum / n as f32 }
}

/// The bins of a trace of `n` bins over the part `span` of the band that
/// are in the part `inner` (fractions of the band). All of them when the
/// trace has next to nothing of `inner`: a view of an edge only.
pub fn part_bins(n: usize, span: (f64, f64), inner: (f64, f64)) -> Range<usize> {
    let w = span.1 - span.0;
    if inner == WHOLE || w.is_nan() || w <= 0.0 {
        return 0..n;
    }
    let at = |f: f64| ((f - span.0) / w * n as f64).clamp(0.0, n as f64);
    let (a, b) = ((at(inner.0) - 1e-6).ceil() as usize, (at(inner.1) + 1e-6).floor() as usize);
    if b.saturating_sub(a) * 10 < n.max(10) { 0..n } else { a..b }
}

/// The noise floor of `db`: the level that one of `share` bins is under.
/// None when there is no data.
pub fn floor_of(db: &[f32], share: usize) -> Option<f32> {
    let mut v: Vec<f32> = db.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    // for each frame: a selection, not a sort of all the bins
    let k = v.len() / share.max(1);
    Some(*v.select_nth_unstable_by(k, f32::total_cmp).1)
}

/// Noise floor and peak of a trace over the part `span` of the band: the
/// floor of the bins in `inner`, the peak of all. None for an empty or
/// all-NaN one.
pub fn floor_and_peak(db: &[f32], span: (f64, f64), inner: (f64, f64)) -> Option<(f32, f32)> {
    let peak = db.iter().copied().filter(|x| x.is_finite()).reduce(f32::max)?;
    let floor = floor_of(&db[part_bins(db.len(), span, inner)], TRACE_SHARE).or_else(|| floor_of(db, TRACE_SHARE))?;
    Some((floor, peak))
}

#[cfg(test)]
#[path = "band_edges_tests.rs"]
mod tests;
