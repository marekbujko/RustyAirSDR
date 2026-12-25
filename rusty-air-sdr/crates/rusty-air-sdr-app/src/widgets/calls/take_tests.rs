// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The decodes of the frame in which the receiver stops or goes to another frequency.

use super::*;

const MODE: Option<ModeId> = Some(ModeId("dmr"));

fn dmr(src: u32) -> Decode {
    Decode::new(ModeId("dmr"), "call").field("slot", 1).field("source", src).field("destination", 9)
}

fn rows(p: &CallsPanel) -> Vec<(&str, bool, End)> {
    p.calls().map(|c| (c.from.as_str(), c.active, c.end)).collect()
}

#[test]
fn dmr_hand_tuning_keeps_the_call_until_the_engine_leaves_the_signal() {
    let mut p = CallsPanel::default();
    let on = || dmr(1).field("voice", "on");
    p.take(&[on()], true, MODE, 430e6);
    for hz in [1500.0, 2500.0] {
        p.take(&[], true, MODE, 430e6 + hz);
        assert_eq!(rows(&p), [("1", true, End::Open)], "{hz}");
    }
    p.take(&[on()], true, MODE, 430e6 + 2500.0);
    assert_eq!(p.len(), 1);
    // Relative to the start of this signal, not to the preceding step.
    p.take(&[dmr(1).field("duration_s", "2.00"), on()], true, MODE, 430e6 + 2501.0);
    assert_eq!(rows(&p), [("1", false, End::Done), ("1", true, End::Open)]);
}

#[test]
fn the_end_that_comes_with_a_retune_is_of_the_call_before() {
    let mut p = CallsPanel::default();
    p.take(&[dmr(1).field("voice", "on")], true, MODE, 430e6);
    let end = dmr(1).field("duration_s", "2.00");
    p.take(&[end, dmr(2).field("voice", "on")], true, MODE, 431e6);
    assert_eq!(rows(&p), [("1", false, End::Done), ("2", true, End::Open)]);
    // a small step of the dial, or a radio that was lost: the frequency stays, and the end ends the row
    p.take(&[dmr(2).field("duration_s", "1.00")], true, MODE, 431e6 + 100.0);
    assert_eq!(rows(&p)[1], ("2", false, End::Done));
}

#[test]
fn a_call_that_comes_late_after_a_stop_is_over() {
    let mut p = CallsPanel::default();
    p.take(&[], true, MODE, 430e6);
    p.take(&[], false, MODE, 430e6);
    p.take(&[dmr(1).field("voice", "on")], false, MODE, 430e6);
    assert_eq!(rows(&p), [("1", false, End::Open)]);
}

/// A short call of the new frequency also ends in the frame: what started before that end is of the new frequency.
#[test]
fn a_short_call_after_a_retune_leaves_the_others_on_the_air() {
    let mut p = CallsPanel::default();
    let on = |src| dmr(src).field("voice", "on");
    let other = |src: u32| Decode::new(ModeId("dmr"), "call").field("slot", 2).field("source", src).field("destination", 7);
    p.take(&[on(1)], true, MODE, 430e6);
    let ended = |src, s: &str| dmr(src).field("duration_s", s);
    p.take(&[ended(1, "2.00"), on(2), other(3).field("voice", "on"), ended(2, "0.10")], true, MODE, 431e6);
    assert_eq!(rows(&p), [("1", false, End::Done), ("2", false, End::Done), ("3", true, End::Open)]);
    // both slots end with the retune
    p.take(&[on(4), ended(4, "1.00"), other(3).field("duration_s", "2.00"), on(5)], true, MODE, 432e6);
    assert_eq!(rows(&p)[2..], [("3", false, End::Done), ("4", false, End::Done), ("5", true, End::Open)]);
}
