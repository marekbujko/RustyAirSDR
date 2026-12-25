// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! One digital signal that fills most of the band: the quiet part beside it
//! is the noise, never a filter edge, wherever the signal is in the band.

use super::*;
use crate::widgets::auto_levels_probe::Frames;

/// Width and rate (MHz): DAB, DVB-T, LTE.
const SIGNALS: [(f64, f64); 9] = [(1.536, 2.048), (1.536, 1.92), (1.536, 1.8), (7.61, 10.0), (7.61, 9.0), (7.61, 8.0), (9.0, 12.0), (9.0, 10.0), (4.5, 6.0)];

/// The levels of `n` bins: noise at `noise` dBFS in 1 Hz, and a signal
/// `width` wide (MHz) and `off` MHz beside the middle, `snr` dB over it. It
/// comes up over `slope` MHz, and its shoulders are 40 dB under it.
fn shape(n: usize, (width, rate): (f64, f64), off: f64, snr: f64, noise: f64, slope: f64) -> Vec<f32> {
    let bin = noise + 10.0 * (rate * 1e6 / n as f64).log10();
    (0..n)
        .map(|i| {
            let f = ((i as f64 + 0.5) / n as f64 - 0.5) * rate;
            let out = (f - off).abs() - width / 2.0;
            let own = if out <= 0.0 { snr } else { (snr - 200.0 * out / slope).max(snr - 40.0 - 20.0 * out / (0.1 * width)) };
            (bin + 10.0 * (1.0 + 10f64.powf(own / 10.0)).log10()) as f32
        })
        .collect()
}

/// Levels in the frames of `shape` after a second: the floor with the edges
/// and the noise of the shape.
fn floor_error(shape: Vec<f32>, rate: f64, noise: f32) -> f32 {
    let mut fr = Frames::new(shape, 3);
    let mut e = BandEdges::default();
    let (mut worst, n) = (f32::MIN, fr.shape.len());
    let bin = noise + 10.0 * (rate as f32 * 1e6 / n as f32).log10();
    for i in 0..45 {
        let v = fr.next(0.0);
        let part = e.update(&v, WHOLE, rate * 1e6, 0.0, 1);
        if i == 0 || i > 30 {
            // the floor of all the bins may itself be on a signal that leaves too little noise
            let all = floor_of(&v, TRACE_SHARE).unwrap();
            worst = worst.max(floor_of(&v[part_bins(n, WHOLE, part)], TRACE_SHARE).unwrap() - all.max(bin));
        }
    }
    worst
}

/// The floor is not higher than it is with all the bins, for each signal,
/// place, strength and noise. The noise: a usual radio, and one so quiet that
/// its level says nothing.
fn all_signals(slope: f64) -> Vec<String> {
    let mut bad = Vec::new();
    for (width, rate) in SIGNALS {
        for off in [0.0, 0.004, -0.016, 0.03, -0.05, 0.08] {
            for snr in [20.0, 27.0, 35.0, 45.0, 60.0] {
                for (n, noise) in [(2048, -130.0), (8192, -130.0), (4096, -158.0)] {
                    let e = floor_error(shape(n, (width, rate), off * rate, snr, noise, slope * rate), rate, noise as f32);
                    if e > 1.0 {
                        bad.push(format!("{width} in {rate} MHz, {off} of the band off, {snr} dB, noise {noise}, {n} bins: {e:+.1} dB"));
                    }
                }
            }
        }
    }
    bad
}

#[test]
fn the_noise_beside_a_wide_signal_is_not_an_edge() {
    let bad = all_signals(0.004);
    assert!(bad.is_empty(), "{} of 810:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn nor_beside_one_with_a_slow_slope() {
    // a root-raised-cosine edge: only the level of the noise tells it from a filter's
    let bad: Vec<String> = all_signals(0.06).into_iter().filter(|b| !b.contains("noise -158")).collect();
    assert!(bad.is_empty(), "{}:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn a_retune_with_a_wide_signal_in_the_band_keeps_the_floor() {
    // through the band in steps, and back to the middle
    let mut e = BandEdges::default();
    for (k, off) in [0.0, 0.033, 0.1, -0.05, 0.2, 0.0].into_iter().enumerate() {
        let mut fr = Frames::new(shape(2048, (1.536, 2.048), off, 45.0, -130.0, 0.008), 3);
        for i in 0..60 {
            let v = fr.next(0.0);
            assert_eq!(e.update(&v, WHOLE, 2.048e6, off, 1), WHOLE, "place {k}, frame {i}");
        }
    }
}
