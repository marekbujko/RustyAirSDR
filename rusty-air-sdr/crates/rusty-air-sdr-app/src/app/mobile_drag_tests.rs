// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A finger that drags the picture through the bands: it moves as if there were no radio to tune.

use super::*;
use std::time::{Duration, Instant};

fn radio(zoom: f32, pan: f64) -> Rig {
    let mut r = Rig::new();
    r.app.s.source.kind = SourceType::RtlUsb;
    (r.app.s.zoom, r.app.view_pan) = (zoom, pan);
    r.run(vec![]);
    r.run(vec![]);
    r
}

#[test]
fn the_picture_is_under_the_finger_in_the_same_frame() {
    // the whole band, and a view at its edge: the radio moves; a view in the middle: only the view moves
    for (zoom, pan) in [(1.0, 0.0), (8.0, 1.05e6), (8.0, 0.0)] {
        let mut r = radio(zoom, pan);
        let mut a = r.in_waterfall(r.view().center) + vec2(60.0, 0.0);
        r.finger(TouchPhase::Start, a);
        a.x -= 20.0;
        r.finger(TouchPhase::Move, a);
        let (f, x) = (r.view().center, r.x(r.view().center));
        for k in 1..=6 {
            let dx = -12.0 * k as f32;
            r.finger(TouchPhase::Move, a + vec2(dx, 0.0));
            assert!((r.x(f) - x - dx).abs() < 0.5, "zoom {zoom}: {dx} points, the picture {}", r.x(f) - x);
        }
    }
}

#[test]
fn the_engine_is_asked_for_a_finer_part_of_the_same_size_all_the_way() {
    for (zoom, pan) in [(1.0, 0.0), (8.0, 1.05e6)] {
        let mut r = radio(zoom, pan);
        let a = r.in_waterfall(r.view().center) + vec2(100.0, 0.0);
        r.finger(TouchPhase::Start, a);
        for k in 1..=20 {
            // the samples stay at 100 MHz: the screen reaches far over the edge of them
            r.finger(TouchPhase::Move, a - vec2(10.0 * k as f32, 0.0));
            match r.app.spectrum_view {
                None => assert_eq!(zoom, 1.0),
                Some((lo, hi)) => {
                    assert!(zoom > 1.0, "the whole band has no finer part");
                    assert!(lo >= 0.0 && hi <= 1.0 + 1e-9 && (hi - lo - 0.125).abs() < 1e-9, "{lo}..{hi}");
                }
            }
        }
        assert!(r.app.s.center > 100.02e6);
    }
}

#[test]
fn the_new_centre_stays_on_the_screen_until_the_radio_is_there() {
    let mut r = radio(1.0, 0.0);
    let center = |r: &mut Rig| {
        r.run(vec![]);
        r.view().center
    };
    r.app.s.center = 101e6;
    assert_eq!(center(&mut r), 101e6, "not sent yet");
    // a slow radio: it is on its way for some seconds
    let ago = |s| Instant::now().checked_sub(Duration::from_secs(s));
    (r.app.sent.center, r.app.last_center_send) = (Some(101e6), ago(5));
    Arc::make_mut(&mut r.app.snap).center_done = Some(100e6);
    assert_eq!(center(&mut r), 101e6);
    // it is there: its own number of the centre is shown
    (Arc::make_mut(&mut r.app.snap).center, Arc::make_mut(&mut r.app.snap).center_done) = (100.9999e6, Some(101e6));
    assert_eq!(center(&mut r), 100.9999e6);
    // it refused: back to the samples at once
    Arc::make_mut(&mut r.app.snap).center = 100e6;
    assert_eq!(center(&mut r), 100e6);
    // no answer at all
    Arc::make_mut(&mut r.app.snap).center_done = None;
    assert_eq!(center(&mut r), 101e6);
    if let Some(t) = ago(20) {
        r.app.last_center_send = Some(t);
        assert_eq!(center(&mut r), 100e6);
    }
}
