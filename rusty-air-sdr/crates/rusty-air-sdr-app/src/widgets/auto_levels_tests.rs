// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;

/// Levels that have followed a steady floor of -100 and a peak of -50 dB.
fn steady() -> AutoLevels {
    let mut l = AutoLevels::default();
    for _ in 0..200 {
        l.update(-100.0, -50.0, 1);
    }
    assert_eq!(l.shown(), Some((-100.0, -50.0)));
    l
}

/// Frames until the floor (0) or the peak (1) is within 1 dB of `want`.
fn frames_to(l: &mut AutoLevels, frame: impl Fn(usize) -> (f32, f32), want: f32, which: usize) -> usize {
    (1..1000)
        .find(|&i| {
            let (f, p) = frame(i);
            l.update(f, p, 1);
            let s = l.shown().unwrap();
            ([s.0, s.1][which] - want).abs() <= 1.0
        })
        .unwrap()
}

#[test]
fn ranges_of_a_floor_and_a_peak() {
    let ((a, b), (c, d)) = auto_ranges(-90.0, -85.0, &WfLook::default());
    assert_eq!((a, b), (-100.0, -60.0));
    assert_eq!((c, d), (-93.0, -53.0));
    let look = WfLook { span_db: 15.0, below_db: 1.0, ..WfLook::default() };
    assert_eq!(auto_ranges(-90.0, -85.0, &look).1, (-91.0, -76.0));
    // the noise floor lowered 10 dB: the floor is under both bottoms
    let hidden = WfLook { below_db: -7.0, ..WfLook::default() };
    let ((a, _), (c, _)) = auto_ranges(-90.0, -85.0, &hidden);
    assert_eq!((a, c), (-90.0, -83.0));
    // lifted 10 dB: 20 dB of room under it in the spectrum
    let lifted = WfLook { below_db: 13.0, ..WfLook::default() };
    assert_eq!(auto_ranges(-90.0, -85.0, &lifted).0, (-110.0, -70.0));
}

#[test]
fn noise_fading_and_a_click_do_not_move_the_scale() {
    let mut l = steady();
    for i in 0..600 {
        let t = i as f32 / 30.0;
        // the noise moves 0.6 dB, the signal 5 dB; a click of 20 dB falls 3 dB a frame
        let click = if (300..308).contains(&i) { 20.0 - 3.0 * (i - 300) as f32 } else { 0.0 };
        let floor = -100.0 + 0.6 * (t * 40.0).sin() + click;
        l.update(floor, (-50.0 + 5.0 * (t * 3.0).sin()).max(floor + 47.0), 1);
        assert_eq!(l.shown(), Some((-100.0, -50.0)), "frame {i}");
    }
}

#[test]
fn a_gain_step_is_followed_at_once() {
    // up and down 20 dB, as the engine's average of frames shows it
    for db in [20.0f32, -20.0] {
        let mut l = steady();
        let gain = |i: usize| 10.0 * (10f32.powf(db / 10.0) + (1.0 - 10f32.powf(db / 10.0)) * 0.5f32.powi(i as i32)).log10();
        let n = frames_to(&mut l, |i| (-100.0 + gain(i), -50.0 + gain(i)), -100.0 + db, 0);
        assert!(n <= 12, "{db}: {n} frames");
        assert!((l.shown().unwrap().1 - (-50.0 + db)).abs() < 2.0, "the top goes with it");
    }
    // a step of 2 dB: in half a second or so
    let mut l = steady();
    assert!(frames_to(&mut l, |_| (-98.0, -48.0), -98.0, 0) <= 20);
}

#[test]
fn a_retune_is_followed_at_once() {
    let mut l = steady();
    l.new_band();
    l.update(-80.0, -30.0, 1);
    assert_eq!(l.shown(), Some((-80.0, -30.0)));
    // the same levels on the new band: nothing moves (a drag of the scale)
    let mut l = steady();
    for i in 0..60 {
        l.new_band();
        l.update(-100.4 + 0.02 * i as f32, -47.0, 1);
        assert_eq!(l.shown(), Some((-100.0, -50.0)));
    }
    // a first frame that was too low is put right when the first ones are over
    let mut l = AutoLevels::default();
    l.update(-100.9, -56.0, 1);
    for _ in 0..40 {
        l.update(-100.0, -50.0, 1);
    }
    let (f, p) = l.shown().unwrap();
    assert!((f + 100.0).abs() < 0.3 && p == -50.0, "{f} {p}");
}

#[test]
fn a_drag_does_not_move_the_scale_unless_the_noise_changed_a_lot() {
    // each frame is the first one of a new centre: 2.5 dB lower or higher than the average of many
    for off in [-2.5f32, 3.5] {
        let mut l = steady();
        for i in 0..90 {
            if i % 3 == 0 {
                l.dragged();
            }
            l.update(-100.0 + off + if i % 2 == 0 { 0.7 } else { -0.7 }, -50.0, 1);
            assert_eq!(l.shown(), Some((-100.0, -50.0)), "{off}: frame {i}");
        }
        // the finger rests, and the frames are averages again
        for i in 0..60 {
            l.update(-100.0, -50.0, 1);
            assert_eq!(l.shown(), Some((-100.0, -50.0)), "{off}: at rest, frame {i}");
        }
    }
    // the noise at the end of the drag is another one: the scale goes there without a jump
    let mut l = steady();
    l.dragged();
    let mut last = -100.0;
    for i in 0..60 {
        l.update(-96.0, -50.0, 1);
        let f = l.shown().unwrap().0;
        assert!((0.0..1.0).contains(&(f - last)), "frame {i}: {last} to {f}");
        last = f;
    }
    assert!((last + 96.0).abs() < 0.3, "{last}");
    // a band with much more noise is followed under the finger
    let mut l = steady();
    for _ in 0..5 {
        l.dragged();
        l.update(-85.0, -40.0, 1);
    }
    assert_eq!(l.shown(), Some((-85.0, -40.0)));
}

#[test]
fn a_signal_is_not_cut_and_a_pause_keeps_the_scale() {
    // a stronger signal: over the top (10 dB over the old peak) for a frame or two only
    let mut l = steady();
    assert!(frames_to(&mut l, |_| (-100.0, -20.0), -20.0, 1) <= 3);
    // pulses in one frame of ten: the second one is not cut
    let mut l = steady();
    let pulse = |i: usize| (-100.0, if i.is_multiple_of(10) { -20.0 } else if i % 10 == 1 && i > 1 { -23.0 } else { -50.0 });
    assert!(frames_to(&mut l, pulse, -20.0, 1) <= 21);
    // a pause of a second and a half: the scale stays; the signal is gone: it comes down
    let mut l = steady();
    for _ in 0..45 {
        l.update(-100.0, -80.0, 1);
        assert_eq!(l.shown(), Some((-100.0, -50.0)));
    }
    let n = frames_to(&mut l, |_| (-100.0, -80.0), -80.0, 1);
    assert!(n <= 75, "{n}");
}

#[test]
fn a_slow_screen_follows_in_the_same_time() {
    // five frames a second: a step in two of them
    let mut l = steady();
    l.update(-80.0, -30.0, 6);
    assert_eq!(l.shown(), Some((-100.0, -50.0)));
    l.update(-80.0, -30.0, 6);
    assert_eq!(l.shown(), Some((-80.0, -30.0)));
}

#[test]
fn a_wandering_peak_is_not_cut_and_seldom_moves_the_top() {
    // broadcast FM: the peak wanders 7 dB in ten seconds and 4.3 dB in half a second
    for phase in 0..12 {
        let mut l = AutoLevels::default();
        let (mut moves, mut cut, mut longest) = (0, 0, 0);
        let mut seed = 0x5eedu32 + phase;
        let mut top = None;
        for i in 0..30 * 40 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let t = i as f32 / 30.0 + phase as f32;
            let peak = -40.0 + 1.35 * (t * 0.63).sin() + 1.75 * (t * std::f32::consts::TAU).sin() + 0.8 * ((seed >> 16) as f32 / 65536.0 - 0.5);
            l.update(-100.0, peak, 1);
            let p = l.shown().unwrap().1;
            cut = if peak > p + HEADROOM_DB { cut + 1 } else { 0 };
            longest = longest.max(cut);
            if i >= 30 {
                moves += usize::from(top.is_some_and(|t: f32| (t - p).abs() > 0.1));
                top = Some(p);
            }
        }
        assert!(moves <= 4 && longest <= 2, "phase {phase}: {moves} moves, cut {longest} frames");
    }
}
