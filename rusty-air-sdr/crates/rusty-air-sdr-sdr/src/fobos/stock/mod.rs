// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Fobos SDR with RigExpert's stock firmware (USB device release
//! 0x0000): the host programs the chips itself through the FX3, as
//! libfobos 2.4.1 does (`fobos.c`, LGPL-2.1-or-later, RigExpert; ported):
//! the Si5351C clock generator over I2C, the MAX2830 transceiver (the
//! 2.35-2.45 GHz IF, the LNA and the VGA) and the RFFC5071 mixer that
//! converts the RF input to that IF, the preselector and IF filter
//! switches (the "dev GPO" word), and the ADC enable.

use super::Radio;
use crate::usb::Control;
use rusty_air_sdr_core::{Error, Result};

pub mod req {
    /// Start (1) / stop (0) the sample stream.
    pub const FX3_START: u8 = 0xE1;
    pub const DEV_GPO: u8 = 0xE4;
    pub const MAX2830: u8 = 0xE5;
    pub const RFFC507X: u8 = 0xE6;
    pub const I2C: u8 = 0xE7;
    /// Board strings: value 0 hardware revision, 1 firmware, 2 build.
    pub const INFO: u8 = 0xE8;
}

// the bits of the dev GPO word
const PRESEL_V1: u16 = 1 << 0;
const PRESEL_V2: u16 = 1 << 1;
const LNA_LP_SHD: u16 = 1 << 2;
const LNA_HP_SHD: u16 = 1 << 3;
const IF_V1: u16 = 1 << 4;
const IF_V2: u16 = 1 << 5;
const LPF_A0: u16 = 1 << 6;
const LPF_A1: u16 = 1 << 7;
const NENBL_HF: u16 = 1 << 8;
const CLKSEL: u16 = 1 << 9;
const ADC_NCS: u16 = 1 << 10;
const ADC_SCK: u16 = 1 << 11;
const ADC_SDI: u16 = 1 << 12;
const MAX2830_ANTSEL: u16 = 1 << 13;

const SI5351C: u16 = 0x60;

/// The rates libfobos offers (the Si5351C output dividers below).
pub const RATES: [f64; 10] = [80e6, 50e6, 40e6, 32e6, 25e6, 20e6, 16e6, 12.5e6, 10e6, 8e6];
const P1S: [u32; 10] = [10, 16, 20, 25, 32, 40, 50, 64, 80, 100];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Presel {
    Bypass,
    Low,
    High,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum IfFilter {
    None,
    Low,
    High,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Inject {
    None,
    Low,
    High,
}

/// One row of libfobos' band plan (`fobos_rx_bands`).
struct Band {
    mhz: (u32, u32),
    presel: Presel,
    filter: IfFilter,
    if_mhz: u32,
    mixer: bool,
    inject: Inject,
    swap_iq: bool,
}

const fn band(lo: u32, hi: u32, p: Presel, f: IfFilter, if_mhz: u32, inject: Inject) -> Band {
    Band {
        mhz: (lo, hi),
        presel: p,
        filter: f,
        if_mhz,
        mixer: !matches!(inject, Inject::None),
        inject,
        swap_iq: matches!(inject, Inject::Low),
    }
}

use IfFilter as F;
use Inject as J;
use Presel as P;
const BANDS: [Band; 11] = [
    band(50, 2200, P::Low, F::Low, 2350, J::Low),
    band(2200, 2300, P::Low, F::High, 2450, J::Low),
    band(2300, 2550, P::Bypass, F::None, 0, J::None),
    band(2550, 3000, P::High, F::Low, 2350, J::High),
    band(3000, 3100, P::High, F::Low, 2350, J::High),
    band(3100, 3200, P::High, F::High, 2450, J::High),
    band(3200, 3400, P::High, F::Low, 2350, J::High),
    band(3400, 3600, P::High, F::High, 2450, J::High),
    band(3600, 4000, P::High, F::Low, 2350, J::High),
    band(4000, 4800, P::High, F::High, 2450, J::High),
    band(4800, 6900, P::High, F::Low, 2350, J::High),
];

/// The tuner path's range (libfobos' band plan, in whole MHz).
pub fn band_of(hz: f64) -> Option<usize> {
    let mhz = (hz / 1e6 + 0.5) as u32;
    BANDS.iter().position(|b| mhz >= b.mhz.0 && mhz <= b.mhz.1)
}

/// libfobos' RFFC5071 power-on register values.
const RFFC_DEFAULT: [u16; 31] = [
    0xbefa, 0x4064, 0x9055, 0x2d02, 0xacbf, 0xacbf, 0x0028, 0x0028, 0xff00, 0x8220, 0x0202, 0x4800,
    0x1a94, 0xd89d, 0x8900, 0x1e84, 0x89d8, 0x9d00, 0x2a80, 0x0000, 0x0000, 0x0000, 0x0001, 0x4900,
    0x0281, 0xf00f, 0x0000, 0x0000, 0xc840, 0x1000, 0x0005,
];
const MAX2830_INIT: [u16; 16] = [
    0x0740, 0x119A, 0x1003, 0x0079, 0x3666, 0x00A0, 0x0060, 0x1022, 0x3020, 0x03B5, 0x1DA4, 0x0000,
    0x0140, 0x0E92, 0x033B, 0x0145,
];
const MAX2830_BWS: [f64; 4] = [15e6, 17e6, 30e6, 36e6];
const MAX2830_ADJ: [f64; 5] = [0.90, 0.95, 1.00, 1.05, 1.10];

fn modify(reg: &mut u16, to: u8, from: u8, value: u16) {
    let mask = (!(!0u32 << (to - from + 1)) << from) as u16;
    *reg = (*reg & !mask) | ((value << from) & mask);
}

fn clk_ctrl(pwr_down: bool, clk_source: u8, drv: u8) -> u8 {
    (u8::from(pwr_down) << 7) | (1 << 6) | ((clk_source & 3) << 2) | (drv & 3)
}

/// The radio's state as libfobos keeps it.
pub struct StockRadio {
    ctl: Box<dyn Control>,
    pub hw: String,
    pub fw: String,
    gpo: u16,
    rffc_local: [u16; 31],
    rffc_remote: [u16; 31],
    rffc_clock: u64,
    max2830_clock: f64,
    frequency: f64,
    band: Option<usize>,
    swap_iq: bool,
    direct: bool,
    lpf_idx: u32,
    lna: u32,
    vga: u32,
    bw_idx: usize,
    bw_adj: usize,
}

fn info(c: &mut dyn Control, value: u16) -> Option<String> {
    let v = c.vendor_in(req::INFO, value, 0, 64).ok()?;
    let s = String::from_utf8_lossy(&v)
        .trim_end_matches('\0')
        .trim()
        .to_owned();
    (!s.is_empty()).then_some(s)
}

impl StockRadio {
    /// `fobos_rx_open` after the USB open: board strings, then the chips.
    pub fn open(mut ctl: Box<dyn Control>) -> Result<StockRadio> {
        let c = ctl.as_mut();
        let hw = info(c, 0).unwrap_or_else(|| "2.0.0".to_owned());
        let fw = info(c, 1).unwrap_or_default();
        let build = info(c, 2).unwrap_or_else(|| "unknown".to_owned());
        let mut r = StockRadio {
            ctl,
            hw,
            fw: format!("{fw} {build}").trim().to_owned(),
            gpo: 0,
            rffc_local: RFFC_DEFAULT,
            rffc_remote: RFFC_DEFAULT,
            rffc_clock: 0,
            max2830_clock: 0.0,
            frequency: 0.0,
            band: None,
            swap_iq: false,
            direct: false,
            lpf_idx: 0,
            lna: 0,
            vga: 0,
            bw_idx: 0,
            bw_adj: 0,
        };
        r.gpo = CLKSEL | LNA_LP_SHD | LNA_HP_SHD | ADC_NCS | ADC_SCK | ADC_SDI | NENBL_HF;
        r.commit_gpo()?;
        r.si5351c_init()?;
        for (i, v) in MAX2830_INIT.iter().enumerate() {
            r.max2830(i as u8, *v)?;
        }
        r.rffc_init()?;
        r.set_freq(100e6)?;
        r.set_rate(25e6)?;
        Ok(r)
    }

    fn out(&mut self, request: u8, value: u16, data: &[u8], what: &str) -> Result<()> {
        self.ctl
            .vendor_out(request, value, 0, data)
            .map_err(|e| Error::Device(format!("Fobos SDR: {what}: {e}")))
    }

    fn commit_gpo(&mut self) -> Result<()> {
        let v = self.gpo;
        self.out(req::DEV_GPO, v, &[], "the switches were not set")
    }

    fn max2830(&mut self, addr: u8, data: u16) -> Result<()> {
        let [lo, hi] = data.to_le_bytes();
        self.out(
            req::MAX2830,
            1,
            &[addr, lo, hi],
            "the MAX2830 did not take a register",
        )
    }

    fn rffc(&mut self, addr: u8, data: u16) -> Result<()> {
        let [lo, hi] = data.to_le_bytes();
        self.out(
            req::RFFC507X,
            1,
            &[addr, lo, hi],
            "the RFFC5071 did not take a register",
        )
    }

    fn si(&mut self, data: &[u8]) -> Result<()> {
        self.out(
            req::I2C,
            SI5351C,
            data,
            "the Si5351C did not take a register",
        )
    }

    fn rffc_commit(&mut self) -> Result<()> {
        for i in 0..31 {
            let l = self.rffc_local[i];
            if self.rffc_remote[i] != l {
                self.rffc(i as u8, l)?;
            }
            self.rffc_remote[i] = l;
        }
        Ok(())
    }

    fn rffc_enable(&mut self, on: bool) -> Result<()> {
        modify(&mut self.rffc_local[0x15], 14, 14, u16::from(on));
        self.rffc_commit()
    }

    fn rffc_init(&mut self) -> Result<()> {
        for (i, v) in RFFC_DEFAULT.iter().enumerate() {
            self.rffc(i as u8, *v)?;
        }
        self.rffc_local = RFFC_DEFAULT;
        self.rffc_remote = RFFC_DEFAULT;
        // ENBL and MODE pins ignored; half duplex; mixer currents 7/7; MODE = 1
        modify(&mut self.rffc_local[0x15], 15, 15, 1);
        modify(&mut self.rffc_local[0x0B], 15, 15, 0);
        modify(&mut self.rffc_local[0x0B], 14, 9, (7 << 3) | 7);
        modify(&mut self.rffc_local[0x15], 13, 13, 1);
        self.rffc_commit()
    }

    fn si5351c_init(&mut self) -> Result<()> {
        for (reg, val) in [
            (3, 0xFF),
            (9, 0xFF),
            (3, 0x00),
            (15, 0x0C),
            (187, 0xC0),
            (177, 0xA0),
        ] {
            self.si(&[reg, val])?;
        }
        let ctrl = [
            16,
            clk_ctrl(false, 3, 1), // 0: RFFC5071 clock
            clk_ctrl(true, 2, 0),
            clk_ctrl(false, 3, 0), // 2: ADC+
            clk_ctrl(true, 3, 0),  // 3: ADC-
            clk_ctrl(false, 3, 1), // 4: MAX2830 clock
            clk_ctrl(true, 2, 0),
            clk_ctrl(true, 2, 0),
            clk_ctrl(true, 2, 0),
        ];
        self.si(&ctrl)?;
        self.si_pll(0, 80 * 128 - 512, 0, 1)?;
        self.si_msynth(0, 20 * 128 - 512, 0, 1, 0)?;
        self.rffc_clock = 40_000_000;
        self.si_msynth(4, 20 * 128 - 512, 0, 1, 0)?;
        self.max2830_clock = 40e6;
        Ok(())
    }

    fn si_pll(&mut self, ms: u8, p1: u32, p2: u32, p3: u32) -> Result<()> {
        let addr = 26 + (ms & 3) * 8;
        self.si(&si_params(addr, p1, p2, p3, 0))
    }

    fn si_msynth(&mut self, ms: u8, p1: u32, p2: u32, p3: u32, r_div: u8) -> Result<()> {
        self.si(&si_params(42 + ms * 8, p1, p2, p3, r_div))
    }

    fn si_clock(&mut self, reg: u8, on: bool) -> Result<()> {
        self.si(&[reg, clk_ctrl(!on, 3, 1)])
    }

    fn max2830_freq(&mut self, hz: f64) -> Result<f64> {
        let mut fcomp = self.max2830_clock;
        if fcomp > 26e6 {
            fcomp /= 2.0;
            self.max2830(5, 0x00A4)?;
        } else {
            self.max2830(5, 0x00A0)?;
        }
        let div = hz / fcomp;
        let int = (div as u32) & 0xFF;
        let frac = ((div - f64::from(int)) * 1_048_575.0 + 0.5) as u32;
        let actual = (f64::from(int) + f64::from(frac) / 1_048_575.0) * fcomp;
        self.max2830(3, (((frac << 8) | int) & 0x3FFF) as u16)?;
        self.max2830(4, ((frac >> 6) & 0x3FFF) as u16)?;
        Ok(actual)
    }

    fn rffc_lo(&mut self, lo_hz: u64) -> Result<u64> {
        let (fref, lo_max) = (self.rffc_clock.max(1), 5_400_000_000u64);
        let mut n_lo = 0u16;
        let mut x = (lo_max / lo_hz.max(1)) as u32;
        while x > 1 && n_lo < 5 {
            n_lo += 1;
            x >>= 1;
        }
        let lodiv = 1u64 << n_lo;
        let fvco = lodiv * lo_hz;
        let (fbkdiv, pllcpl) = if fvco > 3_200_000_000 {
            (4u64, 3u16)
        } else {
            (2, 2)
        };
        self.rffc_enable(false)?;
        modify(&mut self.rffc_local[0x00], 2, 0, pllcpl);
        let tmp_n = (u128::from(fvco) << 29) / u128::from(fbkdiv * fref);
        let tmp_n = tmp_n as u64;
        let n = (tmp_n >> 29) as u16;
        let nmsb = ((tmp_n >> 13) & 0xffff) as u16;
        let nlsb = ((tmp_n >> 5) & 0xff) as u16;
        let actual = (u128::from(fref) * u128::from(tmp_n >> 5) * u128::from(fbkdiv)
            / (u128::from(lodiv) << 24)) as u64;
        for (a, b, c) in [(0x0C, 0x0D, 0x0E), (0x0F, 0x10, 0x11)] {
            modify(&mut self.rffc_local[a], 6, 4, n_lo);
            modify(&mut self.rffc_local[a], 15, 7, n);
            modify(&mut self.rffc_local[a], 3, 2, (fbkdiv >> 1) as u16);
            modify(&mut self.rffc_local[b], 15, 0, nmsb);
            modify(&mut self.rffc_local[c], 15, 8, nlsb);
        }
        self.rffc_commit()?;
        self.rffc_enable(true)?;
        Ok(actual)
    }

    fn set_lpf(&mut self, bandwidth: f64) -> Result<()> {
        if self.direct {
            return Ok(());
        }
        self.gpo &= !(LPF_A0 | LPF_A1);
        if self.hw.starts_with('2') {
            self.lpf_idx = if bandwidth < 13e6 {
                0
            } else if bandwidth < 26e6 {
                1
            } else {
                2
            };
            self.gpo |= self.lpf_bits();
        } else {
            self.gpo |= LPF_A0 | LPF_A1;
        }
        self.commit_gpo()
    }

    fn lpf_bits(&self) -> u16 {
        (if self.lpf_idx & 1 != 0 { LPF_A1 } else { 0 })
            | (if self.lpf_idx & 2 != 0 { LPF_A0 } else { 0 })
    }

    fn set_bandwidth(&mut self, value: f64) -> Result<()> {
        let mut dmin = value;
        let mut idx = 0;
        for (i, bw) in MAX2830_BWS.iter().enumerate() {
            if (value - bw).abs() < dmin {
                dmin = (value - bw).abs();
                idx = i;
            }
        }
        let mut dmin = value;
        let mut adj = 0;
        for (i, a) in MAX2830_ADJ.iter().enumerate() {
            let d = (value - MAX2830_BWS[idx] * a).abs();
            if d < dmin {
                dmin = d;
                adj = i;
            }
        }
        if self.bw_idx != idx {
            self.bw_idx = idx;
            self.max2830(8, idx as u16 | 0x3020)?;
        }
        if self.bw_adj != adj {
            self.bw_adj = adj;
            self.max2830(7, adj as u16 | 0x1020)?;
        }
        Ok(())
    }

    fn max2830_gain(&mut self) -> Result<()> {
        let v = (((self.lna & 3) << 5) | (self.vga & 0x1F)) as u16;
        self.max2830(11, v)
    }
}

fn si_params(addr: u8, p1: u32, p2: u32, p3: u32, r_div: u8) -> [u8; 9] {
    [
        addr,
        (p3 >> 8) as u8,
        p3 as u8,
        (r_div << 4) | ((p1 >> 16) & 3) as u8,
        (p1 >> 8) as u8,
        p1 as u8,
        ((((p3 >> 16) & 0xF) << 4) | ((p2 >> 16) & 0xF)) as u8,
        (p2 >> 8) as u8,
        p2 as u8,
    ]
}


mod radio;
