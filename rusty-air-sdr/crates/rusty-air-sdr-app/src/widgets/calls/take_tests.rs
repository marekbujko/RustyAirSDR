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
