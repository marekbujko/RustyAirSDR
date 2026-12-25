// SPDX-License-Identifier: GPL-3.0-or-later

//! More bins for a zoomed plot.
//!
//! [`Snapshot::spectrum`](crate::Snapshot::spectrum) has one size for the
//! whole band, so a plot that shows a small part of the band has few bins
//! to draw. The UI tells the engine which part it shows
//! ([`Command::SetSpectrumView`](crate::Command::SetSpectrumView)); the
//! engine then makes a larger FFT of the same samples and publishes its
//! bins of that part as [`Snapshot::detail`](crate::Snapshot::detail). The
//! size follows the zoom: at least [`DETAIL_VIEW_BINS`] bins across the
//! view, held to [`DETAIL_SECONDS`] of samples (a longer frame would show
//! a change of the signal too late).
//!
//! Up to [`DIRECT_MAX_SIZE`] bins the FFT is of the band's own samples.
//! Above that (a deep zoom) it is a zoom FFT: the part around the view is
//! shifted to DC and decimated, and an FFT of [`NARROW_SIZE`] bins of the
//! slower samples gives the same bins as an FFT of the whole band of
//! `fft_size` would, for a fraction of the work.

use crate::SpectrumAt;
use crate::deps::{FirDecimator, Mixer, WINDOW_ENBW_BINS, ZoomSpectrum};
use rusty_air_sdr_core::{Complex32, Hz};
use std::ops::Range;
use std::sync::Arc;

/// Least bins of the detail across the view.
pub const DETAIL_VIEW_BINS: usize = 2048;
/// Longest frame of the detail, in seconds of samples. Two seconds give
/// bins of half a hertz, for the lines of a radar's sweeps.
pub const DETAIL_SECONDS: f64 = 2.0;
/// Largest FFT of the detail (bins over the whole band; above
/// [`DIRECT_MAX_SIZE`] it is made as a zoom FFT).
pub const DETAIL_MAX_SIZE: usize = 1 << 24;
/// Largest FFT made of the band's own samples.
pub const DIRECT_MAX_SIZE: usize = 1 << 16;
/// FFT size of the decimated samples of a zoom FFT. The published window
/// (the view and half its width on each side) is at most half of it.
pub const NARROW_SIZE: usize = 1 << 14;
/// The part of the decimated band that the published bins may use (its
/// edges have the alias of the decimation filter).
const NARROW_USE: f64 = 0.8;
/// Largest factor of one decimation stage (the filter of a larger one
/// would need more taps than a FIR may have).
const STAGE_MAX: usize = 64;

/// A finer spectrum of the part of the band that the UI shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpectrumDetail {
    /// Power in dBFS, one value per bin, low frequency first. The scale is
    /// the one of `Snapshot::spectrum`; the bins are narrower, so noise
    /// reads lower (see `rbw_hz`) and a carrier reads the same.
    pub spectrum: Vec<f32>,
    /// The part of the band that `spectrum` covers: its low and high edge
    /// as fractions of the band (0 = centre - rate/2, 1 = centre + rate/2).
    /// It is wider than the view that was asked for, so a small pan stays
    /// inside it.
    pub span: (f64, f64),
    /// Size of the FFT (bins over the whole band).
    pub fft_size: usize,
    /// Resolution bandwidth of one bin, Hz.
    pub rbw_hz: f64,
    /// `Snapshot::spectrum_seq` of the frame made at the same time.
    pub seq: u64,
    /// Where the radio was. After a retune the detail of before stays until there is a new one: `span` is a part of
    /// the band around this centre.
    pub at: SpectrumAt,
}

/// The largest FFT of the detail at `rate`.
pub fn detail_max_size(rate: f64) -> usize {
    // a rate that is not a number gives the smallest size
    let seconds = if rate.is_finite() { rate * DETAIL_SECONDS } else { 0.0 };
    let most = (seconds.min(DETAIL_MAX_SIZE as f64) as usize).max(256);
    // the power of two at or below `most`
    1 << most.ilog2()
}

/// The FFT size for a plot that shows the part `view` of the band (low and
/// high edge, fractions of the band), or None when the spectrum of `base`
/// bins is as fine.
pub fn detail_size(base: usize, rate: f64, view: (f64, f64)) -> Option<usize> {
    let width = view.1 - view.0;
    if !(width > 0.0 && width < 1.0 && rate.is_finite() && rate > 0.0) {
        return None;
    }
    let want = (DETAIL_VIEW_BINS as f64 / width).min(DETAIL_MAX_SIZE as f64).ceil() as usize;
    let n = want.next_power_of_two().min(detail_max_size(rate));
    (n > base).then_some(n)
}

/// The bins of an FFT of `n` bins to publish for `view`: the view and half
/// its width on each side. The window `old` stays while the view (and a
/// little room) is inside it and it is not much too wide, so that a pan
/// does not move the window with each frame.
fn window(n: usize, view: (f64, f64), old: Option<Range<usize>>) -> Range<usize> {
    let a = ((view.0 * n as f64).floor().max(0.0) as usize).min(n.saturating_sub(1));
    let b = ((view.1 * n as f64).ceil().max(0.0) as usize).clamp(a + 1, n.max(a + 1));
    let len = b - a;
    if let Some(o) = old
        && o.start <= a.saturating_sub(len / 8)
        && o.end >= (b + len / 8).min(n)
        && o.len() <= 3 * len
    {
        return o;
    }
    a.saturating_sub(len / 2)..(b + len / 2).min(n)
}

/// The front of a zoom FFT: the samples around one frequency, shifted to
/// DC and decimated by `factor`.
#[derive(Debug)]
struct Narrow {
    mixer: Mixer,
    stages: Vec<FirDecimator>,
    a: Vec<Complex32>,
    b: Vec<Complex32>,
}

impl Narrow {
    /// `shift`: Hz to move the band by (minus the frequency that goes to DC).
    fn new(rate: f64, shift: f64, factor: usize) -> Self {
        // the last stage halves the rate with a sharp filter (flat over the
        // part that is used); the stages before it only have to keep that
        // part, so their filters are short for their factor
        let mut stages = Vec::new();
        let mut left = factor.max(1);
        while left > 2 {
            let f = (left / 2).min(STAGE_MAX);
            left /= f;
            stages.push(FirDecimator::new(f, (NARROW_USE as f32 / left as f32).max(0.05)));
        }
        if left == 2 {
            stages.push(FirDecimator::new(2, NARROW_USE as f32));
        }
        Narrow { mixer: Mixer::new(rate, shift), stages, a: Vec::new(), b: Vec::new() }
    }

    fn push(&mut self, block: &[Complex32], z: &mut ZoomSpectrum) {
        self.a.clear();
        self.a.extend_from_slice(block);
        self.mixer.process_in_place(&mut self.a);
        for st in &mut self.stages {
            st.process(&self.a, &mut self.b);
            std::mem::swap(&mut self.a, &mut self.b);
        }
        z.push(&self.a);
    }
}

/// How the samples of the detail are kept: the FFT size over the band,
/// the decimation (1 = none) and the bin of the band that is at DC after
/// the shift (0 without decimation).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Plan {
    fft: usize,
    factor: usize,
    centre: usize,
}

/// The detail of the worker: the view asked for and the frames made.
#[derive(Debug, Default)]
pub(crate) struct Detail {
    view: Option<(f64, f64)>,
    zoom: Option<ZoomSpectrum>,
    narrow: Option<Narrow>,
    plan: Option<Plan>,
    /// The bins published last, and the FFT size they are of.
    window: Option<(usize, Range<usize>)>,
    out: Option<Arc<SpectrumDetail>>,
    /// Where the radio is: for the next detail.
    pub at: SpectrumAt,
}

/// True when the bins `w` of an FFT of `fft` bins are inside the part of
/// a zoom FFT around bin `centre` that may be used.
fn narrow_holds(fft: usize, centre: usize, w: &Range<usize>) -> bool {
    let n = (fft / NARROW_SIZE).max(1);
    let half = NARROW_USE * (fft / n) as f64 / 2.0;
    let c = centre as f64;
    w.start as f64 >= c - half && w.end as f64 <= c + half
}

impl Detail {
    /// `Command::SetSpectrumView`.
    pub fn set_view(&mut self, view: Option<(f64, f64)>) {
        self.view = view
            .map(|(lo, hi)| (lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0)))
            .filter(|(lo, hi)| hi > lo && hi - lo < 1.0);
        if self.view.is_none() {
            // the whole band: no samples are kept
            *self = Detail::default();
        }
    }

    pub fn push(&mut self, block: &[Complex32]) {
        if let Some(z) = self.zoom.as_mut() {
            match self.narrow.as_mut() {
                Some(n) => n.push(block, z),
                None => z.push(block),
            }
        }
    }

    /// The samples changed their frequency (a retune): start again.
    pub fn reset(&mut self) {
        self.retuned();
        self.out = None;
    }

    /// As [`Self::reset`] for a retune by hand: the detail of before stays until there is a new one.
    pub fn retuned(&mut self) {
        if let Some(z) = self.zoom.as_mut() {
            z.reset();
        }
        // the filters of a zoom FFT hold samples of the old frequency
        self.narrow = None;
        self.plan = None;
        self.zoom = None;
    }

    /// Make the detail that goes with the spectrum frame `seq` of `base`
    /// bins. `shift`: the DC shift (its wrapped edge is made flat, as in
    /// the spectrum). True when there is a new detail (or it went away).
    pub fn frame(&mut self, base: usize, rate: f64, shift: Hz, seq: u64, averaging: f32) -> bool {
        let Some(view) = self.view else {
            return false;
        };
        let Some(n) = detail_size(base, rate, view) else {
            self.zoom = None;
            self.narrow = None;
            self.plan = None;
            return self.out.take().is_some();
        };
        let old = self.window.take().filter(|w| w.0 == n).map(|w| w.1);
        let mut bins = window(n, view, old);
        let plan = if n <= DIRECT_MAX_SIZE {
            Plan { fft: n, factor: 1, centre: 0 }
        } else {
            // keep the shift while the view is inside its band, so a pan
            // does not start the samples again
            let fresh = window(n, view, None);
            let centre = match self.plan {
                Some(p) if p.fft == n && narrow_holds(n, p.centre, &fresh) => p.centre,
                _ => ((view.0 + view.1) / 2.0 * n as f64).round() as usize,
            };
            if !narrow_holds(n, centre, &bins) {
                bins = fresh;
            }
            Plan { fft: n, factor: n / NARROW_SIZE, centre }
        };
        if self.plan != Some(plan) || self.zoom.is_none() {
            // a direct FFT keeps samples for every size up to its largest
            let direct = (n <= DIRECT_MAX_SIZE).then(|| detail_max_size(rate).min(DIRECT_MAX_SIZE));
            let same_direct = direct.is_some()
                && self.narrow.is_none()
                && self.zoom.as_ref().is_some_and(|z| Some(z.capacity()) == direct);
            if !same_direct {
                let mut z = ZoomSpectrum::new(direct.unwrap_or(NARROW_SIZE));
                z.set_averaging(averaging);
                self.zoom = Some(z);
                self.narrow = (plan.factor > 1).then(|| {
                    // the bin `centre` of the band goes to DC
                    let f = (plan.centre as f64 - (n / 2) as f64) * rate / n as f64;
                    Narrow::new(rate, -f, plan.factor)
                });
                // the detail published last stays while the new samples come
                // (the plot uses it only while it covers the view)
            }
            self.plan = Some(plan);
        }
        let Some(z) = self.zoom.as_mut() else {
            return false;
        };
        z.set_size(n / plan.factor);
        if !z.frame() {
            // not enough samples yet: the last detail stays
            return false;
        }
        let mut spectrum = if plan.factor > 1 {
            // bin k of the decimated FFT is bin centre + k - size / 2 of the band
            let off = (NARROW_SIZE / 2) as isize - plan.centre as isize;
            let k = |j: usize| (j as isize + off).clamp(0, NARROW_SIZE as isize) as usize;
            z.db(k(bins.start)..k(bins.end))
        } else {
            z.db(bins.clone())
        };
        spectrum.resize(bins.len(), -200.0);
        blank_wrapped(&mut spectrum, bins.start, n, rate, shift);
        self.out = Some(Arc::new(SpectrumDetail {
            spectrum,
            span: (bins.start as f64 / n as f64, bins.end as f64 / n as f64),
            fft_size: n,
            rbw_hz: rate / n as f64 * WINDOW_ENBW_BINS,
            seq,
            at: self.at,
        }));
        self.window = Some((n, bins));
        true
    }

    pub fn out(&self) -> Option<Arc<SpectrumDetail>> {
        self.out.clone()
    }
}

/// As the worker's `dc::blank_wrapped`, for the bins `first..` of `n`.
fn blank_wrapped(db: &mut [f32], first: usize, n: usize, rate: f64, shift: Hz) {
    if shift == 0.0 || n == 0 || rate <= 0.0 {
        return;
    }
    let (lo, hi) = crate::valid_span(rate, shift);
    let bin = rate / n as f64;
    let valid = |i: usize| {
        let f = ((first + i) as f64 - (n / 2) as f64) * bin;
        f >= lo && f <= hi
    };
    let floor = (0..db.len()).filter(|&i| valid(i) && db[i].is_finite()).map(|i| db[i]).fold(f32::INFINITY, f32::min);
    let floor = if floor.is_finite() { floor } else { -200.0 };
    for (i, v) in db.iter_mut().enumerate() {
        if !valid(i) {
            *v = floor;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_follows_the_zoom_and_the_rate() {
        // 2.4 Msps, 8192 bins: zoom 2 and 4 need no more, zoom 8 does
        let v = |zoom: f64| (0.5 - 0.5 / zoom, 0.5 + 0.5 / zoom);
        assert_eq!(detail_size(8192, 2.4e6, v(1.0)), None);
        assert_eq!(detail_size(8192, 2.4e6, v(4.0)), None);
        assert_eq!(detail_size(8192, 2.4e6, v(8.0)), Some(16384));
        assert_eq!(detail_size(8192, 2.4e6, v(64.0)), Some(131_072));
        assert_eq!(detail_size(2048, 2.4e6, v(2.0)), Some(4096));
        // every size shows 2048 bins or more
        for zoom in [3.0, 9.5, 33.0, 64.0] {
            let n = detail_size(256, 2.4e6, v(zoom)).unwrap();
            assert!(n as f64 / zoom >= 2048.0, "{zoom}: {n}");
        }
        // a slow source: at most two seconds of samples
        assert_eq!(detail_max_size(48_000.0), 65536);
        assert_eq!(detail_size(8192, 48_000.0, v(64.0)), Some(65536));
        assert_eq!(detail_size(65536, 48_000.0, v(64.0)), None);
        // a deep zoom: bins of about half a hertz at 2.4 MS/s
        assert_eq!(detail_max_size(2.4e6), 1 << 22);
        assert_eq!(detail_size(8192, 2.4e6, v(16384.0)), Some(1 << 22));
        assert_eq!(detail_max_size(20e6), DETAIL_MAX_SIZE);
        assert_eq!(detail_max_size(f64::NAN), 256);
        assert_eq!(detail_size(8192, 0.0, v(8.0)), None);
        assert_eq!(detail_size(8192, 2.4e6, (0.6, 0.4)), None);
        assert_eq!(detail_size(8192, 2.4e6, (0.5, 0.5 + 1e-12)), Some(1 << 22));
    }

    #[test]
    fn the_window_has_room_and_stays_for_a_small_pan() {
        let n = 16384;
        let w = window(n, (0.5, 0.625), None);
        assert_eq!(w, 7168..11264);
        // a pan by a quarter of the view: the same window
        assert_eq!(window(n, (0.53, 0.655), Some(w.clone())), w);
        // a pan by the whole view: a new one around the view
        let far = window(n, (0.625, 0.75), Some(w.clone()));
        assert_eq!(far, 9216..13312);
        // a much smaller view: the window gets smaller too
        assert_eq!(window(n, (0.55, 0.56), Some(w.clone())).len(), 329);
        // the edges of the band
        assert_eq!(window(n, (0.0, 0.125), None), 0..3072);
        assert_eq!(window(n, (0.0, 0.125), Some(0..3072)), 0..3072);
        assert_eq!(window(n, (0.9, 1.0), None).end, n);
        assert_eq!(window(0, (0.0, 1.0), None), 0..0);
    }

    #[test]
    fn frames_follow_the_view() {
        let rate = 2.4e6;
        let x: Vec<Complex32> = (0..24_000)
            .map(|i| {
                let ph = std::f64::consts::TAU * 150_000.0 * i as f64 / rate;
                Complex32::new(ph.cos() as f32, ph.sin() as f32)
            })
            .collect();
        let mut d = Detail::default();
        // no view: nothing is kept and nothing is made
        d.push(&x);
        assert!(!d.frame(8192, rate, 0.0, 1, 0.5));
        assert!(d.out().is_none() && d.zoom.is_none());

        d.set_view(Some((0.55, 0.575))); // zoom 40 around +150 kHz
        assert!(!d.frame(8192, rate, 0.0, 2, 0.5), "no samples yet");
        for _ in 0..6 {
            d.push(&x);
        }
        assert!(d.frame(8192, rate, 0.0, 3, 0.5));
        let o = d.out().unwrap();
        assert_eq!((o.fft_size, o.seq), (131_072, 3));
        assert!(o.span.0 <= 0.55 && o.span.1 >= 0.575);
        assert!((o.rbw_hz - rate / 131_072.0 * WINDOW_ENBW_BINS).abs() < 1e-9);
        // the tone is where the span says, at 0 dBFS (12 phase steps of the block do not line up: about)
        let (imax, top) = o.spectrum.iter().enumerate().fold((0, f32::MIN), |m, (i, &v)| if v > m.1 { (i, v) } else { m });
        let frac = o.span.0 + (imax as f64 + 0.5) / o.spectrum.len() as f64 * (o.span.1 - o.span.0);
        assert!(((frac - 0.5) * rate - 150_000.0).abs() < 2.0 * rate / 131_072.0, "{frac}");
        assert!(top > -3.0 && top < 0.5, "{top}");

        // a wider view: a direct FFT again, once its samples are there; then the whole band
        d.set_view(Some((0.4, 0.6)));
        assert!(!d.frame(8192, rate, 0.0, 4, 0.5));
        d.push(&x);
        assert!(d.frame(8192, rate, 0.0, 4, 0.5));
        assert_eq!(d.out().unwrap().fft_size, 16384);
        d.set_view(Some((0.3, 0.7)));
        assert!(d.frame(8192, rate, 0.0, 5, 0.5), "the detail goes away");
        assert!(d.out().is_none());
        d.set_view(Some((0.4, 0.6)));
        d.at.center = 100e6;
        assert!(!d.frame(8192, rate, 0.0, 5, 0.5));
        d.push(&x);
        assert!(d.frame(8192, rate, 0.0, 5, 0.5));
        // a retune by hand: the detail stays, with its own centre, until the next one
        d.retuned();
        d.at.center = 101e6;
        assert!(!d.frame(8192, rate, 0.0, 6, 0.5));
        assert_eq!(d.out().map(|o| (o.at.center, o.seq)), Some((100e6, 5)));
        d.push(&x);
        assert!(d.frame(8192, rate, 0.0, 7, 0.5));
        assert_eq!(d.out().map(|o| (o.at.center, o.seq)), Some((101e6, 7)));
        d.reset();
        assert!(d.out().is_none());
        assert!(!d.frame(8192, rate, 0.0, 6, 0.5));
        d.set_view(Some((f64::NAN, 0.5)));
        assert!(d.view.is_none() && d.zoom.is_none());
        d.set_view(Some((-1.0, 2.0)));
        assert!(d.view.is_none());
    }

    /// A deep zoom is a zoom FFT: two carriers 8 Hz apart are two peaks at
    /// their level, and a strong carrier outside the decimated band does
    /// not alias into it.
    #[test]
    fn a_deep_zoom_separates_carriers_hertz_apart() {
        let rate = 250e3;
        let tone = |f: f64, a: f64, i: usize| {
            let ph = std::f64::consts::TAU * f * i as f64 / rate;
            Complex32::new((a * ph.cos()) as f32, (a * ph.sin()) as f32)
        };
        let x: Vec<Complex32> = (0..300_000)
            .map(|i| tone(50_000.0, 0.25, i) + tone(50_008.0, 0.25, i) + tone(58_000.0, 0.5, i))
            .collect();
        let mut d = Detail::default();
        // 1 kHz around 50 kHz
        let c = 0.5 + 50_004.0 / rate;
        d.set_view(Some((c - 500.0 / rate, c + 500.0 / rate)));
        assert!(!d.frame(8192, rate, 0.0, 1, 1.0));
        for b in x.chunks(5000) {
            d.push(b);
        }
        assert!(d.frame(8192, rate, 0.0, 2, 1.0));
        let o = d.out().unwrap();
        assert_eq!(o.fft_size, 1 << 18);
        assert!(d.narrow.is_some());
        let f = |i: usize| (o.span.0 + (i as f64 + 0.5) / o.spectrum.len() as f64 * (o.span.1 - o.span.0) - 0.5) * rate;
        let db = &o.spectrum;
        let peaks: Vec<usize> = (1..db.len() - 1).filter(|&i| db[i] > -30.0 && db[i] >= db[i - 1] && db[i] > db[i + 1]).collect();
        assert_eq!(peaks.len(), 2, "{:?}", peaks.iter().map(|&i| (f(i), db[i])).collect::<Vec<_>>());
        assert!((f(peaks[0]) - 50_000.0).abs() < 2.0 && (f(peaks[1]) - 50_008.0).abs() < 2.0);
        for &p in &peaks {
            assert!((db[p] + 12.04).abs() < 1.5, "{}", db[p]);
        }
        // between and around them: noise of the window only, no alias of the 58 kHz carrier
        let far = (0..db.len()).filter(|&i| (f(i) - 50_004.0).abs() > 100.0).map(|i| db[i]).fold(f32::MIN, f32::max);
        assert!(far < -70.0, "{far}");
    }

    #[test]
    fn the_wrapped_edge_is_flat() {
        // 1 Msps, shift +100 kHz: the top 100 kHz are not valid
        let n = 1000;
        let mut db: Vec<f32> = (0..200).map(|i| -(i as f32)).collect();
        blank_wrapped(&mut db, 800, n, 1e6, 100e3);
        assert_eq!(db[100], -100.0);
        assert!(db[101..].iter().all(|&v| v == -100.0));
        let mut all = vec![-5.0f32; 50];
        blank_wrapped(&mut all, 950, n, 1e6, 100e3);
        assert!(all.iter().all(|&v| v == -200.0));
        let mut same = vec![-5.0f32; 50];
        blank_wrapped(&mut same, 950, n, 1e6, 0.0);
        assert_eq!(same, vec![-5.0f32; 50]);
    }
}
