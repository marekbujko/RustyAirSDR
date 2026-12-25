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

/// What the library's own balancer makes of the same input: `iqbalancer.c` of
/// github.com/airspy/airspyhf (commit 2e2bf92), compiled with gcc on x86-64
/// with `iq_balancer_create(0.00006, -0.0045)`, `iq_balancer_set_optimal_point(0)`
/// and blocks of 5888 samples; the numbers are its `phase` and `amplitude`, and
/// the first and the last sample of the block. Its FFT is less exact than ours,
/// so the last digits differ.
#[test]
fn the_correction_is_that_of_libairspyhf() {
    let c = Complex32::new;
    let want = [
        (
            1,
            0.000_06,
            -0.0045,
            c(-0.255_555_66, -0.154_607_43),
            c(-0.468_716_47, 0.139_701_23),
        ),
        (
            200,
            -0.025_601_996,
            -0.026_137_01,
            c(0.241_512_34, -0.251_627_4),
            c(-0.312_447_25, 0.302_363_34),
        ),
        (
            350,
            -0.025_811_32,
            -0.025_504_28,
            c(-0.025_302_75, 0.447_385_22),
            c(-0.098_184_064, -0.064_294_15),
        ),
        (
            500,
            -0.025_475_817,
            -0.025_314_936,
            c(-0.338_229_42, -0.446_180_28),
            c(0.464_948_27, -0.388_902_13),
        ),
    ];
    let mut b = IqBalancer::new();
    b.reset();
    // noise, with the I/Q gain and phase off and a DC
    let mut state = 1u32;
    let mut noise = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((state >> 17) as f32 - 16384.0) / 32768.0
    };
    let mut v = vec![Complex32::default(); BLOCK];
    for k in 1..=500 {
        for s in &mut v {
            let (x, y) = (noise(), noise());
            *s = c(x * 1.05 + 0.02, y + 0.05 * x - 0.01);
        }
        b.process(&mut v);
        if let Some(&(_, phase, amplitude, first, last)) = want.iter().find(|w| w.0 == k) {
            let got = b.correction();
            let near = |a: f32, b: f32| (a - b).abs() < 2e-6;
            assert!(
                near(got.phase, phase) && near(got.amplitude, amplitude),
                "{k}: {got:?}"
            );
            for (got, want) in [(v[0], first), (v[BLOCK - 1], last)] {
                assert!((got - want).norm() < 2e-6, "{k}: {got} {want}");
            }
        }
    }
}
