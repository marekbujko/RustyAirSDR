// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The CPU load of the Wide search ("Identify all signals", "Whole span")
//! on a cs8 recording, per thread. The recording is fed to a [`Wide`] in
//! real time (10 ms blocks, looped) as the engine's tap would, and the CPU
//! time of each thread of this process is read from `/proc` (Linux only).
//!
//! cargo run --release -p rusty-air-sdr-wide --example wide_load -- <file.cs8> <rate> <centre MHz> <seconds> [force mode]
//!
//! Without a mode every carrier is identified first ("Identify all
//! signals"); with one, every carrier gets that mode at once ("Whole span").

use rusty_air_sdr_core::{Complex32, ModeId};
use rusty_air_sdr_engine::{Tap, TapCtx, TapEvent, Tuning};
use rusty_air_sdr_wide::auto::AutoConfig;
use rusty_air_sdr_wide::{Wide, WideConfig};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// (thread name, CPU seconds) of each thread of this process.
fn threads() -> HashMap<String, f64> {
    let mut m = HashMap::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return m;
    };
    for t in dir.flatten() {
        let p = t.path();
        let name = std::fs::read_to_string(p.join("comm"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        let stat = std::fs::read_to_string(p.join("stat")).unwrap_or_default();
        // the fields after the ")" of the name: utime and stime are 14 and 15
        let rest = stat.rsplit_once(')').map_or("", |(_, r)| r);
        let f: Vec<&str> = rest.split_whitespace().collect();
        let ticks = |i: usize| {
            f.get(i - 3)
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        *m.entry(name).or_insert(0.0) += (ticks(14) + ticks(15)) / 100.0;
    }
    m
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 5 {
        eprintln!("usage: wide_load <file.cs8> <rate> <centre MHz> <seconds> [force mode]");
        std::process::exit(2);
    }
    let b = std::fs::read(&a[1]).expect("read");
    let fs: f64 = a[2].parse().unwrap();
    let center: f64 = a[3].parse::<f64>().unwrap() * 1e6;
    let secs: f64 = a[4].parse().unwrap();
    let force = a.get(5).cloned().unwrap_or_default();
    let x: Vec<Complex32> = b
        .chunks_exact(2)
        .map(|c| Complex32::new(c[0] as i8 as f32 / 128.0, c[1] as i8 as f32 / 128.0))
        .collect();
    let wide = Wide::spawn(WideConfig::default());
    wide.set_auto(Some(AutoConfig {
        force,
        ..AutoConfig::default()
    }));
    let mut tap = wide.tap();
    let mut ctx = TapCtx::default();
    tap.event(&TapEvent::Started, &mut ctx);
    let t = Tuning {
        mode: ModeId("dmr"),
        center,
        offset: 0.0,
        source_rate: fs,
        channel_rate: 48e3,
        dc_shift: 0.0,
    };
    let block = (fs * 0.01) as usize;
    let t0 = Instant::now();
    let mut before = threads();
    let mut pos = 0;
    let mut sent = 0u64;
    let warm = 3.0;
    let mut measuring = false;
    let mut m0 = t0;
    loop {
        let el = t0.elapsed().as_secs_f64();
        if !measuring && el >= warm {
            before = threads();
            m0 = Instant::now();
            measuring = true;
        }
        if el >= warm + secs {
            break;
        }
        if pos + block > x.len() {
            pos = 0;
        }
        tap.event(
            &TapEvent::Iq {
                samples: &x[pos..pos + block],
                tuning: &t,
            },
            &mut ctx,
        );
        pos += block;
        sent += 1;
        let due = t0 + Duration::from_secs_f64(sent as f64 * 0.01);
        if let Some(d) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(d);
        }
    }
    let after = threads();
    let wall = m0.elapsed().as_secs_f64();
    let st = wide.status();
    let mut rows: Vec<(String, f64)> = after
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                (v - before.get(k).unwrap_or(&0.0)) / wall * 100.0,
            )
        })
        .filter(|(_, p)| *p > 0.5)
        .collect();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total: f64 = rows.iter().map(|r| r.1).sum();
    println!(
        "channels {}  running {}  bank load {:.2}  dropped blocks {} of {}",
        st.bank.channels.len(),
        st.bank
            .channels
            .iter()
            .filter(|c| c.state == rusty_air_sdr_wide::bank::ChannelState::Running)
            .count(),
        st.bank.load,
        st.dropped_blocks,
        st.blocks
    );
    for (n, p) in &rows {
        println!("  {n:<24} {p:6.1} %");
    }
    println!("  {:<24} {total:6.1} % of one core", "all");
}
