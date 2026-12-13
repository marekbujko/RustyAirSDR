// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Copyright (C) 2026 Bertold Van den Bergh (libmirisdr-6, from which this is ported)

//! The SDRplay RSP1B's front end and band plan. The MSi2500 runs its ROM, as
//! on the RSP1; the board adds one MCP23S18 I/O expander on the bridge's SPI
//! master (registers 0x0B-0x0D), chip select GPIO_3 in register 8. Its pins
//! are open drain: a 0 bit in IODIR pulls the pin low, OLAT stays 0.
//!
//! Ported and adapted from libmirisdr-6 (Bertold Van den Bergh,
//! GPL-2.0-or-later, commit 134a7e9: `src/sdrplay.c`, `src/soft.c`,
//! `src/tuner.c`, `src/gain.c`): the expander set-up and words, the plan,
//! the DC word, the filter hold and the readback follow its code. Pin map: B7 B6 A7
//! pick the path (VHF/B45 inputs, B3/L inputs, the HF bank, the 250-420 MHz
//! bank), B1 B0 the filter in a bank, A4 the FM and MW notch, A6 the DAB
//! notch, A5 the amplifier (low: on, released: bypassed), A1 the bias-T,
//! B2-B4 the 6, 13 and 19 dB pads (one at a time). From 255 to 420 MHz the
//! filters feed the tuner's AM input, tuned low side: the first IF is 6 or 7
//! times 24 MHz, named to the tuner by its crystal select (XTALSEL 1 or 0).
//! The IF filter then calibrates against the named crystal, so the code it
//! found on a normal band is held there (register 13).

use super::{Band, Flavour, MiricsSource, Write, filter_for, tune_regs, w};
use crate::args::Args;
use crate::usb::Control;
use rusty_air_sdr_core::{Error, Result};
use std::time::Duration;

/// One row of a band plan: from `low_mhz` up to the next row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub low_mhz: f64,
    pub band: Band,
    /// The tuner's mode bits (register 0 bits 4-8).
    pub mode: u32,
    pub lo_div: u64,
    /// The AM up-converter (first IF 120 MHz high side, or the low side below).
    pub up: bool,
    /// Register 8: the bridge's GPIO directions and levels.
    pub gpio: u32,
    /// Low side first IF of this many x 24 MHz; 0 = none.
    pub if1_low: u8,
    /// The expander's IODIR word with the amplifier on, pads and notches
    /// out (0 bits pulled low); 0 = no expander.
    pub expander: u16,
}

const fn row(low_mhz: f64, band: Band, if1_low: u8, expander: u16) -> Row {
    let (mode, lo_div, up) = match band {
        Band::Am => (1, 16, true),
        Band::Vhf => (2, 32, false),
        Band::B3 => (4, 16, false),
        Band::B45 => (8, 4, false),
        Band::L => (0x10, 2, false),
    };
    Row {
        low_mhz,
        band,
        mode,
        lo_div,
        up,
        gpio: GPIO,
        if1_low,
        expander,
    }
}

/// Register 8 at rest: GPIO_1 and GPIO_3 high outputs, GPIO_0 an input (MISO).
pub const GPIO: u32 = 0xea80;
const G3: u32 = 1 << 11;

pub const A1_BIAS: u16 = 1 << 1;
pub const A4_FM_NOTCH: u16 = 1 << 4;
pub const A5_AMP: u16 = 1 << 5;
pub const A6_DAB_NOTCH: u16 = 1 << 6;
const PAD_SHIFT: u16 = 10;

const VHF_B45: u16 = 0xbfdf;
const B3_L: u16 = 0x7fdf;
const LPF2: u16 = 0x3fff;
const HF_2_12: u16 = 0x3cff;
const HF_12_30: u16 = 0x3eff;
const F30_60: u16 = 0x3d5f;
const F250_300: u16 = 0x3f5f;
const F300_380: u16 = 0x3c5f;
const F380_420: u16 = 0x3e5f;

/// The RSP1B's plan (libmirisdr-6's rows; the 30-60 MHz rows there differ
/// only in the amplifier gain they report).
pub const PLAN: [Row; 13] = [
    row(0.0, Band::Am, 0, LPF2),
    row(2.0, Band::Am, 0, HF_2_12),
    row(12.0, Band::Am, 0, HF_12_30),
    row(30.0, Band::Am, 0, F30_60),
    row(55.0, Band::Vhf, 0, VHF_B45),
    row(108.0, Band::B3, 0, B3_L),
    row(250.0, Band::B3, 0, B3_L),
    row(255.0, Band::Am, 6, F250_300),
    row(280.0, Band::Am, 7, F250_300),
    row(300.0, Band::Am, 7, F300_380),
    row(403.0, Band::Am, 7, F380_420),
    row(420.0, Band::B45, 0, VHF_B45),
    row(960.0, Band::L, 0, B3_L),
];

/// The plan row for a frequency.
pub fn row_for(hz: f64, fl: Flavour) -> Row {
    if fl == Flavour::Rsp1b {
        return *PLAN
            .iter()
            .rev()
            .find(|r| hz >= r.low_mhz * 1e6)
            .unwrap_or(&PLAN[0]);
    }
    let (low_mhz, band, mode, lo_div, up, gpio) = super::device::band_for(hz, fl);
    Row {
        low_mhz,
        band,
        mode,
        lo_div,
        up,
        gpio,
        if1_low: 0,
        expander: 0,
    }
}

/// The tuner's DC tracking word (register 6) for a crystal select: the
/// counts scaled so that the times stay those of the real 24 MHz crystal.
pub fn dc_word(xsel: u32) -> Write {
    const N: [u32; 8] = [48, 55, 72, 65, 48, 48, 48, 48];
    let (want, n) = (72, N[(xsel & 7) as usize]);
    let track = ((31 * want + n / 2) / n).min(63);
    let period = ((0x800 * want + n / 2) / n).min(4095);
    w(9, 6 | track << 4 | period << 10)
}

/// Register 13: hold the IF filter's calibration code on a low side row.
pub fn filter_hold(gap: bool, cal: Option<u8>) -> Write {
    let d = match (gap, cal) {
        (true, Some(c)) => 1 | u32::from(c & 31) << 1,
        _ => 0,
    };
    w(9, 13 | d << 4)
}

/// The RSP1B front end switches the user set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrontEnd {
    pub amp: bool,
    pub bias: bool,
    /// Pad in dB: 0, 6, 13 or 19.
    pub att: u8,
    pub fm_notch: bool,
    pub dab_notch: bool,
    /// The IODIR word the expander holds; None until it was set up.
    pub sent: Option<u16>,
    /// The IF filter's code read on a normal band, for the low side rows.
    pub filter_cal: Option<u8>,
}

/// The pad steps of the RSP1B (dB).
pub const PADS: [u8; 4] = [0, 6, 13, 19];

/// The pad step nearest `db`.
pub fn pad_for(db: f32) -> u8 {
    *PADS
        .iter()
        .min_by(|a, b| {
            (f32::from(**a) - db)
                .abs()
                .total_cmp(&(f32::from(**b) - db).abs())
        })
        .unwrap_or(&0)
}

impl FrontEnd {
    /// The switches from the arguments; the amplifier only on the user's
    /// own `amp=on`.
    pub fn from_args(a: &Args) -> Result<FrontEnd> {
        Ok(FrontEnd {
            amp: a.flag_or("amp", false)?,
            bias: a.flag_or("bias", false)?,
            att: pad_for(a.num_or("att", 0.0)? as f32),
            fm_notch: a.flag_or("fmnotch", false)?,
            dab_notch: a.flag_or("dabnotch", false)?,
            ..Default::default()
        })
    }

    /// The plan's word with these switches: what they pull low, the amplifier
    /// bypass released.
    pub fn word(&self, plan: u16) -> u16 {
        if plan == 0 {
            return 0;
        }
        let mut x = plan;
        if self.fm_notch {
            x &= !A4_FM_NOTCH;
        }
        if self.dab_notch {
            x &= !A6_DAB_NOTCH;
        }
        if self.bias {
            x &= !A1_BIAS;
        }
        if !self.amp {
            x |= A5_AMP;
        }
        if let Some(k) = PADS.iter().position(|&p| p == self.att).filter(|&k| k > 0) {
            x &= !(1 << (PAD_SHIFT + k as u16 - 1));
        }
        x
    }

    /// The word for closing: bias-T, amplifier, notches and pads off.
    pub fn off_word(&self) -> u16 {
        self.sent.unwrap_or(0xffff) | A1_BIAS | A4_FM_NOTCH | A5_AMP | A6_DAB_NOTCH | 7 << PAD_SHIFT
    }
}

const REQ_READ: u8 = 0x42;
const EXP_WRITE: u8 = 0x40;
const SPI_READY: u8 = 0x30;

/// Reads one 32-bit bridge register.
pub fn read_reg(c: &mut dyn Control, index: u16) -> Result<[u8; 4]> {
    let b = c
        .vendor_in(REQ_READ, 0, index * 4, 4)
        .map_err(|e| Error::Device(format!("Mirics: register read: {e}")))?;
    b.get(..4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| Error::Device("Mirics: short register read".into()))
}

fn put(c: &mut dyn Control, x: Write) -> Result<()> {
    let (v, i) = super::write_setup(x);
    c.vendor_out(super::REQ_WRITE_REG, v, i, &[])
        .map_err(|e| Error::Device(format!("Mirics: RSP1B front end: {e}")))
}

/// One expander register write: chip select low, three bytes on the SPI
/// master, wait until it is done, chip select high.
fn exp_write(c: &mut dyn Control, reg: u8, val: u8) -> Result<()> {
    put(c, w(8, GPIO & !G3))?;
    put(c, w(0x0b, 0x04 | 2))?;
    put(c, w(0x0c, u32::from(val) << 8))?;
    put(c, w(0x0d, u32::from(reg) | u32::from(EXP_WRITE) << 8))?;
    // the bytes take microseconds; a bridge that cannot answer reads is
    // given the time instead
    let mut done = false;
    for _ in 0..200 {
        match read_reg(c, 5) {
            Ok(b) if b[0] & SPI_READY == SPI_READY => {
                done = true;
                break;
            }
            Ok(_) => {}
            Err(_) => {
                std::thread::sleep(Duration::from_micros(200));
                done = true;
                break;
            }
        }
    }
    put(c, w(0x0b, 0))?;
    if !done {
        let _ = put(c, w(8, GPIO));
        return Err(Error::Device(
            "Mirics: RSP1B front end: the SPI master did not finish".into(),
        ));
    }
    put(c, w(8, GPIO))
}

/// Brings the expander to `word`: set up the first time, then only the
/// bytes that changed. Returns true when a pin moved.
pub fn send_word(c: &mut dyn Control, fe: &mut FrontEnd, word: u16) -> Result<bool> {
    if word == 0 || fe.sent == Some(word) {
        return Ok(false);
    }
    let first = fe.sent.is_none();
    if first {
        // IOCON (its address with BANK set) to 0, then every register but
        // IODIR to 0
        exp_write(c, 0x05, 0)?;
        for a in 0x02..=0x0d {
            exp_write(c, a, 0)?;
        }
        exp_write(c, 0x14, 0)?;
        exp_write(c, 0x15, 0)?;
    }
    let was = fe.sent.unwrap_or(!word);
    fe.sent = None;
    if first || (was ^ word) & 0x00ff != 0 {
        exp_write(c, 0x00, word as u8)?;
    }
    if first || (was ^ word) & 0xff00 != 0 {
        exp_write(c, 0x01, (word >> 8) as u8)?;
    }
    fe.sent = Some(word);
    Ok(true)
}

/// The tuner's IF filter calibration code, read back after a tune whose
/// register 0 word was `reg0`. None when the line stays idle.
pub fn read_filter_cal(c: &mut dyn Control, reg0: u32) -> Option<u8> {
    put(c, w(9, 0x1c)).ok()?;
    put(c, w(9, reg0)).ok()?;
    let b = read_reg(c, 4).ok()?;
    let v = u32::from_le_bytes(b) & 0x3fff_ffff;
    (v != 0 && v != 0x3fff_ffff).then_some((v & 31) as u8)
}

impl MiricsSource {
    /// RSP1B: tunes a normal band once and reads the IF filter's code, which
    /// the low side rows (255-420 MHz) hold. Without it they still work,
    /// the filter calibrated against the crystal they name.
    pub(super) fn learn_filter_cal(&mut self) {
        let t = tune_regs(
            100e6,
            filter_for(self.rate, self.cfg.filter),
            self.cfg.flavour,
        );
        let c = self.ctl.as_mut();
        if t.writes.iter().all(|&x| put(c, x).is_ok()) {
            std::thread::sleep(Duration::from_millis(5));
            self.fe.filter_cal = read_filter_cal(c, t.reg0);
        }
        log::debug!("RSP1B IF filter code {:?}", self.fe.filter_cal);
    }

    /// RSP1B: one front end switch, sent with a retune.
    pub(super) fn set_front(&mut self, f: impl FnOnce(&mut FrontEnd)) -> Result<()> {
        if self.cfg.flavour != Flavour::Rsp1b {
            return Err(Error::Unsupported(
                "this Mirics radio has no switchable front end".into(),
            ));
        }
        let before = self.fe.clone();
        f(&mut self.fe);
        // on a failure the switches go back; `sent` stays what the
        // expander really holds
        self.program().inspect_err(|_| {
            let sent = self.fe.sent;
            self.fe = FrontEnd { sent, ..before };
        })
    }
}
