// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The channel at the edge of the band (central/kept.rs), and a radio that does not go where it is asked to.

use super::*;

/// The whole band (or a zoomed view) of a radio, with the channel at `offset`.
fn radio(mode: &'static str, zoom: f32, offset: f64) -> Rig {
    let mut r = Rig::new();
    r.app.s.source.kind = SourceType::RtlUsb;
    r.app.s.mode = ModeId(mode);
    Arc::make_mut(&mut r.app.snap).mode = Some(ModeId(mode));
    (r.app.s.zoom, r.app.view_pan, r.app.s.offset, r.app.s.tune_step) = (zoom, 0.0, offset, 10_000.0);
    r.app.followed_offset = Some(offset);
    r.run(vec![]);
    r.run(vec![]);
    r
}

fn listens(r: &Rig) -> f64 {
    r.app.s.center + r.app.s.offset
}

#[test]
fn in_a_slow_drag_the_line_at_the_edge_does_not_blink() {
    let mut r = radio("nfm", 1.0, 900e3);
    let a = r.in_waterfall(99.4e6);
    r.finger(TouchPhase::Start, a);
    let mut seen = Vec::new();
    // one point a frame, and now and then none
    for k in 1..=120 {
        r.finger(TouchPhase::Move, a + vec2((k - k / 7) as f32, 0.0));
        seen.push(r.app.geom.hint.is_some());
    }
    assert!(!seen[0] && seen[119], "it comes");
    assert_eq!(seen.windows(2).filter(|w| w[0] != w[1]).count(), 1, "once: {seen:?}");
}

#[test]
fn the_line_stays_from_one_flick_to_the_next_and_then_goes() {
    let mut r = radio("nfm", 1.0, 1_060_000.0);
    let a = r.in_waterfall(99.3e6);
    let mut seen = Vec::new();
    for _ in 0..4 {
        r.finger(TouchPhase::Start, a);
        for k in 1..=12 {
            r.finger(TouchPhase::Move, a + vec2(4.0 * k as f32, 0.0));
            seen.push(r.app.geom.hint.is_some());
        }
        r.finger(TouchPhase::End, a + vec2(48.0, 0.0));
        for _ in 0..12 {
            r.run(vec![]);
            seen.push(r.app.geom.hint.is_some());
        }
    }
    assert_eq!(seen.windows(2).filter(|w| w[0] != w[1]).count(), 1, "{seen:?}");
    for _ in 0..90 {
        r.run(vec![]);
    }
    assert!(!r.app.kept.edge && r.app.geom.hint.is_none(), "a second after the last one it is gone");
}

#[test]
fn the_line_and_the_handle_are_on_the_picture_and_not_on_the_ages() {
    for (offset, way) in [(-1_000_000.0, -1.0), (1_000_000.0, 1.0)] {
        let mut r = radio("nfm", 1.0, offset);
        let a = r.in_waterfall(100e6);
        r.finger(TouchPhase::Start, a);
        for k in 1..=20 {
            r.finger(TouchPhase::Move, a + vec2(way * 6.0 * k as f32, 0.0));
        }
        let wf = r.app.geom.waterfall.unwrap();
        let (hint, handle) = (r.app.geom.hint.expect("the line"), r.app.geom.handle.expect("the handle"));
        assert!(hint.left() >= wf.left() + 45.0 && hint.right() <= wf.right() - 45.0, "{hint:?} in {wf:?}");
        assert!(wf.contains_rect(handle), "{handle:?} in {wf:?}");
        let x = r.x(r.app.shown_channel());
        assert!((handle.left()..=handle.right()).contains(&x), "the handle is on the line of the channel");
        assert!(!hint.intersects(handle));
    }
}

#[test]
fn out_and_back_in_one_drag_is_the_same_station() {
    // not on a tuning step
    let mut r = radio("nfm", 1.0, 901_234.0);
    let f = listens(&r);
    let a = r.in_waterfall(r.view().center) - vec2(100.0, 0.0);
    r.finger(TouchPhase::Start, a);
    for turn in 0..2 {
        let mut edge = false;
        for k in (1..=40).chain((1..=39).rev()) {
            r.finger(TouchPhase::Move, a + vec2(6.0 * k as f32, 0.0));
            edge |= r.app.kept.edge;
            if !r.app.kept.edge {
                assert_eq!(listens(&r), f, "turn {turn}, move {k}");
            }
        }
        assert!(edge && !r.app.kept.edge, "turn {turn}: {edge}");
    }
    assert_eq!(listens(&r), f);
    r.finger(TouchPhase::End, a);
    // the next touch begins with the station that the edge took along
    let mut r = radio("nfm", 1.0, 1_000_000.0);
    let a = r.in_waterfall(99.4e6);
    r.drag(a, a + vec2(100.0, 0.0));
    let f = listens(&r);
    assert!(f < 100.9e6);
    r.drag(a + vec2(100.0, 0.0), a);
    assert_eq!(listens(&r), f);
}

#[test]
fn a_zoomed_drag_back_from_either_edge_recovers_the_station() {
    for sign in [-1.0, 1.0] {
        let mut r = radio("nfm", 1.25, sign * 900e3);
        let station = listens(&r);
        let start = r.in_waterfall(r.view().center);
        r.finger(TouchPhase::Start, start);
        for k in 1..=20 {
            r.finger(TouchPhase::Move, start + vec2(sign as f32 * k as f32 * 5.0, 0.0));
        }
        assert!(r.app.kept.edge);
        for k in (0..20).rev() {
            r.finger(TouchPhase::Move, start + vec2(sign as f32 * k as f32 * 5.0, 0.0));
        }
        assert_eq!(listens(&r), station);
        assert!(!r.app.kept.edge);
        r.finger(TouchPhase::End, start);
    }
}

#[test]
fn a_wide_channel_stays_whole_in_the_band() {
    for (mode, most) in [("fm", 980e3), ("adsb", 200e3)] {
        let mut r = radio(mode, 1.0, 0.0);
        let half = r.app.channel_band().1;
        let a = r.in_waterfall(99.2e6);
        r.finger(TouchPhase::Start, a);
        for k in 1..=40 {
            r.finger(TouchPhase::Move, a + vec2(6.0 * k as f32, 0.0));
            let o = r.app.s.offset;
            assert!(o <= most && o + half <= 1.2e6, "{mode}: {o}");
        }
        assert!(r.app.s.center < 99e6 && r.app.kept.edge, "{mode}");
    }
}

#[test]
fn the_step_button_at_the_edge_moves_the_radio_and_the_channel_stays_in_the_band() {
    let mut r = radio("nfm", 1.0, 1_170_000.0);
    r.app.s.tune_step = 25_000.0;
    let f = listens(&r);
    for k in 1..=5 {
        r.app.tune_steps(1);
        assert!(r.app.s.offset < 1.2e6, "{}", r.app.s.offset);
        assert!((listens(&r) - f - 25e3 * f64::from(k)).abs() <= 12_500.0);
    }
    // a step wider than the band, and no rate yet
    r.app.s.tune_step = 5e6;
    r.app.tune_steps(1);
    assert!(r.app.s.offset.abs() < 1.2e6);
    Arc::make_mut(&mut r.app.snap).sample_rate = 0.0;
    r.app.tune_steps(-1);
}

/// The answer of the engine to the pair that the app sent.
fn answer(r: &mut Rig, center: f64, offset: f64) {
    (r.app.sent.center, r.app.sent.offset) = (Some(r.app.s.center), Some(r.app.s.offset));
    let mut s = (*r.app.snap).clone();
    (s.center_done, s.center, s.offset) = (Some(r.app.s.center), center, offset);
    r.app.follow_radio(&s);
    r.app.snap = Arc::new(s);
    r.run(vec![]);
}

#[test]
fn the_app_takes_the_centre_that_the_radio_has() {
    let mut r = radio("nfm", 1.0, 200e3);
    let a = r.in_waterfall(99.6e6);
    r.drag(a, a - vec2(30.0, 0.0));
    let f = listens(&r);
    assert!(r.app.s.center > 100.1e6 && f == 100.2e6);
    // refused: the engine stays at 100 MHz, with the station
    answer(&mut r, 100e6, 200e3);
    assert_eq!((r.app.s.center, r.app.s.offset, r.view().center), (100e6, 200e3, 100e6));
    assert_eq!((r.app.sent.center, r.app.sent.offset), (Some(100e6), Some(200e3)), "nothing is asked again");
    // another centre than the asked one; the steps are still where they were
    r.drag(a, a - vec2(30.0, 0.0));
    answer(&mut r, 100.004e6, 196e3);
    assert_eq!(listens(&r), 100.2e6);
    assert_eq!((r.app.s.center + r.app.on_step(196e3, 10e3)) % 10e3, 0.0);
    // the user is on the way to another one already
    r.drag(a, a - vec2(30.0, 0.0));
    let to = r.app.s.center;
    let mut s = (*r.app.snap).clone();
    s.center_done = Some(100.004e6);
    s.center = 99e6;
    r.app.follow_radio(&s);
    assert_eq!(r.app.s.center, to);
}

#[test]
fn out_and_back_is_the_same_station_on_a_radio_that_is_a_few_hz_off() {
    let mut r = radio("nfm", 1.0, 900e3);
    let f = listens(&r);
    let a = r.in_waterfall(r.view().center) - vec2(100.0, 0.0);
    r.finger(TouchPhase::Start, a);
    let mut edge = false;
    for k in (1..=40).chain((1..=39).rev()) {
        r.finger(TouchPhase::Move, a + vec2(6.0 * k as f32, 0.0));
        edge |= r.app.kept.edge;
        if k % 5 == 0 {
            let (center, offset) = (r.app.s.center, r.app.s.offset);
            answer(&mut r, center + 2.3, offset - 2.3);
            assert_eq!(r.app.s.center, center + 2.3, "the app follows the radio");
        }
    }
    assert!(edge && !r.app.kept.edge);
    assert!((listens(&r) - f).abs() < 0.01, "{} for {f}", listens(&r));
}
