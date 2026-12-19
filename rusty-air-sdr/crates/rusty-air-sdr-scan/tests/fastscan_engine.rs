// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The scan tap in a real engine, on the simulated radio ("bandsim").

use rusty_air_sdr_core::{ModeId, SourceKind};
use rusty_air_sdr_engine::{Command, Engine, EngineConfig};
use rusty_air_sdr_scan::fastscan::{FastScanStart, FastScanTap, radio_for_source};
use std::time::{Duration, Instant};

#[test]
fn engine_sweep_on_the_simulated_radio() {
    let source = SourceKind::Device {
        driver: "bandsim".into(),
        args: "signals=401.0:-30/405.5:-35/409.2:-32, center=380, noise=-80".into(),
    };
    let cfg = EngineConfig {
        source: source.clone(),
        mode: ModeId("fm"),
        audio: false,
        unpaced: true,
        ..EngineConfig::default()
    };
    let engine = Engine::spawn(cfg, true);
    let (tap, h) = FastScanTap::new();
    engine.add_tap(Box::new(tap)).unwrap();
    let mut s = FastScanStart::bands("400-410", radio_for_source(&source));
    s.profile.min_dur_s = 0.0;
    s.max_passes = 2;
    // wait for the source, then start
    let t0 = Instant::now();
    while engine.snapshot().sample_rate <= 0.0 && t0.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let before = engine.snapshot().center;
    assert!(h.start(s));
    let mut snap = h.snapshot();
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(20));
        snap = h.snapshot();
        if snap.pass >= 1 && !snap.running {
            break;
        }
    }
    assert!(
        !snap.running,
        "the scan did not end: {:?} {}",
        snap.phase, snap.note
    );
    assert!(!snap.fixed_source);
    let plan = snap.plan.unwrap();
    assert!(plan.hops >= 3);
    for f in [401.0e6, 405.5e6, 409.2e6] {
        assert!(
            snap.channels
                .iter()
                .any(|c| c.reliable() && (c.hit.freq_hz - f).abs() <= plan.bin_hz),
            "{f}: {:?}",
            snap.channels
                .iter()
                .map(|c| c.hit.freq_hz)
                .collect::<Vec<_>>()
        );
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!((engine.snapshot().center - before).abs() < 1.0);
    engine.send(Command::Shutdown);
}

/// Review item: on the simulated radio, range 97-99 never listed 98.9 MHz
/// (a thin last step) and its second step was tuned to 99.7 MHz. The
/// engine tunes beside the DC spike here, which once also made a channel
/// of the DC spot.
#[test]
fn engine_sweep_of_a_short_range_finds_the_edge_signal() {
    let source = SourceKind::Device {
        driver: "bandsim".into(),
        args: "signals=97.4:-35:150/98.0:-35:150/98.9:-35:150, center=98, noise=-85".into(),
    };
    let cfg = EngineConfig {
        source: source.clone(),
        mode: ModeId("fm"),
        audio: false,
        unpaced: true,
        ..EngineConfig::default()
    };
    let engine = Engine::spawn(cfg, true);
    let (tap, h) = FastScanTap::new();
    engine.add_tap(Box::new(tap)).unwrap();
    let mut s = FastScanStart::bands("97-99", radio_for_source(&source));
    s.profile.min_dur_s = 0.0;
    s.max_passes = 3;
    let t0 = Instant::now();
    while engine.snapshot().sample_rate <= 0.0 && t0.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.start(s));
    let mut snap = h.snapshot();
    let mut centres = Vec::new();
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(2));
        snap = h.snapshot();
        if snap.running {
            centres.push(engine.snapshot().center);
        }
        if snap.pass >= 1 && !snap.running {
            break;
        }
    }
    assert!(!snap.running, "{:?} {}", snap.phase, snap.note);
    let plan = snap.plan.unwrap();
    assert!(
        centres
            .iter()
            .all(|&c| (96.9e6..=99.1e6).contains(&c) || c == 98e6),
        "{centres:?}"
    );
    let f: Vec<f64> = snap.channels.iter().map(|c| c.hit.freq_hz).collect();
    for want in [97.4e6, 98.0e6, 98.9e6] {
        assert!(
            snap.channels
                .iter()
                .any(|c| c.reliable() && (c.hit.freq_hz - want).abs() <= plan.bin_hz),
            "{want}: {f:?}"
        );
    }
    assert_eq!(
        snap.channels.iter().filter(|c| c.reliable()).count(),
        3,
        "{f:?}"
    );
    engine.send(Command::Shutdown);
}
