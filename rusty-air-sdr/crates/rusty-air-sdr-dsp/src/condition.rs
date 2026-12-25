// SPDX-License-Identifier: GPL-3.0-or-later
//! The first pass over a source block: one loop that makes the samples
//! finite, measures the peak and removes the DC spike.
//!
//! After [`condition`] a block holds only finite values. The blocks that
//! follow at the full rate ([`crate::Channelizer`], the spectrum) rely on
//! this and do not test each sample again.

use rusty_air_sdr_core::Complex32;

/// Samples for each update of the DC mean. The loop over one group has no
/// dependency between samples, so the compiler can use vector instructions.
const GROUP: usize = 8;
/// Weight of one sample in the DC mean: the time constant is 2^15 samples
/// (about 14 ms at 2.4 MS/s), so only a few hertz around 0 Hz are removed.
const K: f32 = 1.0 / WHOLE as f32;
/// Samples until the mean has its weight [`K`].
const WHOLE: u32 = 32768;

/// The DC of the radio: a running mean.
///
/// The mean starts with that of the first block, and each sample then has
/// the same weight as those before it, until the time constant is reached.
/// A mean that starts from zero, or from the DC of another frequency, needs
/// some time constants to get there: meanwhile the spike shows.
#[derive(Debug, Clone, Copy, Default)]
pub struct DcMean {
    mean: Complex32,
    /// Samples in the mean, up to [`WHOLE`] (0: the next block starts it).
    n: u32,
}

impl DcMean {
    /// The radio is on another frequency: its DC can be another one.
    pub fn restart(&mut self) {
        self.n = 0;
    }

    /// The mean of now.
    pub fn mean(&self) -> Complex32 {
        self.mean
    }

    fn start(&mut self, block: &[Complex32]) {
        let (mut sum, mut n) = (Complex32::default(), 0u32);
        for s in block.iter().take(WHOLE as usize).filter(|s| s.re.is_finite() && s.im.is_finite()) {
            sum += *s;
            n += 1;
        }
        let mean = sum / n.max(1) as f32;
        if n > 0 && mean.re.is_finite() && mean.im.is_finite() {
            (self.mean, self.n) = (mean, n);
        }
    }

    /// `n` more samples come: the weight of each.
    fn weight(&mut self, n: usize) -> f32 {
        self.n = (self.n + n as u32).min(WHOLE);
        if self.n == WHOLE { K } else { 1.0 / self.n as f32 }
    }
}

/// One sample: `(clean - dc, clean, peak)`. A bad sample becomes `dc`, thus
/// zero after the subtraction, and has no effect on the mean or the peak.
#[inline(always)]
fn one(s: Complex32, dc: Complex32) -> (Complex32, Complex32, f32) {
    let (ar, ai) = (s.re.abs(), s.im.abs());
    let ok = (ar < f32::INFINITY) & (ai < f32::INFINITY);
    let v = if ok { s } else { dc };
    let a = if ar > ai { ar } else { ai };
    (v - dc, v, if ok { a } else { 0.0 })
}

/// Make a source block clean, in one pass:
///
/// * a sample that is not finite becomes zero,
/// * the result is the highest |I| or |Q| of the finite input samples
///   (before the DC removal),
/// * with `dc`, the running mean in `dc` is updated and removed (a
///   one-pole filter; the mean moves one time for each group of 8 samples).
///   See [`DcMean`] for its start.
///
/// The output is always finite when `dc` is finite. A `dc` that is not
/// finite starts again at zero.
pub fn condition(block: &mut [Complex32], dc: Option<&mut DcMean>) -> f32 {
    let mut zero = DcMean::default();
    let track = dc.is_some();
    let dc = dc.unwrap_or(&mut zero);
    if !(dc.mean.re.is_finite() && dc.mean.im.is_finite()) {
        *dc = DcMean::default();
    }
    if track && dc.n == 0 {
        dc.start(block);
    }
    let mut peaks = [0.0f32; GROUP];
    let mut groups = block.chunks_exact_mut(GROUP);
    for g in &mut groups {
        let d = dc.mean;
        let mut sum = [Complex32::default(); GROUP];
        for i in 0..GROUP {
            let (y, v, a) = one(g[i], d);
            g[i] = y;
            sum[i] = v;
            peaks[i] = if a > peaks[i] { a } else { peaks[i] };
        }
        if track {
            let s = (sum[0] + sum[1]) + (sum[2] + sum[3]) + ((sum[4] + sum[5]) + (sum[6] + sum[7]));
            let k = dc.weight(GROUP);
            dc.mean += (s - d * GROUP as f32) * k;
        }
    }
    let mut peak = peaks.iter().fold(0.0f32, |m, &p| m.max(p));
    for s in groups.into_remainder() {
        let d = dc.mean;
        let (y, v, a) = one(*s, d);
        *s = y;
        peak = peak.max(a);
        if track {
            let k = dc.weight(1);
            dc.mean += (v - d) * k;
        }
    }
    peak
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peak_of_a_block_and_bad_samples_become_zero() {
        let mut v = vec![
            Complex32::new(0.1, -0.5),
            Complex32::new(f32::NAN, 0.9),
            Complex32::new(0.3, 0.0),
            Complex32::new(f32::INFINITY, f32::NEG_INFINITY),
        ];
        assert_eq!(condition(&mut v, None), 0.5);
        assert_eq!(v[0], Complex32::new(0.1, -0.5));
        assert_eq!(v[1], Complex32::default());
        assert_eq!(v[3], Complex32::default());
        assert_eq!(condition(&mut [], None), 0.0);
        // the same with a block longer than one group
        let mut long = vec![Complex32::new(0.25, -0.125); 37];
        long[5] = Complex32::new(0.0, f32::NAN);
        long[20] = Complex32::new(-0.75, 0.0);
        long[36] = Complex32::new(0.0, 0.8);
        assert_eq!(condition(&mut long, None), 0.8);
        assert_eq!(long[5], Complex32::default());
        assert!(long.iter().all(|s| s.re.is_finite() && s.im.is_finite()));
    }

    #[test]
    fn dc_spike_is_removed_and_tone_kept() {
        let mut dc = DcMean::default();
        let n = 400_003;
        let mut v: Vec<Complex32> = (0..n)
            .map(|i| {
                let ph = 2.0 * std::f32::consts::PI * 0.01 * i as f32;
                Complex32::new(0.4 + ph.cos(), 0.4 + ph.sin())
            })
            .collect();
        let mut peak = 0.0f32;
        for b in v.chunks_mut(24_001) {
            peak = peak.max(condition(b, Some(&mut dc)));
        }
        assert!((peak - 1.4).abs() < 0.01, "peak {peak}");
        assert!((dc.mean() - Complex32::new(0.4, 0.4)).norm() < 0.01, "dc {dc:?}");
        let tail = &v[n - 100_000..];
        let mean = tail.iter().sum::<Complex32>() / tail.len() as f32;
        assert!(mean.norm() < 0.01, "mean {mean}");
        let p = tail.iter().map(|s| s.norm_sqr()).sum::<f32>() / tail.len() as f32;
        assert!((p - 1.0).abs() < 0.05, "power {p}");
    }

    #[test]
    fn bad_samples_do_not_move_the_mean() {
        let mut dc = DcMean { mean: Complex32::new(0.25, -0.25), n: WHOLE };
        let mut bad = vec![Complex32::new(f32::NAN, 1.0); 100];
        assert_eq!(condition(&mut bad, Some(&mut dc)), 0.0);
        assert_eq!(dc.mean(), Complex32::new(0.25, -0.25));
        assert!(bad.iter().all(|s| *s == Complex32::default()));
        dc.restart();
        condition(&mut [Complex32::new(f32::NAN, 1.0); 100], Some(&mut dc));
        assert_eq!(dc.mean(), Complex32::new(0.25, -0.25), "nothing to start from yet");
        let mut dc = DcMean { mean: Complex32::new(f32::NAN, 0.0), n: WHOLE };
        let mut x = [Complex32::new(1.0, 1.0)];
        condition(&mut x, Some(&mut dc));
        assert!(dc.mean().re.is_finite() && x[0].re.is_finite());
    }

    #[test]
    fn the_dc_of_another_frequency_is_gone_at_once() {
        // the DC jumps by 0.02 in noise of 0.05: what is left of it in the first 8192 samples after the jump
        let mut seed = 1u32;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        let mut block = |dc: f32| -> Vec<Complex32> { (0..2048).map(|_| Complex32::new(dc + 0.1 * noise(), 0.1 * noise())).collect() };
        let mut dc = DcMean::default();
        for _ in 0..40 {
            condition(&mut block(0.03), Some(&mut dc));
        }
        let mut left = |mut dc: DcMean| {
            let out: Vec<Complex32> = (0..4)
                .flat_map(|_| {
                    let mut b = block(0.05);
                    condition(&mut b, Some(&mut dc));
                    b
                })
                .collect();
            (out.iter().sum::<Complex32>() / out.len() as f32).norm()
        };
        assert!(left(dc) > 0.015, "it goes slowly");
        dc.restart();
        // the mean of the noise alone is about 0.0005
        assert!(left(dc) < 0.002, "{}", left(dc));
    }
}
