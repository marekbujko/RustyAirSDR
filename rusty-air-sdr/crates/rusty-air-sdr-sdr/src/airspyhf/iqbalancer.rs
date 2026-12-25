// SPDX-License-Identifier: BSD-3-Clause AND GPL-3.0-or-later
// Copyright (c) 2016-2023, Youssef Touil <youssef@airspy.com>
// Copyright (c) 2018, Leif Asbrink <leif@sm5bsz.com>
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors (the Rust port)
//
// Ported from libairspyhf (https://github.com/airspy/airspyhf, libairspyhf/src/iqbalancer.c and .h), whose licence is:
//
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without modification, are permitted provided that the
// following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this list of conditions and the following
//   disclaimer.
// - Redistributions in binary form must reproduce the above copyright notice, this list of conditions and the following
//   disclaimer in the documentation and/or other materials provided with the distribution.
// - Neither the name of Airspy HF+ nor the names of its contributors may be used to endorse or promote products derived
//   from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES,
// INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
// SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY,
// WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

//! The IQ balancer of libairspyhf: removes the DC and the mirror image of a
//! zero-IF stream. It correlates each FFT bin with its mirror bin, once as
//! received and once with a small extra correction, and steps the phase and
//! the amplitude correction to where that correlation is zero.
//!
//! The arithmetic is the library's, in its order; only the FFT is rustfft's
//! (more exact than the library's own). Left out: an optimal point other than
//! the centre and the settings of `iq_balancer_configure`, which no part of
//! this program uses, and the smaller settings that the library has for 32-bit
//! ARM.

use rustfft::{Fft, FftPlanner};
use rusty_air_sdr_core::Complex32;
use std::sync::Arc;

const BINS: usize = 4096;
/// The bins at each end of the spectrum that are not looked at.
const EDGE: usize = BINS / 22;
/// The bins on each side of the centre that are not looked at.
const CENTER: usize = 2;
/// FFTs per working buffer, each half a length after the last.
const FFTS: usize = 4;
const HOP: usize = BINS / 2;
/// The samples that are looked at in one go.
const WORK: usize = BINS * 3;
/// Working buffers passed over for each one that is looked at.
const SKIP: u32 = 2;
/// The same after a reset.
const SKIP_ON_RESET: i32 = 2;
/// A correction follows more than this number of FFTs.
const FFTS_PER_STEP: i32 = 16 * FFTS as i32;
/// The corrections that are averaged.
const LOOKBACK: usize = 4;
/// The extra phase and amplitude of the second correlation.
const STEP: f32 = 1e-2;
const MAX_MU: f32 = 50.0;
const MIN_DELTA_MU: f32 = 0.1;
/// How fast the DC average follows, per sample.
const DC_STEP: f32 = 1e-4;
/// An FFT block with less power than this is not used.
const MIN_POWER: f32 = 0.01;
const POWER_DECAY: f32 = 0.98;
const EPSILON: f32 = 0.01;
const INITIAL_PHASE: f32 = 0.00006;
const INITIAL_AMPLITUDE: f32 = -0.0045;

/// A phase and an amplitude correction.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Correction {
    pub phase: f32,
    pub amplitude: f32,
}

impl Correction {
    #[inline]
    fn apply(self, s: Complex32) -> Complex32 {
        Complex32::new(
            (s.re + self.phase * s.im) * (1.0 + self.amplitude),
            (s.im + self.phase * s.re) * (1.0 - self.amplitude),
        )
    }
}

pub struct IqBalancer {
    now: Correction,
    last: Correction,
    dc: Complex32,
    fft: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    window: Vec<f32>,
    /// One FFT block.
    block: Vec<Complex32>,
    work: Vec<Complex32>,
    skipped: u32,
    reset: bool,
    /// FFTs since the last correction; below 0: working buffers to pass over.
    averaged: i32,
    corr: Vec<Complex32>,
    corr_plus: Vec<Complex32>,
    /// The power of each bin.
    boost: Vec<f32>,
    total_power: f32,
    max_power: f32,
    raw: [Correction; LOOKBACK],
    raw_count: usize,
    raw_next: usize,
}

impl Default for IqBalancer {
    fn default() -> Self {
        Self::new()
    }
}

impl IqBalancer {
    /// A balancer that starts at the library's typical correction.
    pub fn new() -> IqBalancer {
        let fft = FftPlanner::new().plan_fft_forward(BINS);
        IqBalancer {
            now: Correction {
                phase: INITIAL_PHASE,
                amplitude: INITIAL_AMPLITUDE,
            },
            last: Correction::default(),
            dc: Complex32::default(),
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            window: (0..BINS).map(window).collect(),
            block: vec![Complex32::default(); BINS],
            work: Vec::with_capacity(WORK),
            skipped: 0,
            reset: false,
            averaged: 0,
            corr: vec![Complex32::default(); BINS],
            corr_plus: vec![Complex32::default(); BINS],
            boost: vec![0.0; BINS],
            total_power: 0.0,
            max_power: 0.0,
            raw: [Correction::default(); LOOKBACK],
            raw_count: 0,
            raw_next: 0,
        }
    }

    /// Drops what was measured so far, because the LO moved. The correction in
    /// use and the DC average stay.
    pub fn reset(&mut self) {
        self.reset = true;
    }

    /// The DC average starts again from the mean of `iq`. The library lets the old one run out.
    pub fn start_dc(&mut self, iq: &[Complex32]) {
        if !iq.is_empty() {
            self.dc = iq.iter().sum::<Complex32>() / iq.len() as f32;
        }
    }

    /// The correction in use.
    pub fn correction(&self) -> Correction {
        self.now
    }

    /// Corrects one block. As in the library, what does not fit in the working
    /// buffer is not looked at, so a block should be one USB transfer.
    pub fn process(&mut self, iq: &mut [Complex32]) {
        for s in iq.iter_mut() {
            self.dc += (*s - self.dc) * DC_STEP;
            *s -= self.dc;
        }
        let n = iq.len().min(WORK - self.work.len());
        self.work.extend_from_slice(&iq[..n]);
        if self.work.len() == WORK {
            self.skipped += 1;
            if self.skipped > SKIP {
                self.skipped = 0;
                self.estimate();
            }
            self.work.clear();
        }
        self.adjust(iq);
    }

    /// Applies the correction. The library blends from the new correction to
    /// the last one, not the other way round; so does this.
    fn adjust(&mut self, iq: &mut [Complex32]) {
        // a block of one sample: the library divides by zero
        let end = iq.len().saturating_sub(1).max(1);
        let scale = 1.0 / end as f32;
        let (now, last) = (self.now, self.last);
        for (i, s) in iq.iter_mut().enumerate() {
            let (a, b) = (i as f32, (end - i) as f32);
            *s = Correction {
                phase: (a * last.phase + b * now.phase) * scale,
                amplitude: (a * last.amplitude + b * now.amplitude) * scale,
            }
            .apply(*s);
        }
        self.last = now;
    }

    /// Looks at the working buffer; steps the correction when enough is known.
    fn estimate(&mut self) {
        if self.reset {
            self.reset = false;
            self.averaged = -SKIP_ON_RESET;
            self.max_power = 0.0;
        }
        if self.averaged < 0 {
            self.averaged += 1;
            return;
        }
        if self.averaged == 0 {
            self.total_power = 0.0;
            self.boost.fill(0.0);
            self.corr.fill(Complex32::default());
            self.corr_plus.fill(Complex32::default());
        }
        self.max_power *= POWER_DECAY;
        let used = self.correlate();
        if used == 0 {
            return;
        }
        self.averaged += used;
        if self.averaged <= FFTS_PER_STEP {
            return;
        }
        self.averaged = 0;
        // much weaker than what the correction came from: keep that one
        if self.total_power < self.max_power {
            return;
        }
        self.max_power = self.total_power;

        let a = self.utility(&self.corr);
        let b = self.utility(&self.corr_plus);
        let new = Correction {
            phase: self.now.phase + STEP * mu(a.im, b.im),
            amplitude: self.now.amplitude + STEP * mu(a.re, b.re),
        };
        self.now = self.average(new);
    }

    /// The mean of `new` and the corrections found before it.
    fn average(&mut self, new: Correction) -> Correction {
        self.raw_count = (self.raw_count + 1).min(LOOKBACK);
        self.raw[self.raw_next] = new;
        let mut sum = new;
        for back in 1..self.raw_count {
            let r = self.raw[(self.raw_next + LOOKBACK - back) % LOOKBACK];
            sum.phase += r.phase;
            sum.amplitude += r.amplitude;
        }
        self.raw_next = (self.raw_next + 1) % LOOKBACK;
        let n = self.raw_count as f32;
        Correction {
            phase: sum.phase / n,
            amplitude: sum.amplitude / n,
        }
    }

    /// Adds the working buffer to both correlations; returns the FFT blocks
    /// that had enough power.
    fn correlate(&mut self) -> i32 {
        let plus = Correction {
            phase: self.now.phase + STEP,
            amplitude: self.now.amplitude + STEP,
        };
        let mut used = 0;
        for k in 0..FFTS {
            let from = k * HOP;
            let mut power = 0f32;
            for s in &self.work[from..from + BINS] {
                power += s.re * s.re + s.im * s.im;
            }
            if power <= MIN_POWER {
                continue;
            }
            used += 1;
            self.total_power += power;
            self.spectrum(from, self.now);
            add_mirror(&self.block, &mut self.corr);
            for (b, s) in self.boost.iter_mut().zip(&self.block) {
                *b += s.re * s.re + s.im * s.im;
            }
            self.spectrum(from, plus);
            add_mirror(&self.block, &mut self.corr_plus);
        }
        used
    }

    /// The spectrum of the FFT block at `from` with the correction `c`, the
    /// centre in the middle, in `self.block`.
    fn spectrum(&mut self, from: usize, c: Correction) {
        let samples = self.work[from..from + BINS].iter().zip(&self.window);
        for (b, (&s, &w)) in self.block.iter_mut().zip(samples) {
            *b = c.apply(s) * w;
        }
        self.fft
            .process_with_scratch(&mut self.block, &mut self.scratch);
        self.block.rotate_left(BINS / 2);
    }

    /// A correlation summed over the bins, most weight on weak bins whose
    /// mirror bin is strong.
    fn utility(&self, corr: &[Complex32]) -> Complex32 {
        let per_bin = 1.0 / EDGE as f32;
        let mut acc = Complex32::default();
        for (i, &c) in corr.iter().enumerate().take(BINS - EDGE + 1).skip(EDGE) {
            let distance = i.abs_diff(BINS / 2);
            if distance <= CENTER {
                continue;
            }
            let near = if distance > EDGE {
                1.0
            } else {
                distance as f32 * per_bin
            };
            acc += c * (near * (self.boost[BINS - i] / (self.boost[i] + EPSILON)));
        }
        acc
    }
}

/// How many steps from `a` to where the correlation is zero, when one step
/// gives `b`.
fn mu(a: f32, b: f32) -> f32 {
    let d = a - b;
    if d.abs() > MIN_DELTA_MU {
        (a / d).clamp(-MAX_MU, MAX_MU)
    } else {
        0.0
    }
}

/// Adds the product of each bin and its mirror bin, both ways round.
fn add_mirror(spectrum: &[Complex32], corr: &mut [Complex32]) {
    for i in EDGE..=BINS / 2 {
        let j = BINS - i;
        let c = spectrum[i] * spectrum[j];
        corr[i] += c;
        if i != j {
            corr[i] += c;
            corr[j] = corr[i];
        }
    }
}

/// Blackman-Harris, with the library's constants.
fn window(i: usize) -> f32 {
    let x = 2.0 * std::f64::consts::PI * i as f64 / (BINS - 1) as f64;
    let c = [0.35875f32, 0.48829, 0.14128, 0.01168].map(f64::from);
    (c[0] - c[1] * x.cos() + c[2] * (2.0 * x).cos() - c[3] * (3.0 * x).cos()) as f32
}

#[cfg(test)]
#[path = "iqbalancer_tests.rs"]
mod tests;
