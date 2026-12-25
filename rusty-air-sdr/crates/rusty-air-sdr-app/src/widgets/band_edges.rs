// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The noise floor of a spectrum without the receiver's filter edges.
//!
//! The filter of some radios takes the ends of the band 40 dB and more
//! under the noise, over 8 % of the band and more on each side. The floor
//! is a low quantile of the bins (a band mostly filled by signals still
//! has its noise there), so it would sit on such an edge or on its slope.
//! At other rates of the same radios the band falls slowly, 10 to 25 dB
//! over up to 18 % of it. An edge is known by its shape: it falls up to the
//! end of the band, or it has a very deep flat bottom. The quiet band
//! beside a wide signal is flat at the noise.
//! A radio that tells where its edges are (`SourceControls::usable_hz`) needs
//! none of that. For the others [`BandEdges`] finds the edges in the frames
//! of the whole band. [`floor_of`] takes the quantile of the bins between them. The spectrum,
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
const NEAR_DB: f32 = 2.0;
/// For an edge that was found, blocks further in are part of it only when
/// they are this much deeper than that: noise that climbs slowly into the
/// band crosses [`NEAR_DB`] here and there.
const FURTHER_DB: f32 = 2.0;
/// Blocks inside an edge that may be higher: a spur, an alias ...
const GAP: usize = 2;
/// ... or a station on the slope: more blocks, one of them this much over
/// the inner band, or the slope outside of it still this much under it, dB.
const STATION: (usize, f32) = (10, 4.0);
/// What an edge with a flat bottom can be: at most this share of the band,
/// and at least this deep under the inner band, dB. The quiet part beside a
/// wide signal (a DAB block in 2.048 MS/s leaves 12.5 % on each side) looks
/// the same, so a wider one must be deeper than a signal is strong.
const FLAT: [(f32, f32); 2] = [(0.11, 25.0), (0.15, 40.0)];
/// Less deep, with little noise (the attenuator on) or with signals that fill
/// the band: only with a bottom this much lower than [`BOTTOM_DBFS_HZ`], dB.
const SHALLOW: ((f32, f32), f32) = ((0.11, 15.0), 5.0);
/// The rest of what such an edge must be, for a wide signal in the middle of
/// the band leaves two flat quiet parts as well, as deep as it is strong.
/// Its bottom is only the rounding of the samples: under this level, dBFS in
/// 1 Hz. The noise of a radio is over it (an Airspy HF+ at 912 kHz: the
/// bottom -153, the noise -105).
const BOTTOM_DBFS_HZ: f32 = -145.0;
/// And it comes up slowly: over this share of the band by at most this part
/// of its depth. A digital signal comes up at once, but for its shoulders.
/// (Some receivers have less noise than [`BOTTOM_DBFS_HZ`]: so both rules.)
const STEEP: (f32, f32) = (0.0156, 0.68);
/// And its bottom is not found inside as well: bins this near to it (dB), in
/// this share of the band, are the noise beside a signal.
const SAME_BOTTOM: (f32, f32) = (6.0, 0.03);
/// What an edge that falls up to the end of the band can be.
const FALLING: (f32, f32) = (0.22, 8.5);
/// And at least this share of the band: in a few blocks the start of a signal
/// near the end of the band looks the same, and so little moves no floor.
const FALLING_LEAST: f32 = 0.04;
/// Such an edge has come up by this share of its depth at half its width.
/// The quiet part beside a signal is still at the noise there.
const RISE: f32 = 0.35;
/// The noise between two falling edges is even: its lowest blocks are at
/// most this much under the level that is taken for it, dB. A station that
/// fills the band (it falls to both sides as well) has no such level.
const EVEN_DB: f32 = 3.0;
/// An edge that was found stays with this much more width, less depth and
/// less rise.
const KEEP: (f32, f32, f32) = (0.02, 2.5, 0.15);
/// One with a flat bottom stays with this much less depth, while the bottom
/// is there: less noise, or signals that fill the band, make it less deep.
const KEEP_FLAT: f32 = 5.0;
/// The width of an edge that was found moves by more than this many blocks
/// only: less is the noise on the slope.
const SAME: usize = 3;
/// Frames of a new band that the average needs: its edges move freely.
const FIRST_FRAMES: u32 = 20;
/// An edge that is not seen any more stays this many frames.
const KEEP_FRAMES: u32 = 30;
/// An edge that comes or has another width is taken after this many frames.
const MOVE_FRAMES: u32 = 15;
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
    /// Frames of this band, up to [`FIRST_FRAMES`].
    age: u32,
    /// Blocks of the low and the high edge, and frames since each was seen so.
    edge: [(usize, u32); 2],
}

impl BandEdges {
    /// Forget the band (another source).
    pub fn reset(&mut self) {
        *self = BandEdges::default();
    }

    /// The part between the edges for a new frame: `told` by the radio (it
    /// goes with the frame, so another rate or source counts at once), else
    /// as [`BandEdges::update`] finds it.
    pub fn inner(&mut self, told: Option<(f64, f64)>, db: &[f32], valid: (f64, f64), rate: f64, center: f64, steps: u32) -> (f64, f64) {
        if let Some(part) = told {
            self.reset();
            return part;
        }
        self.update(db, valid, rate, center, steps)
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
        let share = move |s: f32| (n as f32 * s / (valid.1 - valid.0) as f32).min(n as f32 * 0.3);
        let out = share(FALLING.0) as usize;
        let mut inner = self.avg[out..n - out].to_vec();
        let k = inner.len() / TRACE_SHARE;
        let (under, &mut inner, _) = inner.select_nth_unstable_by(k, f32::total_cmp);
        let even = inner - under.iter().copied().fold(inner, f32::min) <= EVEN_DB;
        let up: Vec<f32> = self.avg.iter().map(|v| inner - v).collect();
        let down: Vec<f32> = up.iter().rev().copied().collect();
        let first = self.age < FIRST_FRAMES;
        self.age = self.age.saturating_add(steps).min(FIRST_FRAMES);
        // how far the highest level of a filter's flat bottom is under the inner band
        let bin_hz = (rate / db.len() as f64).max(1e-3) as f32;
        let bottom = inner - (BOTTOM_DBFS_HZ + 10.0 * bin_hz.log10());
        let mut found = [&up, &down].map(|u| u.as_slice()).map(|u| (u, (0, false)));
        for ((u, new), (held, _)) in found.iter_mut().zip(&self.edge) {
            *new = edge(u, share, even, bottom, *held);
        }
        let ends = found.map(|f| f.1.0);
        // (an edge that is known already is there, also while the other one is not seen)
        for (k, (u, (new, _))) in found.iter_mut().enumerate().filter(|(k, f)| f.1.1 && self.edge[*k].0 == 0) {
            let deepest = u[..*new].iter().copied().fold(0.0, f32::max);
            let inside = u[ends[k]..n - ends[1 - k]].iter().filter(|&&v| v >= deepest - SAME_BOTTOM.0).count();
            if inside as f32 >= share(SAME_BOTTOM.1) {
                *new = 0;
            }
        }
        for ((held, unseen), (under, (new, _))) in self.edge.iter_mut().zip(found) {
            // a station there, or one that fills the band, hides an edge: it is not narrower or gone
            let count = |is: fn(f32) -> bool| under[..*held].iter().filter(|&&v| is(v)).count();
            let end_up = new == 0 && under[..GAP].iter().all(|&v| v < NEAR_DB) && count(|v| v > NEAR_DB) > GAP;
            let hidden = !even || end_up || count(|v| v < -NEAR_DB) > GAP;
            let same = !first && new.abs_diff(*held) <= SAME && (new > 0) == (*held > 0);
            if same || (new < *held && hidden) {
                *unseen = 0;
                continue;
            }
            // (while the average goes from one signal to another it has odd shapes)
            *unseen = unseen.saturating_add(steps);
            if *unseen > if new == 0 { KEEP_FRAMES } else if first { 0 } else { MOVE_FRAMES } {
                (*held, *unseen) = (new, 0);
            }
        }
        let w = (valid.1 - valid.0) / n as f64;
        (valid.0 + self.edge[0].0 as f64 * w, valid.1 - self.edge[1].0 as f64 * w)
    }
}

/// The part between the edges of one frame of a whole band of `rate`, of
/// which `valid` holds signal (fractions).
pub fn inner_band(db: &[f32], valid: (f64, f64), rate: f64) -> (f64, f64) {
    BandEdges::default().update(db, valid, rate, 0.0, 1)
}

/// Blocks of the edge at the start of `under` (how far each block is under
/// the inner band, dB), 0: none, and if it is one with a flat bottom. `share`: the blocks of a share of the band.
/// `bottom`: a flat bottom is at least this far under the inner band, dB.
/// `was`: the blocks of the edge known until now.
fn edge(under: &[f32], share: impl Fn(f32) -> f32, even: bool, bottom: f32, was: usize) -> (usize, bool) {
    let held = was > 0;
    let (wider, less, flatter) = if held { KEEP } else { (0.0, 0.0, 0.0) };
    // first with room for a station on the slope
    for gap in [STATION.0, GAP] {
        let (mut end, mut least) = (0, 0.0f32);
        for (i, &v) in under.iter().enumerate() {
            if i - end > gap {
                break;
            }
            if v > if held && i >= was { NEAR_DB + FURTHER_DB } else { NEAR_DB } {
                if i - end > GAP && -least < STATION.1 && v < STATION.1 {
                    continue;
                }
                (end, least) = (i + 1, 0.0);
            } else {
                least = least.min(v);
            }
        }
        if end == 0 {
            break;
        }
        let (outer, rest) = under[..end].split_at(end.div_ceil(2));
        let deepest = outer.iter().copied().fold(0.0, f32::max);
        let is = |(most, depth): (f32, f32), less: f32| end as f32 <= share(most + wider) && deepest >= depth - less;
        // the low blocks of the inner half, not a station there
        let half = rest.iter().copied().fold(0.0, f32::max);
        let falls = deepest - half >= (RISE - flatter) * deepest;
        let over = (share(STEEP.0).round() as usize).max(1);
        let steep = (over..under.len().min(end + over)).map(|i| under[i - over] - under[i].max(0.0)).fold(0.0, f32::max);
        let filter = deepest >= bottom - less && (held || steep <= STEEP.1 * deepest);
        if even && falls && is(FALLING, less) && end as f32 >= share(FALLING_LEAST) {
            return (end, false);
        }
        let flat = |f: (f32, f32)| is(f, if held { KEEP_FLAT } else { 0.0 });
        if filter && (FLAT.into_iter().any(flat) || (deepest >= bottom + SHALLOW.1 - less && flat(SHALLOW.0))) {
            return (end, true);
        }
    }
    (0, false)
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
#[cfg(test)]
#[path = "band_edges_signals.rs"]
mod signals;
#[cfg(test)]
#[path = "band_edges_rates.rs"]
mod rates;
#[cfg(test)]
#[path = "band_edges_told.rs"]
mod told;
