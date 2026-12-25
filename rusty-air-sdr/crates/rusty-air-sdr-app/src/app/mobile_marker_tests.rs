// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The channel marker under a finger, and the picture while the radio goes to another centre.

use super::*;
use crate::app::plot_touch::marker::{GRAB_X, Grab};
use rusty_air_sdr_engine::SpectrumAt;

/// `mode` on the channel `offset`, with the view 600 kHz wide.
fn rig(mode: &'static str, offset: f64) -> Rig {
    let mut r = Rig::new();
    r.app.s.mode = ModeId(mode);
    Arc::make_mut(&mut r.app.snap).mode = Some(ModeId(mode));
    (r.app.s.zoom, r.app.s.offset, r.app.s.tune_step) = (4.0, offset, 5_000.0);
    r.run(vec![]);
    r.run(vec![]);
    r
}

fn hz(r: &Rig, points: f32) -> f64 {
    let (v, x) = (r.view(), r.app.geom.x);
    f64::from(points) * v.rate / f64::from(x.1 - x.0)
}

#[test]
fn a_drag_of_the_marker_tunes_and_the_view_stays() {
    // narrow, wide (the band of ADS-B is wider than the view), and a sideband: its line is the dial
    for mode in ["nfm", "adsb", "usb"] {
        for on_spectrum in [false, true] {
            let mut r = rig(mode, 20_000.0);
            let view = r.view();
            let mut a = r.in_waterfall(100.02e6);
            if on_spectrum {
                a.y = r.app.geom.spectrum.unwrap().center().y;
            }
            // taken beside the line: the channel does not jump to the finger
            let a = a + vec2(15.0, 0.0);
            r.drag(a, a + vec2(80.0, 30.0));
            let want = 20_000.0 + hz(&r, 80.0);
            assert!((r.app.s.offset - want).abs() <= 2_600.0, "{mode}: {} for {want}", r.app.s.offset);
            assert_eq!(r.app.s.offset % 5_000.0, 0.0, "{mode}: on the tuning step");
            assert_eq!((r.view(), r.app.s.center), (view, 100e6), "{mode}");
            assert_eq!(r.app.mobile.grab, Grab::None, "{mode}: let go");
        }
    }
}

#[test]
fn slow_moves_under_a_step_add_up() {
    let mut r = rig("nfm", 0.0);
    r.app.s.tune_step = 25_000.0;
    let a = r.in_waterfall(100e6);
    r.finger(TouchPhase::Start, a);
    assert_eq!(r.app.mobile.grab, Grab::Marker(0.0), "shown as held at once");
    for k in 1..=60 {
        r.finger(TouchPhase::Move, a + vec2(k as f32, 0.0));
    }
    // the way before egui calls it a drag counts too: the channel is under the finger
    assert!((r.app.s.offset - hz(&r, 60.0)).abs() <= 12_500.0, "{} for {}", r.app.s.offset, hz(&r, 60.0));
    r.finger(TouchPhase::End, a + vec2(60.0, 0.0));
}

#[test]
fn a_drag_beside_the_marker_moves_the_view() {
    for mode in ["nfm", "adsb"] {
        for side in [-1.0, 1.0] {
            let mut r = rig(mode, 0.0);
            let before = r.view().center;
            let a = r.in_waterfall(100e6) + vec2(side * (GRAB_X + 2.0), 0.0);
            r.drag(a, a + vec2(-60.0, 0.0));
            assert_eq!(r.app.s.offset, 0.0, "{mode}");
            assert!((r.view().center - before - hz(&r, 60.0)).abs() < 5e3, "{mode}: {}", r.view().center - before);
        }
    }
}

#[test]
fn what_the_finger_has_is_decided_when_it_comes_down() {
    // the view goes past the finger's own line: it still has the view
    let mut r = rig("nfm", 0.0);
    let a = r.in_waterfall(100e6) + vec2(60.0, 0.0);
    r.finger(TouchPhase::Start, a);
    for x in [40.0, 0.0, -60.0, -80.0] {
        r.finger(TouchPhase::Move, a + vec2(x - 60.0, 0.0));
    }
    r.finger(TouchPhase::End, a);
    assert_eq!(r.app.s.offset, 0.0);
}

#[test]
fn a_second_finger_lets_the_marker_go() {
    let mut r = rig("nfm", 0.0);
    let a = r.in_waterfall(100e6);
    r.finger(TouchPhase::Start, a);
    r.finger(TouchPhase::Move, a + vec2(20.0, 0.0));
    let had = r.app.s.offset;
    assert!(had > 0.0);
    r.run(vec![Rig::touch(2, TouchPhase::Start, a + vec2(100.0, 0.0))]);
    for k in 1..=4 {
        let d = 10.0 * k as f32;
        r.run(vec![Rig::touch(2, TouchPhase::Move, a + vec2(100.0 + d, 0.0))]);
    }
    assert!(r.app.s.zoom > 4.2, "a pinch: {}", r.app.s.zoom);
    r.run(vec![Rig::touch(2, TouchPhase::End, a + vec2(140.0, 0.0))]);
    // the first finger goes on alone: not on the marker any more
    r.finger(TouchPhase::Move, a + vec2(50.0, 0.0));
    r.finger(TouchPhase::Move, a + vec2(70.0, 0.0));
    r.finger(TouchPhase::End, a + vec2(70.0, 0.0));
    assert_eq!(r.app.s.offset, had);
    // the next touch takes it again
    r.run(vec![]);
    let b = r.in_waterfall(100e6 + had);
    r.drag(b, b + vec2(30.0, 0.0));
    assert!(r.app.s.offset > had);
}

#[test]
fn the_marker_stays_on_the_screen() {
    let mut r = rig("nfm", 0.0);
    let (a, view) = (r.in_waterfall(100e6), r.view());
    r.drag(a, pos2(PHONE.x - 2.0, a.y) + vec2(300.0, 0.0));
    let f = 100e6 + r.app.s.offset;
    assert_eq!(r.view(), view);
    assert!(f <= view.hi() && f > view.hi() - 10e3, "{f} in {view:?}");
}

#[test]
fn past_the_edge_of_the_band_the_channel_stays_in_it() {
    // the band's edge itself is out of it for the engine
    for side in [-1.0, 1.0] {
        let mut r = rig("nfm", 0.0);
        r.app.s.zoom = 1.0;
        r.run(vec![]);
        r.run(vec![]);
        let a = r.in_waterfall(100e6);
        r.drag(a, a + vec2(side * 600.0, 0.0));
        assert_eq!(r.app.s.offset, f64::from(side) * 1_195_000.0);
        assert_eq!(r.app.s.center, 100e6);
    }
}

#[test]
fn a_wide_step_is_finer_in_a_narrow_view() {
    // ADS-B steps 100 kHz, FM broadcast 10 kHz: more than the view here
    for (mode, step, zoom) in [("adsb", 100_000.0, 16.0), ("fm", 10_000.0, 256.0)] {
        let mut r = rig(mode, 0.0);
        (r.app.s.tune_step, r.app.s.zoom) = (step, zoom);
        r.run(vec![]);
        r.run(vec![]);
        let a = r.in_waterfall(100e6);
        r.finger(TouchPhase::Start, a);
        for k in 1..=100 {
            r.finger(TouchPhase::Move, a + vec2(k as f32, 0.0));
        }
        r.finger(TouchPhase::End, a + vec2(100.0, 0.0));
        let (got, want) = (r.app.s.offset, hz(&r, 100.0));
        assert!((got - want).abs() <= hz(&r, 10.5), "{mode}: {got} for {want}");
        // a round part of the step
        assert_eq!(got % (step / 100.0), 0.0, "{mode}: {got}");
        // a tap is on the step
        r.tap(r.in_waterfall(100e6 + got) + vec2(-40.0, 0.0));
        assert_eq!(r.app.s.offset % step, 0.0, "{mode}: {}", r.app.s.offset);
    }
}

#[test]
fn the_frequency_on_the_screen_does_not_jump_during_a_tune() {
    let mut r = rig("nfm", 20_000.0);
    r.app.s.source.kind = SourceType::RtlUsb;
    // the user moved the centre and kept the channel; the radio is still on its way
    (r.app.s.center, r.app.s.offset) = (100.01e6, 10_000.0);
    assert_eq!(r.app.snap.center, 100e6);
    assert_eq!((r.app.rx_hz(), r.app.readout_hz()), (100.02e6, 100.02e6));
    assert_eq!(r.app.empty_text(crate::app::Tab::Decodes, ModeId("nfm")).channel, 100.02e6);
}

#[test]
fn a_tap_a_double_tap_and_a_long_press_work_on_the_marker() {
    let mut r = rig("nfm", 0.0);
    let a = r.in_waterfall(100e6) + vec2(10.0, 0.0);
    r.tap(a);
    // the channel is under the finger, as after a tap elsewhere
    assert!((r.app.s.offset - hz(&r, 10.0)).abs() <= 2_600.0, "{}", r.app.s.offset);
    r.tap(a);
    r.run(vec![]);
    assert_eq!(r.app.s.zoom, 1.0, "a double tap: the whole band");

    let mut r = rig("nfm", 0.0);
    let a = r.in_waterfall(100e6);
    r.finger(TouchPhase::Start, a);
    for _ in 0..20 {
        r.run(vec![]);
    }
    assert!(r.app.menu_freq.is_some(), "the menu");
    r.finger(TouchPhase::End, a);
    assert_eq!(r.app.s.offset, 0.0);
}

#[test]
fn the_pick_tool_does_not_take_the_marker() {
    let mut r = rig("nfm", 0.0);
    r.app.identify_tool = true;
    let a = r.in_waterfall(100e6);
    r.drag(a, a + vec2(80.0, 0.0));
    assert_eq!(r.app.s.offset, 0.0);
}

/// The column of the newest row with the highest level, as a frequency of the band that the row is drawn in.
fn newest_peak(r: &Rig) -> f64 {
    let row = r.app.waterfall.history(1).next().unwrap();
    let k = (0..row.len()).max_by(|&a, &b| row[a].total_cmp(&row[b])).unwrap();
    r.app.picture().0.bin_freq(k, row.len())
}

/// A frame made at `at` with a carrier on 100.3 MHz, in a snapshot whose radio is at `center`.
fn frame(r: &mut Rig, at: f64, center: f64) {
    let s = Arc::make_mut(&mut r.app.snap);
    s.spectrum = vec![-95.0; 4096];
    s.spectrum[((100.3e6 - at + 1.2e6) / 2.4e6 * 4096.0) as usize] = -30.0;
    (s.center, s.spectrum_at) = (center, Some(SpectrumAt { center: at, dc_shift: 0.0 }));
}

#[test]
fn a_frame_from_before_a_retune_is_drawn_where_it_was_made() {
    let mut r = Rig::new();
    r.app.s.waterfall.smooth_s = 1.0;
    let near = |f: f64| (f - 100.3e6).abs() < 1_200.0;
    frame(&mut r, 100e6, 100e6);
    r.run(vec![]);
    assert!(near(newest_peak(&r)), "{}", newest_peak(&r));
    // the radio is at 100.5 MHz already, the picture is still the one of 100 MHz
    frame(&mut r, 100e6, 100.5e6);
    r.run(vec![]);
    assert!(near(newest_peak(&r)), "{}", newest_peak(&r));
    // then one of the new centre: every row has the carrier in the same column
    frame(&mut r, 100.5e6, 100.5e6);
    r.run(vec![]);
    let rows: Vec<Vec<f32>> = r.app.waterfall.history(3).map(<[f32]>::to_vec).collect();
    let peaks: Vec<Vec<usize>> = rows.iter().map(|row| (0..row.len()).filter(|&i| row[i] > -60.0).collect()).collect();
    assert!(near(newest_peak(&r)));
    assert!(peaks.iter().all(|p| p.len() == 1 && p[0].abs_diff(peaks[0][0]) <= 1), "one carrier, no ghost of the average: {peaks:?}");
}

#[test]
fn slow_rows_come_while_the_radio_moves_on_each_frame() {
    let mut r = Rig::new();
    // 5 rows a second of 30 frames: a row for every 6 frames
    r.app.s.waterfall.row_rate = 5.0;
    let filled = |r: &Rig| r.app.waterfall.history(100).filter(|row| row.iter().any(|v| *v > -60.0)).count();
    let before = filled(&r);
    for k in 0..60 {
        let c = 100e6 + 7_000.0 * f64::from(k);
        frame(&mut r, c, c);
        r.run(vec![]);
    }
    assert!(filled(&r) - before >= 8, "{} rows", filled(&r) - before);
    let row = r.app.waterfall.history(1).next().unwrap();
    assert!(row.iter().filter(|v| **v > -60.0).count() <= 2, "the frames of a row are lined up");
}
