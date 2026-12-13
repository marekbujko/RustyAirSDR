// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Fobos SDR with RigExpert's "agile" firmware (USB device release
//! 0x0101: hardware rev. 4 from the factory, rev. 2 and 3 after a firmware
//! update): the firmware drives the chips, the host sends commands. The
//! commands are those of libfobos-sdr-agile 3.3.0 (`fobos_sdr.c`,
//! LGPL-2.1-or-later, RigExpert; ported): vendor request 0xE1 with the
//! command in `value` and a small argument in `index`, or a 64-bit
//! little-endian number as data.

use super::Radio;
use crate::usb::Control;
use rusty_air_sdr_core::{Error, Result};

pub mod cmd {
    pub const REQUEST: u8 = 0xE1;
    pub const OPEN: u16 = 0x00;
    pub const CLOSE: u16 = 0x01;
    pub const START: u16 = 0x02;
    pub const STOP: u16 = 0x03;
    pub const SET_FREQ: u16 = 0x10;
    pub const SET_SR: u16 = 0x11;
    pub const SET_AUTOBW: u16 = 0x13;
    pub const SET_DIRECT: u16 = 0x20;
    pub const SET_CLK_SOURCE: u16 = 0x21;
    pub const SET_LNA: u16 = 0x22;
    pub const SET_VGA: u16 = 0x23;
}

/// Rates of firmware 2.x / 3.x (hardware rev. 2 and 3).
pub const RATES_3: [f64; 9] = [50e6, 40e6, 32e6, 25e6, 20e6, 16e6, 12.5e6, 10e6, 8e6];
/// Rates of firmware 4.x (hardware rev. 4).
pub const RATES_4: [f64; 11] = [
    64e6, 58e6, 50e6, 40e6, 32e6, 25e6, 20e6, 16e6, 12.5e6, 10e6, 8e6,
];

/// Samples per transfer: 16 packs of 4096 (libfobos-sdr-agile's default
/// buffer length, 65536).
pub const PACKS_PER_TRANSFER: u16 = 16;

pub struct AgileRadio {
    ctl: Box<dyn Control>,
    pub hw: String,
    pub fw: String,
    direct: bool,
    lna: Option<u8>,
    vga: Option<u8>,
}

fn info(c: &mut dyn Control, value: u16) -> Option<String> {
    let v = c.vendor_in(0xE8, value, 0, 64).ok()?;
    let s = String::from_utf8_lossy(&v)
        .trim_end_matches('\0')
        .trim()
        .to_owned();
    (!s.is_empty()).then_some(s)
}

impl AgileRadio {
    /// `fobos_sdr_open` after the USB open.
    pub fn open(mut ctl: Box<dyn Control>) -> Result<AgileRadio> {
        let c = ctl.as_mut();
        let hw = info(c, 0).unwrap_or_else(|| "2.0.0".to_owned());
        let fw = info(c, 1).unwrap_or_default();
        let build = info(c, 2).unwrap_or_else(|| "unknown".to_owned());
        let mut r = AgileRadio {
            ctl,
            hw,
            fw: format!("{fw} {build}").trim().to_owned(),
            direct: false,
            lna: None,
            vga: None,
        };
        r.cmd(cmd::OPEN, 0, "the radio did not open")?;
        r.set_freq(100e6)?;
        r.set_rate(25e6)?;
        r.number(
            cmd::SET_AUTOBW,
            (0.9f64 * 1024.0) as u64,
            "the filter was not set",
        )?;
        Ok(r)
    }

    fn cmd(&mut self, c: u16, arg: u16, what: &str) -> Result<()> {
        self.ctl
            .vendor_out(cmd::REQUEST, c, arg, &[])
            .map_err(|e| Error::Device(format!("Fobos SDR: {what}: {e}")))
    }

    fn number(&mut self, c: u16, v: u64, what: &str) -> Result<()> {
        self.ctl
            .vendor_out(cmd::REQUEST, c, 0, &v.to_le_bytes())
            .map_err(|e| Error::Device(format!("Fobos SDR: {what}: {e}")))
    }
}

impl Radio for AgileRadio {
    /// `fobos_sdr_get_samplerates`: by the firmware's major version.
    fn rates(&self) -> Vec<f64> {
        let mut v = match self.fw.chars().next() {
            Some('4') => RATES_4.to_vec(),
            _ => RATES_3.to_vec(),
        };
        v.sort_by(f64::total_cmp);
        v
    }

    fn info(&self) -> String {
        format!("hardware {}, agile firmware {}", self.hw, self.fw)
    }

    fn set_rate(&mut self, hz: f64) -> Result<f64> {
        self.number(cmd::SET_SR, hz as u64, "the sample rate was refused")?;
        Ok(hz)
    }

    fn set_direct(&mut self, on: bool) -> Result<()> {
        if self.direct != on {
            self.cmd(
                cmd::SET_DIRECT,
                u16::from(on),
                "the HF inputs could not be switched",
            )?;
            self.direct = on;
        }
        Ok(())
    }

    fn set_freq(&mut self, hz: f64) -> Result<f64> {
        self.number(
            cmd::SET_FREQ,
            hz.max(0.0) as u64,
            "the frequency was refused",
        )?;
        Ok(hz)
    }

    fn set_gain(&mut self, lna: u8, vga: u8) -> Result<()> {
        let (lna, vga) = (lna.min(3), vga.min(31));
        if self.lna != Some(lna) {
            self.cmd(cmd::SET_LNA, u16::from(lna), "the LNA was not set")?;
            self.lna = Some(lna);
        }
        if self.vga != Some(vga) {
            self.cmd(cmd::SET_VGA, u16::from(vga), "the VGA was not set")?;
            self.vga = Some(vga);
        }
        Ok(())
    }

    fn set_clock(&mut self, external: bool) -> Result<()> {
        self.cmd(
            cmd::SET_CLK_SOURCE,
            u16::from(external),
            "the clock source was not set",
        )
    }

    fn start(&mut self) -> Result<()> {
        self.cmd(cmd::START, PACKS_PER_TRANSFER, "the stream did not start")
    }

    fn stop(&mut self) {
        let _ = self.cmd(cmd::STOP, 0, "stop");
    }

    fn close(&mut self) {
        let _ = self.cmd(cmd::CLOSE, 0, "close");
    }

    fn agile(&self) -> bool {
        true
    }

    fn band_swap(&self) -> bool {
        false
    }
}
