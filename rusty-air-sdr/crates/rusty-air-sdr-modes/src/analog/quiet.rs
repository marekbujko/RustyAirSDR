// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The noise beside an AM channel, with other stations there.
//!
//! On medium and short wave the next broadcasters are 5, 9 or 10 kHz away and
//! can be as strong as the tuned one, so the power outside the pass band is
//! not the noise. The quietest part of it is.

use super::voice::FS;
use rusty_air_sdr_core::Complex32;
use rusty_air_sdr_dsp::fixed_fft::Fft;

/// Bins over the 48 kHz: 750 Hz each.
const N: usize = 64;
/// The engine's resampler keeps this much of the 48 kHz on each side, Hz.
const KEPT: f32 = 0.38 * FS;
/// The noise is the level that this part of the bins outside the pass band is
/// under.
const SHARE: usize = 6;
/// Seconds of the average.
const SECONDS: f32 = 0.2;

pub(super) struct Quiet {
    fft: Fft,
    window: Vec<f32>,
    block: Vec<Complex32>,
    /// Mean power density of each bin (power in 1 Hz).
    avg: [f32; N],
    /// Blocks in the average, up to those of [`SECONDS`].
    count: f32,
    /// The bins outside the pass band.
    outside: Vec<usize>,
}

impl Quiet {
    /// For a pass band `band_hz` wide around the centre.
    pub(super) fn new(band_hz: f32) -> Quiet {
        // Blackman: next to nothing of a strong carrier 3 bins away
        let window: Vec<f32> = (0..N)
            .map(|i| {
                let x = std::f32::consts::TAU * i as f32 / N as f32;
                0.42 - 0.5 * x.cos() + 0.08 * (2.0 * x).cos()
            })
            .collect();
        let hz = FS / N as f32;
        let outside = (0..N)
            .filter(|&i| {
                let f = i.min(N - i) as f32 * hz;
                f > 0.5 * band_hz + hz && f < KEPT
            })
            .collect();
        Quiet { fft: Fft::new(N), window, block: Vec::with_capacity(N), avg: [0.0; N], count: 0.0, outside }
    }

    pub(super) fn feed(&mut self, iq: &[Complex32]) {
        let scale = 1.0 / (FS * self.window.iter().map(|w| w * w).sum::<f32>());
        for &x in iq {
            self.block.push(x);
            if self.block.len() < N {
                continue;
            }
            for (v, w) in self.block.iter_mut().zip(&self.window) {
                *v *= *w;
            }
            self.fft.forward(&mut self.block);
            self.count = (self.count + 1.0).min(SECONDS * FS / N as f32);
            for (a, v) in self.avg.iter_mut().zip(&self.block) {
                *a += (v.norm_sqr() * scale - *a) / self.count;
            }
            self.block.clear();
            if self.avg.iter().any(|a| !a.is_finite()) {
                (self.avg, self.count) = ([0.0; N], 0.0);
            }
        }
    }

    /// Noise power in 1 Hz. None: no block yet, or no room outside the pass band.
    pub(super) fn density(&self) -> Option<f32> {
        let mut v: Vec<f32> = self.outside.iter().map(|&i| self.avg[i]).collect();
        if v.is_empty() || self.count < 1.0 {
            return None;
        }
        let k = v.len() / SHARE;
        Some(*v.select_nth_unstable_by(k, f32::total_cmp).1)
    }
}
