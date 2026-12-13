// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The crystal of an RTL-SDR Blog V4 (28.8 MHz on its R828D, where a plain R828D has 16 MHz) when the USB strings could not be read
//! at open: the PLL then came out 1.8 times too high, 446 MHz was heard with about 246 MHz set.

use crate::fake::{FakeChip, FakeRtl};
use crate::rtl::{RtlSdr, R828D_I2C_ADDR};

/// The PLL and divider registers of the R828D.
fn pll_regs(d: &mut RtlSdr<FakeRtl>) -> [u8; 4] {
    let f = d.transport();
    [0x10, 0x14, 0x15, 0x16].map(|r| f.chip_reg(R828D_I2C_ADDR, r))
}

fn v4(vendor: &'static str, product: &'static str) -> RtlSdr<FakeRtl> {
    let mut f = FakeRtl::new(FakeChip::R828D);
    f.vendor = vendor;
    f.product = product;
    RtlSdr::open(f).ok().unwrap()
}

#[test]
fn v4_with_strings_uses_its_28_8_mhz_crystal() {
    let d = v4("RTLSDRBlog", "Blog V4");
    assert_eq!(d.get_xtal_freq().1, 28_800_000);
    let d = v4("Realtek", "RTL2838UHIDIR");
    assert_eq!(d.get_xtal_freq().1, 16_000_000);
}

#[test]
fn v4_model_set_after_open_tunes_like_a_detected_v4() {
    let mut good = v4("RTLSDRBlog", "Blog V4");
    assert_eq!(good.set_center_freq(446_000_000), 0);
    let want = pll_regs(&mut good);

    // the strings were not read: the driver takes the 16 MHz crystal of a plain R828D
    let mut d = v4("", "");
    assert_eq!(d.get_xtal_freq().1, 16_000_000);
    assert_eq!(d.set_center_freq(446_000_000), 0);
    assert_ne!(pll_regs(&mut d), want);

    // the source knows better (enumeration strings or the user's "treat as V4"): set the model, the dongle is tuned again
    assert_eq!(d.set_dongle_model("RTLSDRBlog", "Blog V4"), 0);
    assert!(d.check_dongle_model("RTLSDRBlog", "Blog V4"));
    assert_eq!(d.get_xtal_freq().1, 28_800_000);
    assert_eq!(d.get_center_freq(), 446_000_000);
    assert_eq!(pll_regs(&mut d), want);
    // the V4 band switch ran: UHF on the air input (reg 0x05 bit 5 clear), cable 2 (HF) off
    assert_eq!(d.transport().chip_reg(R828D_I2C_ADDR, 0x05) & 0x60, 0x00);
    assert_eq!(d.transport().chip_reg(R828D_I2C_ADDR, 0x06) & 0x08, 0x00);

    // and back to a plain R828D
    assert_eq!(d.set_dongle_model("Realtek", "RTL2838UHIDIR"), 0);
    assert_eq!(d.get_xtal_freq().1, 16_000_000);
}
