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
    // the HF input of a V4 goes around the filter, over the whole tune; from the other input it is early
    let mut d = dongle(FakeChip::R828D, true);
    for (a, b) in [(7_000_000, 7_100_000), (3_000_000, 27_000_000), (28_800_000, 1_000_000)] {
        let (before, after) = split(&mut d, a, b);
        assert!(before >= 12 && after <= 12, "{a} to {b}: {before} transfers, then {after}");
    }
    let (before, _) = split(&mut d, 30_000_000, 28_000_000);
    assert!(before <= 4, "{before}");
}

#[test]
fn the_notch_of_a_v4_stays_until_the_frequency_moves() {
    let mut d = dongle(FakeChip::R828D, true);
    // outside the broadcast band and in it: the notch on (open drain set) and off
    for (a, b, on) in [(446_000_000, 446_300_000, 0x08), (145_000_000, 145_300_000, 0x08), (145_000_000, 100_000_000, 0x08), (100_000_000, 446_000_000, 0)] {
        split(&mut d, a, b);
        assert_eq!(d.transport().notch_at_move, on, "{a} to {b}");
    }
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

/// The registers of the tuner and the GPIO after tunes over all the bands of a dongle, as one number (FNV-1a).
fn end_state(chip: FakeChip, product: &'static str, lock: bool) -> u64 {
    let mut f = FakeRtl::new(chip);
    (f.vendor, f.product) = ("RTLSDRBlog", product);
    let mut d = RtlSdr::open(f).ok().unwrap();
    let addr = if chip == FakeChip::R820T { 0x34 } else { 0x74 };
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    d.transport().lock = lock;
    for khz in [100_000, 100_300, 446_000, 7_000, 7_100, 1_000, 90_000, 60_000, 145_500, 200_000, 50_100, 28_000, 249_000, 251_000, 1_090_000, 3_000, 162_000] {
        d.set_center_freq(khz * 1000);
        let f = d.transport();
        let gpio = (0..0x40).map(|a| f.sys_reg(0x3000 + a));
        for b in (5..0x20).map(|r| f.chip_reg(addr, r)).chain(gpio) {
            h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

/// The notch of a V4 is written once a tune, after the PLL (the C writes it before the PLL too, for the tracking filter),
/// and on its HF input the tracking filter not at all, unless the PLL does not lock.
/// The registers at the end are those of the C.
#[test]
fn the_registers_at_the_end_of_a_tune_are_those_of_the_c() {
    let got = [
        end_state(FakeChip::R828D, "Blog V4", true),
        end_state(FakeChip::R828D, "Blog V4", false),
        end_state(FakeChip::R820T, "Blog V4L", true),
        end_state(FakeChip::R820T, "Blog V3", true),
        end_state(FakeChip::R828D, "RTL2838UHIDIR", true),
    ];
    assert_eq!(got, [0xfa97_b96b_08a9_1cb9, 0x8f00_6e59_4003_fe06, 0x2d76_6e23_66da_9009, 0x55f3_986d_82bc_0811, 0x94b9_efc0_51ab_effa], "{got:x?}");
}
