// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! `UsbTransfer::frequency_moves`: until then the samples are good ones of the old frequency.

use crate::fake::{FakeChip, FakeRtl};
use crate::rtl::RtlSdr;

fn dongle(chip: FakeChip, v4: bool) -> RtlSdr<FakeRtl> {
    let mut f = FakeRtl::new(chip);
    if v4 {
        f.vendor = "RTLSDRBlog";
        f.product = "Blog V4";
    }
    RtlSdr::open(f).ok().unwrap()
}

/// The transfers of a tune from `a` to `b` before and after the frequency moves.
fn split(d: &mut RtlSdr<FakeRtl>, a: u32, b: u32) -> (u32, u32) {
    assert_eq!(d.set_center_freq(a), 0);
    let t0 = d.transport().transfers;
    d.transport().moved_at = None;
    assert_eq!(d.set_center_freq(b), 0);
    let f = d.transport();
    let at = f.moved_at.expect("told");
    (at - t0, f.transfers - at)
}

#[test]
fn the_frequency_moves_late_in_a_small_tune() {
    for (chip, v4) in [(FakeChip::R820T, false), (FakeChip::R828D, false), (FakeChip::R828D, true)] {
        let mut d = dongle(chip, v4);
        let (before, after) = split(&mut d, 446_000_000, 446_300_000);
        assert!(before >= 12 && after <= 12, "{chip:?} {v4}: {before} transfers, then {after}");
        // another input filter: earlier
        let (before, _) = split(&mut d, 446_000_000, 100_000_000);
        assert!(before <= 4, "{chip:?} {v4}: {before}");
    }
    // the HF input of a V4 goes around the filter, which each tune puts back for a moment
    let (before, _) = split(&mut dongle(FakeChip::R828D, true), 7_000_000, 7_100_000);
    assert!(before <= 4, "{before}");
}

#[test]
fn it_is_told_before_the_other_ways_to_tune() {
    let (before, _) = split(&mut dongle(FakeChip::E4000, false), 446_000_000, 446_300_000);
    assert_eq!(before, 0);
    // direct sampling
    let (before, _) = split(&mut dongle(FakeChip::R820T, false), 7_000_000, 7_100_000);
    assert_eq!(before, 0);
    let mut d = dongle(FakeChip::R820T, false);
    d.transport().moved_at = None;
    d.set_direct_sampling(2);
    assert!(d.transport().moved_at.is_some());
}
