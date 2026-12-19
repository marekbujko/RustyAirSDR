// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::draw::clamp_view;
use super::*;
use rusty_air_sdr_core::ModeId;
use std::sync::Arc;

fn panel() -> PanoPanel {
    PanoPanel::new(Sh::default())
}

#[test]
fn automatic_resolution_follows_the_range() {
    // a 3 MHz range gets bins under 1 kHz, a whole span coarse ones
    assert!(auto_res_khz(0.0, 3e6) < 1.0);
    assert_eq!(auto_res_khz(0.0, 100e3), 0.5);
    assert_eq!(auto_res_khz(0.0, 6e9), 500.0);
    assert_eq!(auto_res_khz(25.0, 3e6), 25.0, "a picked resolution stays");
}

#[test]
fn the_start_carries_the_options() {
    let mut p = panel();
    p.saved.bands = "430-433".into();
    p.saved.keep_pct = 60.0;
    p.saved.random = false;
    p.saved.settle_ms = 20.0;
    let s = p.start_of(Some(&SourceKind::RtlUsb { index: 0 }), ModeId("nfm"), false);
    assert_eq!(s.profile.bands, "430-433");
    assert!(s.profile.step_khz < 1.0, "fine bins on a small range: {}", s.profile.step_khz);
    assert_eq!(s.keep_frac, Some(0.6));
    assert!(!s.shuffle);
    assert_eq!(s.settle_s, Some(0.02));
    assert!(!s.auto_params && s.speed == ScanSpeed::Fast);
    assert!(!s.park.identify && !s.park.record, "the panorama never parks");
    p.saved.keep_pct = 0.0;
    p.saved.dwell_ms = 10.0;
    let s = p.start_of(None, ModeId("nfm"), false);
    assert_eq!(s.keep_frac, None, "0: the radio's own part");
    assert!(s.speed == ScanSpeed::Normal && s.profile.dwell_ms == 10.0);
    assert!(Saved::default().random, "random order by default");
}

#[test]
fn the_view_stays_inside_the_range() {
    let full = (430.0, 440.0);
    assert_eq!(clamp_view(425.0, 428.0, full, 0.01), (430.0, 433.0));
    assert_eq!(clamp_view(420.0, 450.0, full, 0.01), full);
    let (a, b) = clamp_view(435.0, 435.0, full, 0.01);
    assert!((b - a - 0.01).abs() < 1e-9 && a >= 430.0);
}

fn traces(seq: u64, live: f32) -> Arc<Traces> {
    let n = 1000;
    let mut cur = vec![live; n];
    cur[10] = NO_DB;
    Arc::new(Traces {
        start_hz: 430e6,
        bin_hz: 10e3,
        seq,
        cur: cur.clone(),
        avg: cur.clone(),
        max: cur,
        min: vec![NO_DB; n],
        floor: vec![NO_DB; n],
        coverage: vec![1.0; n],
        mask: vec![false; n],
    })
}

#[test]
fn waterfall_lines_come_at_the_line_time_and_only_with_news() {
    let mut p = panel();
    p.saved.line_s = 0.05;
    p.snap.running = true;
    p.snap.traces = Some(traces(1, -90.0));
    p.feed_waterfall(1000.0);
    assert_eq!(p.times.len(), 1, "the first line at once");
    p.feed_waterfall(1000.1);
    assert_eq!(p.times.len(), 1, "too soon");
    std::thread::sleep(Duration::from_millis(60));
    p.feed_waterfall(1000.2);
    assert_eq!(p.times.len(), 1, "nothing new measured: no line");
    p.snap.traces = Some(traces(2, -80.0));
    p.feed_waterfall(1000.3);
    assert_eq!(p.times.len(), 2);
    assert_eq!(p.times.front(), Some(&1000.3), "newest first");
    assert_eq!(p.wf.width(), 1000, "one column per bin");
    // stopped: the waterfall stays as it is
    p.snap.running = false;
    p.snap.traces = Some(traces(3, -70.0));
    std::thread::sleep(Duration::from_millis(60));
    p.feed_waterfall(1000.4);
    assert_eq!(p.times.len(), 2);
    // another range: a new waterfall
    p.snap.running = true;
    let mut t = (*traces(4, -70.0)).clone();
    t.start_hz = 100e6;
    p.snap.traces = Some(Arc::new(t));
    p.feed_waterfall(1000.5);
    assert_eq!(p.times.len(), 1);
}

#[test]
fn the_sweep_and_the_panorama_do_not_run_together() {
    use crate::panels::scan::harness::{Rig, harness};
    use egui_kittest::kittest::Queryable;
    let sh = Sh::default();
    sh.get().sweeping = true;
    let mut h = harness(Rig::new(Box::new(PanoPanel::new(sh.clone()))));
    h.run();
    h.get_by_label("Start panorama").click();
    h.run();
    assert!(h.query_by_label_contains("Sweep tab is scanning").is_some());
    assert!(!sh.get().panorama);
    // the Sweep gone, the panorama starts the receiver and waits for it
    sh.get().sweeping = false;
    h.get_by_label("Start panorama").click();
    h.run();
    assert!(sh.get().panorama);
    assert!(h.state().req.start || h.query_by_label("Stop").is_some());
}
