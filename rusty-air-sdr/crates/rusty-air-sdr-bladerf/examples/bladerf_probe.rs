// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Receive-only check of a bladeRF through libbladeRF: lists the radios,
//! opens one, reads for a few seconds and prints the sample count and level.
//! Never transmits and leaves antenna power off.
//!
//!   cargo run -p rusty-air-sdr-bladerf --example bladerf_probe -- [freq MHz] [rate MS/s] [gain dB] [port]

use rusty_air_sdr_bladerf::{BladeRfSource, Options, list};
use rusty_air_sdr_core::{Complex32, Source};
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<f64> = std::env::args()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
    let freq = a.first().copied().unwrap_or(100.0) * 1e6;
    let rate = a.get(1).copied().unwrap_or(2.4) * 1e6;
    for r in list() {
        println!("found: {} ({})", r.name, r.args);
    }
    let o = Options {
        gain_db: Some(a.get(2).copied().unwrap_or(30.0)),
        port: a.get(3).copied().unwrap_or(0.0) as usize,
        center: Some(freq),
        ..Options::default()
    };
    let mut s = match BladeRfSource::open(&o, rate) {
        Ok(s) => s,
        Err(e) => {
            println!("open failed: {e}");
            return;
        }
    };
    println!("{}", s.describe());
    for n in s.notes() {
        println!("note: {n}");
    }
    let mut buf = vec![Complex32::default(); 65536];
    let (mut total, mut power) = (0usize, 0f64);
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(3) {
        match s.read(&mut buf) {
            Ok(0) => std::thread::sleep(Duration::from_millis(5)),
            Ok(n) => {
                total += n;
                power += buf[..n]
                    .iter()
                    .map(|c| f64::from(c.norm_sqr()))
                    .sum::<f64>();
            }
            Err(e) => {
                println!("read failed: {e}");
                break;
            }
        }
    }
    let secs = t0.elapsed().as_secs_f64();
    let db = 10.0 * (power / total.max(1) as f64).max(1e-20).log10();
    println!(
        "{total} samples in {secs:.1} s ({:.3} MS/s), level {db:.1} dBFS",
        total as f64 / secs / 1e6
    );
}
