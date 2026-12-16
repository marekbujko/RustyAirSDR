// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Soft bits with a channel estimate (port of `channelSoft` in `core/src/dab/dab_rx.cpp`).
//!
//! Plain differential detection (the product of two noisy symbols) loses about 3 dB against coherent detection. The channel is known at the phase
//! reference symbol and changes slowly from symbol to symbol, so it is estimated: from the phase reference first, then from each symbol with the
//! decided symbols taken out. The estimate is cleaned in the delay domain: only the taps of the impulse response that stand out of the noise in the
//! phase reference symbol are kept, which takes the noise and most decision errors out of it. The soft bits of each DQPSK symbol d_l then come from
//! both received symbols (log-MAP over the unknown absolute phase s_{l-1}):
//!   M(d) = max*_s Re(conj(s) (conj(H_{l-1}) y_{l-1} + conj(H_l) y_l conj(d)))
//! which turns into differential detection when the estimate is poor and into coherent detection when it is good. A channel that changes fast
//! (the decided symbols, and with them the estimate, unreliable) makes the frame go back to differential detection.

use super::*;

const R2: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The correction log(1 + e^-d) of the Jacobian logarithm in steps of 1/8 (as the C++ table).
static CORRECTION: std::sync::LazyLock<[f32; 64]> =
    std::sync::LazyLock::new(|| std::array::from_fn(|i| (-((i as f32 + 0.5) / 8.0)).exp().ln_1p()));

/// log(e^a + e^b) (the Jacobian logarithm).
#[inline]
fn max_star(a: f32, b: f32, tab: &[f32; 64]) -> f32 {
    let m = a.max(b);
    let d = (a - b).abs();
    if d < 8.0 {
        m + tab[(d * 8.0) as usize]
    } else {
        m
    }
}

impl Ofdm {
    /// The channel at the carriers from one raw estimate per carrier: through the delay domain, only the masked taps kept.
    fn clean_estimate(
        &mut self,
        e: &[Complex32],
        mask: &[f32],
        tmp: &mut Vec<Complex32>,
        out: &mut [Complex32],
    ) {
        tmp.clear();
        tmp.resize(TU, Complex32::new(0.0, 0.0));
        for (n, v) in e.iter().enumerate() {
            tmp[self.bins[n]] = *v;
        }
        self.inv.process_with_scratch(tmp, &mut self.scratch);
        for (v, m) in tmp.iter_mut().zip(mask) {
            *v *= *m;
        }
        self.fwd.process_with_scratch(tmp, &mut self.scratch);
        for (n, o) in out.iter_mut().enumerate() {
            *o = tmp[self.bins[n]];
        }
    }

    /// Coherent soft bits of the frame from the spectra `ys` (carrier n of symbol l at `ys[l * CARRIERS + n]`, symbol 0 the phase reference),
    /// written to `fic` and `msc`. False (nothing written) when the channel estimate cannot be trusted: plain differential then.
    pub(super) fn channel_soft(
        &mut self,
        ys: &[Complex32],
        good: bool,
        fic: &mut [i8],
        msc: &mut [i8],
    ) -> bool {
        if ys.len() != SYMBOLS * CARRIERS {
            return false;
        }
        let mut tmp = Vec::new();
        let mut e: Vec<Complex32> = (0..CARRIERS)
            .map(|n| ys[n] * self.prs_conj[self.bins[n]])
            .collect();
        // the taps that stand out of the phase reference impulse response (12 times the median tap power), widened by two samples
        tmp.clear();
        tmp.resize(TU, Complex32::new(0.0, 0.0));
        for (n, v) in e.iter().enumerate() {
            tmp[self.bins[n]] = *v;
        }
        self.inv.process_with_scratch(&mut tmp, &mut self.scratch);
        let p: Vec<f32> = tmp.iter().map(|v| v.norm_sqr()).collect();
        let mut c = p.clone();
        let (_, med, _) = c.select_nth_unstable_by(TU / 2, f32::total_cmp);
        let thr = 12.0 * *med;
        let mut mask = vec![0f32; TU];
        for (i, &v) in p.iter().enumerate() {
            if v > thr {
                for d in -2i32..=2 {
                    mask[(i as i32 + d).rem_euclid(TU as i32) as usize] = 1.0 / TU as f32;
                }
            }
        }
        let kept = mask.iter().filter(|m| **m > 0.0).count();
        if kept == 0 || kept > TU / 4 {
            return false; // nothing stands out (no signal) or nothing is sparse (noise-like)
        }
        let mut ha = vec![Complex32::new(0.0, 0.0); CARRIERS];
        let mut hb = ha.clone();
        self.clean_estimate(&e, &mask, &mut tmp, &mut ha);
        let mut hp = ha.clone(); // two symbols back: a straight line through the last two predicts the next
        let tab: &[f32; 64] = &CORRECTION;
        let mut llr = vec![0f32; (SYMBOLS - 1) * 2 * CARRIERS];
        let (mut sum, mut dh, mut ph) = (0f64, 0f64, 0f64);
        for l in 1..SYMBOLS {
            let y0 = &ys[(l - 1) * CARRIERS..l * CARRIERS];
            let y1 = &ys[l * CARRIERS..(l + 1) * CARRIERS];
            // the phase reference is on the axes, every DQPSK step turns by an odd multiple of 45 degrees
            let diag = l & 1 == 1;
            // decide s_l with the estimate of the symbol before, then estimate the channel of this one
            for n in 0..CARRIERS {
                let z = (ha[n] * 2.0 - hp[n]).conj() * y1[n];
                let s = if diag {
                    Complex32::new(
                        if z.re >= 0.0 { R2 } else { -R2 },
                        if z.im >= 0.0 { R2 } else { -R2 },
                    )
                } else if z.re.abs() >= z.im.abs() {
                    Complex32::new(if z.re >= 0.0 { 1.0 } else { -1.0 }, 0.0)
                } else {
                    Complex32::new(0.0, if z.im >= 0.0 { 1.0 } else { -1.0 })
                };
                e[n] = y1[n] * s.conj();
            }
            self.clean_estimate(&e, &mask, &mut tmp, &mut hb);
            // the noise of this symbol: what is left after the channel times the decided symbol
            let (mut res, mut pw) = (0f64, 0f64);
            for n in 0..CARRIERS {
                res += (e[n] - hb[n]).norm_sqr() as f64;
                pw += hb[n].norm_sqr() as f64;
            }
            let g = (2.0 * CARRIERS as f64 / res.max(1e-6 * pw + 1e-30)) as f32; // 2 / sigma^2
            let o = &mut llr[(l - 1) * 2 * CARRIERS..l * 2 * CARRIERS];
            for n in 0..CARRIERS {
                let a = ha[n].conj() * y0[n];
                let b = hb[n].conj() * y1[n];
                let m = |dr: f32, di: f32| {
                    let wr = g * (a.re + (b.re * dr + b.im * di) * R2);
                    let wi = g * (a.im + (b.im * dr - b.re * di) * R2);
                    if diag {
                        // s_{l-1} on the axes
                        max_star(max_star(wr, -wr, tab), max_star(wi, -wi, tab), tab)
                    } else {
                        let (p, q) = ((wr + wi) * R2, (wr - wi) * R2);
                        max_star(max_star(p, -p, tab), max_star(q, -q, tab), tab)
                    }
                };
                let (mpp, mpm, mmp, mmm) = (m(1.0, 1.0), m(1.0, -1.0), m(-1.0, 1.0), m(-1.0, -1.0));
                let l0 = max_star(mmp, mmm, tab) - max_star(mpp, mpm, tab); // > 0: the real part negative, bit 1
                let l1 = max_star(mpm, mmm, tab) - max_star(mpp, mmp, tab);
                o[n] = l0;
                o[CARRIERS + n] = l1;
                sum += (l0.abs() + l1.abs()) as f64;
            }
            for n in 0..CARRIERS {
                dh += (hb[n] - ha[n]).norm_sqr() as f64;
                ph += ha[n].norm_sqr() as f64;
            }
            std::mem::swap(&mut hp, &mut ha);
            std::mem::swap(&mut ha, &mut hb);
        }
        if !(sum.is_finite() && dh.is_finite() && dh < 0.05 * ph) {
            return false;
        }
        let mean = sum / llr.len() as f64 + 1e-12;
        if good {
            self.llr_ref = if self.llr_ref > 0.0 {
                0.8 * self.llr_ref + 0.2 * mean
            } else {
                mean
            };
        }
        let sc = (40.0 / mean.max(self.llr_ref)) as f32;
        let q8 = |v: f32| (v * sc).round().clamp(-127.0, 127.0) as i8;
        for l in 1..SYMBOLS {
            let o = &llr[(l - 1) * 2 * CARRIERS..l * 2 * CARRIERS];
            let dst = if l <= FIC_SYMBOLS {
                &mut fic[(l - 1) * 2 * CARRIERS..l * 2 * CARRIERS]
            } else {
                &mut msc[(l - FIC_SYMBOLS - 1) * 2 * CARRIERS..(l - FIC_SYMBOLS) * 2 * CARRIERS]
            };
            for (d, v) in dst.iter_mut().zip(o) {
                *d = q8(*v);
            }
        }
        true
    }
}
