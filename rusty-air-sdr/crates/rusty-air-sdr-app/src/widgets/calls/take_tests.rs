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

/// P25 phase 2 tells the grant of a call on another channel again after each retune or start: that is one call, and
/// its length is not known here.
#[test]
fn a_call_on_another_channel_goes_on_after_a_retune_or_a_start() {
    let mode = Some(ModeId("p25_phase_2"));
    let grant = |s: u64, src: u32| {
        let mut d = Decode::new(ModeId("p25_phase_2"), "grant").field("type", "grant").field("group", true);
        d.time = std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + s);
        d.field("tg", 100).field("src", src).field("channel", "1-20").field("freq_hz", 851_000_000)
    };
    let mut p = CallsPanel::default();
    p.take(&[grant(0, 7)], true, mode, 850e6);
    p.tick(std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_020));
    p.take(&[grant(20, 7)], true, mode, 850.1e6);
    p.take(&[], false, mode, 850.1e6);
    p.take(&[grant(30, 7)], true, mode, 850.1e6);
    assert_eq!(p.len(), 1, "{:?}", rows(&p));
    let c = p.calls().next().unwrap();
    assert_eq!((c.active, super::ui::length_of(c).as_str()), (true, "-"));
    // another caller, and the same one much later, are other calls
    p.take(&[grant(31, 8)], true, mode, 850.1e6);
    p.take(&[grant(200, 7)], true, mode, 850.2e6);
    assert_eq!(p.len(), 3, "{:?}", rows(&p));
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

/// A step of 100 Hz ends a D-STAR call and joins the rest of it late, without the header that has the names.
#[test]
fn a_call_that_the_fine_tuning_cuts_keeps_its_names() {
    let mode = Some(ModeId("d_star"));
    let late = || Decode::new(ModeId("d_star"), "starts").field("my", "?").field("ur", "?").field("voice", "on").field("late_entry", "true");
    let call = |my: &str| Decode::new(ModeId("d_star"), "call").field("my", my).field("ur", "CQCQCQ");
    let end = |d: Decode| d.field("voice_frames", 50).field("duration_s", "1.00");
    let names = |p: &CallsPanel| p.calls().map(|c| c.from.clone()).collect::<Vec<_>>();
    let cut = |step: f64| {
        let mut p = CallsPanel::default();
        p.take(&[call("LY1TST").field("voice", "on")], true, mode, 145.6e6);
        p.take(&[end(call("LY1TST"))], true, mode, 145.6e6 + step);
        p.take(&[late()], true, mode, 145.6e6 + step);
        p
    };
    let mut p = cut(100.0);
    assert_eq!(names(&p), ["LY1TST", "LY1TST"]);
    assert_eq!(p.calls().last().unwrap().to, "CQCQCQ");
    // its end has no names either, and the next call that is joined late is another one
    p.take(&[end(Decode::new(ModeId("d_star"), "?"))], true, mode, 145.6e6 + 100.0);
    assert_eq!((p.len(), p.calls().last().unwrap().end), (2, End::Done));
    // names that come later are right
    let mut p = cut(100.0);
    p.take(&[end(call("N0CALL"))], true, mode, 145.6e6 + 100.0);
    assert_eq!(names(&p), ["LY1TST", "N0CALL"]);
    // the next channel, and a call without a step of the dial
    assert_eq!(names(&cut(12_500.0)), ["LY1TST", ""]);
    assert_eq!(names(&cut(0.0)), ["LY1TST", ""]);
}
