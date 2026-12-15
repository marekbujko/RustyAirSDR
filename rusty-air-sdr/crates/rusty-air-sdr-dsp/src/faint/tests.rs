// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::spectrum::Spectrum;
use rusty_air_sdr_core::Complex32;
use std::f64::consts::TAU;

struct Rng(u64);
impl Rng {
    fn uni(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> Complex32 {
        let r = (-self.uni().ln()).sqrt();
        let a = TAU * self.uni();
        Complex32::new((r * a.cos()) as f32, (r * a.sin()) as f32)
    }
}

/// `seconds` of noise of power 1 at 2.4 MS/s plus a tone of `tone_db`
/// (power over the whole noise) at +300 kHz, through a 4096 bin spectrum.
fn run(seconds: f64, tone_db: Option<f64>, slope_db: f64) -> (FaintDetector, f64) {
    let fs = 2.4e6;
    let n = 4096;
    let mut rng = Rng(12345);
    let mut s = Spectrum::new(n, fs, 10.0);
    let mut d = FaintDetector::new(n, 1e9);
    let amp = tone_db.map_or(0.0, |db| 10f64.powf(db / 20.0));
    let mut ph = 0.0f64;
    let dph = TAU * 300e3 / fs;
    // a slope of the floor: noise through a one-tap filter tilts it
    let k = (10f64.powf(slope_db / 20.0) - 1.0) / (10f64.powf(slope_db / 20.0) + 1.0);
    let mut prev = Complex32::default();
    let mut buf = vec![Complex32::default(); 24_000];
    for _ in 0..(seconds * fs) as usize / buf.len() {
        for v in &mut buf {
            let w = rng.gauss();
            let t = w + prev * k as f32;
            prev = w;
            ph = (ph + dph) % TAU;
            *v = t + Complex32::new((amp * ph.cos()) as f32, (amp * ph.sin()) as f32);
        }
        s.push(&buf);
        if s.take().is_some() {
            let (p, b) = s.frame_power();
            d.add(p, b);
        }
    }
    (d, fs / n as f64)
}

#[test]
fn noise_alone_finds_nothing() {
    let (d, _) = run(3.0, None, 0.0);
    assert!(d.blocks() > 1500.0, "{}", d.blocks());
    let f = d.detect(&FaintParams::default());
    assert!(f.is_empty(), "{f:?}");
}

#[test]
fn a_tilted_floor_is_not_a_signal() {
    let (d, _) = run(3.0, None, 6.0);
    let f = d.detect(&FaintParams::default());
    assert!(f.is_empty(), "{f:?}");
}

/// A tone 40 dB under the noise of the whole span (7 dB under the noise of
/// its own bin: invisible in a frame) is found at its frequency after 3 s.
#[test]
fn finds_a_tone_far_under_the_noise() {
    let (d, bin_hz) = run(3.0, Some(-40.0), 0.0);
    let f = d.detect(&FaintParams::default());
    assert_eq!(f.len(), 1, "{f:?}");
    let centre = (f[0].lo + f[0].hi) as f64 / 2.0 - 2048.0;
    assert!((centre * bin_hz - 300e3).abs() < 3.0 * bin_hz, "{f:?}");
    assert!(f[0].is_faint() && f[0].snr_db < -5.0, "{f:?}");
}

#[test]
fn forgets_and_restarts() {
    let mut d = FaintDetector::new(256, 10.0);
    for _ in 0..100 {
        d.add(&[1.0; 256], 1);
    }
    // the average of a decaying sum holds about twice the time constant
    assert!((d.blocks() - 20.0).abs() < 2.0, "{}", d.blocks());
    d.add(&[1.0; 512], 3);
    assert_eq!(d.size(), 512);
    assert_eq!(d.blocks(), 3.0);
    d.reset();
    assert!(d.average().is_empty());
}
