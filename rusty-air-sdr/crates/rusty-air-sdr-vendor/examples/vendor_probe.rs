// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Receive-only check of the radios of this crate: lists them, opens the
//! first (or the one named), reads for a few seconds and prints the sample
//! count and level. Never transmits; switches no preamp.
//!
//!   cargo run -p rusty-air-sdr-vendor --example vendor_probe -- [driver] [freq MHz] [rate MS/s]

use rusty_air_sdr_core::Complex32;
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let radios = rusty_air_sdr_vendor::list();
    for r in &radios {
        println!("found: {} [{} {}]", r.name, r.driver, r.args);
    }
    let driver = a
        .first()
        .cloned()
        .or_else(|| radios.first().map(|r| r.driver.to_owned()));
    let Some(driver) = driver else {
        println!("no radio found");
        return;
    };
    let freq: f64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(7.1);
    let rate: f64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.25);
    let mut s = match rusty_air_sdr_vendor::open(&driver, "", rate * 1e6) {
        Ok(s) => s,
        Err(e) => {
            println!("open failed: {e}");
            return;
        }
    };
    if let Err(e) = s.set_center_frequency(freq * 1e6) {
        println!("tune failed: {e}");
    }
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
