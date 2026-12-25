// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The vendor requests of the Airspy R2 / Mini and of the HydraSDR RFOne,
//! which keeps the Airspy's requests and adds a few (see `hydra.rs`).

use super::stages::{GainPort, Stage};
use super::{BIAS_GPIO, Board, dev_err, req};
use crate::guard::Guarded;
use rusty_air_sdr_core::{Error, Result};

/// The rates of an Airspy that does not list them, as in libairspy.
pub const DEFAULT_RATES: [u32; 2] = [10_000_000, 2_500_000];

/// A setting that the radio answers with one byte. No answer: not set.
pub(super) fn set(c: &mut Guarded, what: &str, r: u8, index: u16) -> Result<u8> {
    let v = c.vendor_in(r, 0, index, 1).map_err(|e| dev_err(what, e))?;
    v.first()
        .copied()
        .ok_or_else(|| dev_err(what, "the radio gave an empty answer".into()))
}

pub fn set_receiver(c: &mut Guarded, on: bool) -> Result<()> {
    c.vendor_out(req::RECEIVER_MODE, u16::from(on), 0, &[])
        .map_err(|e| dev_err("receiver mode", e))
}

pub fn version(c: &mut Guarded) -> String {
    c.vendor_in(req::VERSION_STRING_READ, 0, 0, 127)
        .map(|v| {
            String::from_utf8_lossy(&v)
                .trim_end_matches('\0')
                .to_owned()
        })
        .unwrap_or_default()
}

/// The rates as the radio lists them.
pub fn listed_samplerates(c: &mut Guarded) -> Result<Vec<u32>> {
    let what = "sample rate list";
    let n = c
        .vendor_in(req::GET_SAMPLERATES, 0, 0, 4)
        .map_err(|e| dev_err(what, e))?;
    let n: [u8; 4] = n
        .try_into()
        .map_err(|_| Error::Device("Airspy: short sample rate count".into()))?;
    let count = u32::from_le_bytes(n).min(16) as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    let v = c
        .vendor_in(req::GET_SAMPLERATES, 0, count as u16, count * 4)
        .map_err(|e| dev_err(what, e))?;
    if v.len() < count * 4 {
        return Err(Error::Device("Airspy: short sample rate list".into()));
    }
    Ok(v.chunks_exact(4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect())
}

/// The rates of an Airspy: 10 and 2.5 Msps when it does not list them.
pub fn samplerates(c: &mut Guarded) -> Vec<u32> {
    let why = match listed_samplerates(c) {
        Ok(v) if v.iter().any(|&r| r > 0) => return v,
        Ok(_) => "Airspy: the radio lists no sample rates".to_owned(),
        Err(e) => e.to_string(),
    };
    log::warn!("{why}; 10 and 2.5 Msps are assumed");
    DEFAULT_RATES.to_vec()
}

pub fn set_samplerate_index(c: &mut Guarded, index: u16) -> Result<()> {
    set(c, "set sample rate", req::SET_SAMPLERATE, index).map(|_| ())
}

/// The Airspy takes the frequency as 32 bits, the HydraSDR as 64 bits.
pub fn set_freq(c: &mut Guarded, board: Board, hz: u64) -> Result<()> {
    let r = match board {
        Board::Airspy => {
            let hz = u32::try_from(hz).unwrap_or(u32::MAX);
            c.vendor_out(req::SET_FREQ, 0, 0, &hz.to_le_bytes())
        }
        Board::HydraSdr => c.vendor_out(req::SET_FREQ, 0, 0, &hz.to_le_bytes()),
    };
    r.map_err(|e| dev_err("set frequency", e))
}

impl GainPort for Guarded {
    fn set_value(&mut self, stage: Stage, value: u8) -> Result<()> {
        let (what, r) = match stage {
            Stage::Lna => ("LNA gain", req::SET_LNA_GAIN),
            Stage::Mixer => ("mixer gain", req::SET_MIXER_GAIN),
            Stage::Vga => ("VGA gain", req::SET_VGA_GAIN),
        };
        set(self, what, r, u16::from(value.min(stage.max()))).map(|_| ())
    }

    fn set_agc(&mut self, stage: Stage, on: bool) -> Result<()> {
        let (what, r) = match stage {
            Stage::Lna => ("LNA AGC", req::SET_LNA_AGC),
            Stage::Mixer => ("mixer AGC", req::SET_MIXER_AGC),
            Stage::Vga => return Ok(()),
        };
        set(self, what, r, u16::from(on)).map(|_| ())
    }
}

/// Antenna power: a GPIO on the Airspy, a request of its own on the
/// HydraSDR (which powers its ANT input only).
pub fn set_bias(c: &mut Guarded, board: Board, on: bool) -> Result<()> {
    match board {
        Board::Airspy => c.vendor_out(req::GPIO_WRITE, u16::from(on), BIAS_GPIO, &[]),
        Board::HydraSdr => c.vendor_out(super::hydra::SET_RF_BIAS, 0, u16::from(on), &[]),
    }
    .map_err(|e| dev_err("antenna power", e))
}

/// Unpacked transfers: one sample in 16 bits.
pub fn set_unpacked(c: &mut Guarded) -> Result<()> {
    set(c, "sample packing", req::SET_PACKING, 0).map(|_| ())
}
