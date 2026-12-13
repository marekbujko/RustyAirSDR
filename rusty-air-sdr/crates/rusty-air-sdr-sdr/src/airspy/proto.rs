// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The vendor requests of the Airspy R2 / Mini and of the HydraSDR RFOne,
//! which keeps the Airspy's requests and adds a few (see `hydra.rs`).

use super::{BIAS_GPIO, Board, dev_err, req};
use crate::usb::Control;
use rusty_air_sdr_core::{Error, Result};

fn one(c: &mut dyn Control, what: &str, r: u8, index: u16) -> Result<()> {
    c.vendor_in(r, 0, index, 1)
        .map(|_| ())
        .map_err(|e| dev_err(what, e))
}

pub fn set_receiver(c: &mut dyn Control, on: bool) -> Result<()> {
    c.vendor_out(req::RECEIVER_MODE, u16::from(on), 0, &[])
        .map_err(|e| dev_err("receiver mode", e))
}

pub fn version(c: &mut dyn Control) -> String {
    c.vendor_in(req::VERSION_STRING_READ, 0, 0, 127)
        .map(|v| {
            String::from_utf8_lossy(&v)
                .trim_end_matches('\0')
                .to_owned()
        })
        .unwrap_or_default()
}

pub fn samplerates(c: &mut dyn Control) -> Result<Vec<u32>> {
    let n = c
        .vendor_in(req::GET_SAMPLERATES, 0, 0, 4)
        .map_err(|e| dev_err("sample rate list", e))?;
    if n.len() < 4 {
        return Err(Error::Device("Airspy: short sample rate count".into()));
    }
    let count = u32::from_le_bytes([n[0], n[1], n[2], n[3]]).min(16) as usize;
    let v = c
        .vendor_in(req::GET_SAMPLERATES, 0, count as u16, count * 4)
        .map_err(|e| dev_err("sample rate list", e))?;
    Ok(v.chunks_exact(4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect())
}

pub fn set_samplerate_index(c: &mut dyn Control, index: u16) -> Result<()> {
    one(c, "set sample rate", req::SET_SAMPLERATE, index)
}

/// The Airspy takes the frequency as 32 bits, the HydraSDR as 64 bits.
pub fn set_freq(c: &mut dyn Control, board: Board, hz: u64) -> Result<()> {
    let r = match board {
        Board::Airspy => {
            let hz = u32::try_from(hz).unwrap_or(u32::MAX);
            c.vendor_out(req::SET_FREQ, 0, 0, &hz.to_le_bytes())
        }
        Board::HydraSdr => c.vendor_out(req::SET_FREQ, 0, 0, &hz.to_le_bytes()),
    };
    r.map_err(|e| dev_err("set frequency", e))
}

pub fn set_stages(c: &mut dyn Control, lna: u8, mixer: u8, vga: u8) -> Result<()> {
    one(c, "mixer AGC", req::SET_MIXER_AGC, 0)?;
    one(c, "LNA AGC", req::SET_LNA_AGC, 0)?;
    one(c, "VGA gain", req::SET_VGA_GAIN, u16::from(vga.min(15)))?;
    one(
        c,
        "mixer gain",
        req::SET_MIXER_GAIN,
        u16::from(mixer.min(15)),
    )?;
    one(c, "LNA gain", req::SET_LNA_GAIN, u16::from(lna.min(14)))
}

/// The radio's own AGC on the LNA and the mixer.
pub fn set_agc(c: &mut dyn Control, vga: u8) -> Result<()> {
    one(c, "VGA gain", req::SET_VGA_GAIN, u16::from(vga.min(15)))?;
    one(c, "LNA AGC", req::SET_LNA_AGC, 1)?;
    one(c, "mixer AGC", req::SET_MIXER_AGC, 1)
}

/// Antenna power: a GPIO on the Airspy, a request of its own on the
/// HydraSDR (which powers its ANT input only).
pub fn set_bias(c: &mut dyn Control, board: Board, on: bool) -> Result<()> {
    match board {
        Board::Airspy => c.vendor_out(req::GPIO_WRITE, u16::from(on), BIAS_GPIO, &[]),
        Board::HydraSdr => c.vendor_out(super::hydra::SET_RF_BIAS, 0, u16::from(on), &[]),
    }
    .map_err(|e| dev_err("antenna power", e))
}

pub fn set_packing(c: &mut dyn Control, on: bool) -> Result<()> {
    one(c, "packing", req::SET_PACKING, u16::from(on))
}
