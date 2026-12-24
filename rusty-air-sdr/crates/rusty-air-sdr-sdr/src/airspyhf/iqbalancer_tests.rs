// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;
use std::f64::consts::TAU;

/// The samples of one USB transfer at 912 kHz.
const BLOCK: usize = 46 * 512 / 4;
/// Two corrections are done after this many samples.
const SETTLE: usize = 280 * BLOCK;
const TAIL: usize = 20 * BLOCK;
/// Of the sample rate. Whole cycles in `TAIL`, so that they do not leak.
const TONES: [(f64, f64); 2] = [(0.3, 1.0 / 8.0), (0.1, -1.0 / 4.0 - 1.0 / 128.0)];

/// Both tones and a DC, with the I/Q gain off by `gain` and the phase by
/// `degrees`.
fn signal(gain: f64, degrees: f64) -> Vec<Complex32> {
    let p = degrees.to_radians();
    let sample = |k: usize| {
        let (mut i, mut q) = (0.0, 0.0);
        for (a, f) in TONES {
            let (s, c) = (TAU * (f * k as f64).fract()).sin_cos();
            i += a * c;
            q += a * (s * p.cos() + c * p.sin());
        }
        Complex32::new((i * (1.0 + gain) + 0.02) as f32, (q - 0.01) as f32)
    };
    (0..SETTLE + TAIL).map(sample).collect()
}

/// The level at `f` over the last samples (dBFS).
fn level(v: &[Complex32], f: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (k, s) in v[SETTLE..].iter().enumerate() {
        let (sin, cos) = (-TAU * (f * k as f64).fract()).sin_cos();
        let (i, q) = (f64::from(s.re), f64::from(s.im));
        re += i * cos - q * sin;
        im += i * sin + q * cos;
    }
    20.0 * (re.hypot(im) / TAIL as f64).max(1e-9).log10()
}

fn balanced(mut v: Vec<Complex32>) -> Vec<Complex32> {
    let mut b = IqBalancer::new();
    b.reset();
    for part in v.chunks_mut(BLOCK) {
        b.process(part);
    }
    v
}

#[test]
fn the_image_of_a_known_imbalance_falls_by_50_db() {
    let raw = signal(0.05, 3.0);
    let out = balanced(raw.clone());
    for (_, f) in TONES {
        let before = level(&raw, -f) - level(&raw, f);
        let after = level(&out, -f) - level(&out, f);
        assert!((-30.0..-28.0).contains(&before), "{f}: {before}");
        assert!(after < before - 50.0, "{f}: {before} to {after}");
    }
    assert!(level(&raw, 0.0) > -34.0 && level(&out, 0.0) < -80.0);
}

#[test]
fn a_clean_signal_stays_clean() {
    let raw = signal(0.0, 0.0);
    let out = balanced(raw.clone());
    for (_, f) in TONES {
        assert!((level(&out, f) - level(&raw, f)).abs() < 0.01);
        let image = level(&out, -f) - level(&out, f);
        assert!(image < -90.0, "{f}: {image}");
    }
}

#[test]
fn a_reset_and_a_weak_signal_keep_the_correction() {
    let mut b = IqBalancer::new();
    let start = b.correction();
    let mut v = signal(0.05, 3.0);
    for part in v.chunks_mut(BLOCK) {
        b.process(part);
    }
    let found = b.correction();
    assert_ne!(found, start);
    b.reset();
    for _ in 0..300 {
        b.process(&mut [Complex32::new(1e-4, 0.0); BLOCK]);
    }
    assert_eq!(b.correction(), found);
}

#[test]
fn any_block_size_gives_finite_samples() {
    let mut b = IqBalancer::new();
    b.process(&mut []);
    let mut v = signal(0.05, 3.0);
    v.truncate(3 * WORK);
    let mut rest = v.as_mut_slice();
    for n in [1, 2, 1, 7, WORK + 5, 3].into_iter().cycle() {
        if rest.len() < n {
            break;
        }
        let (part, r) = rest.split_at_mut(n);
        b.process(part);
        rest = r;
    }
    assert!(v.iter().all(|s| s.re.is_finite() && s.im.is_finite()));
}
