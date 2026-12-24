// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The protocol requests of the Airspy HF+.

use super::*;

fn out(c: &mut Guarded, what: &str, r: u8, value: u16) -> Result<()> {
    c.vendor_out(r, value, 0, &[]).map_err(|e| dev_err(what, e))
}

pub fn set_receiver(c: &mut Guarded, on: bool) -> Result<()> {
    out(c, "receiver mode", req::RECEIVER_MODE, u16::from(on))
}

/// The rates, or None when the radio does not list them.
pub fn samplerates(c: &mut Guarded) -> Option<Vec<u32>> {
    let n = c.vendor_in(req::GET_SAMPLERATES, 0, 0, 4).ok()?;
    let count = u32::from_le_bytes(n.try_into().ok()?);
    if !(1..=100).contains(&count) {
        return None;
    }
    let len = count as usize * 4;
    let v = c
        .vendor_in(req::GET_SAMPLERATES, 0, count as u16, len)
        .ok()?;
    (v.len() == len).then(|| {
        v.chunks_exact(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect()
    })
}

/// Per rate: true for a low-IF rate. Old firmware: all zero IF.
pub fn architectures(c: &mut Guarded, count: usize) -> Vec<bool> {
    match c.vendor_in(req::GET_SAMPLERATE_ARCHITECTURES, 0, count as u16, count) {
        Ok(v) if v.len() == count => v.iter().map(|&b| b != 0).collect(),
        _ => vec![false; count],
    }
}

pub fn set_samplerate_index(c: &mut Guarded, index: u16) -> Result<()> {
    c.vendor_out(req::SET_SAMPLERATE, 0, index, &[])
        .map_err(|e| dev_err("set sample rate", e))
}

/// What the samples of the current rate are multiplied by (1 when the
/// radio does not say).
pub fn filter_gain(c: &mut Guarded) -> f32 {
    match c.vendor_in(req::GET_FILTER_GAIN, 0, 0, 1).as_deref() {
        Ok(&[db]) => 10f32.powf(-f32::from(db) / 20.0),
        _ => 1.0,
    }
}

/// The factory settings in the radio's flash.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FlashConfig {
    /// The error of the reference in ppb.
    pub ppb: i32,
    pub vctcxo: u16,
    pub frontend: u32,
}

/// None when the flash holds no calibration. Only read, never written.
pub fn flash_config(c: &mut Guarded) -> Option<FlashConfig> {
    parse_flash(&c.vendor_in(req::CONFIG_READ, 0, 0, 256).ok()?)
}

fn parse_flash(v: &[u8]) -> Option<FlashConfig> {
    if v.len() != 256 {
        return None;
    }
    let word = |i: usize| u32::from_le_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]]);
    (word(0) == CALIBRATION_MAGIC).then(|| FlashConfig {
        ppb: word(4) as i32,
        vctcxo: word(8) as u16,
        frontend: word(12),
    })
}

/// For the guard: the requests (number, wValue, wIndex) that give the radio
/// the settings of its own flash, from the answer to a request.
pub fn from_flash(request: u8, answer: &[u8]) -> Option<Vec<(u8, u16, u16)>> {
    (request == req::CONFIG_READ).then(|| {
        parse_flash(answer).map_or(Vec::new(), |f| {
            vec![
                (req::SET_VCTCXO_CALIBRATION, f.vctcxo, 0),
                frontend(f.frontend),
            ]
        })
    })
}

/// The request with the front end options.
fn frontend(flags: u32) -> (u8, u16, u16) {
    (
        req::SET_FRONTEND_OPTIONS,
        flags as u16,
        (flags >> 16) as u16,
    )
}

pub fn set_vctcxo(c: &mut Guarded, v: u16) -> Result<()> {
    out(c, "reference calibration", req::SET_VCTCXO_CALIBRATION, v)
}

pub fn set_frontend_options(c: &mut Guarded, flags: u32) -> Result<()> {
    let (request, value, index) = frontend(flags);
    c.vendor_out(request, value, index, &[])
        .map_err(|e| dev_err("front end options", e))
}

pub fn set_freq_khz(c: &mut Guarded, khz: u32) -> Result<()> {
    c.vendor_out(req::SET_FREQ, 0, 0, &khz.to_be_bytes())
        .map_err(|e| dev_err("set frequency", e))
}

/// How far the LO is off the kHz it was set to (Hz): a signed 24-bit
/// number of kHz after a byte that says how many bits are the fraction.
pub fn freq_delta(c: &mut Guarded) -> Option<f64> {
    let v = c.vendor_in(req::GET_FREQ_DELTA, 0, 0, 4).ok()?;
    let &[bits, lo, mid, hi] = v.as_slice() else {
        return None;
    };
    let n = i32::from_le_bytes([0, lo, mid, hi]) >> 8;
    Some(f64::from(n) * 1000.0 / 2f64.powi(i32::from(bits)))
}

pub fn set_agc(c: &mut Guarded, on: bool, high: bool) -> Result<()> {
    out(c, "AGC", req::SET_AGC, u16::from(on))?;
    if on {
        out(c, "AGC threshold", req::SET_AGC_THRESHOLD, u16::from(high))?;
    }
    Ok(())
}

/// The attenuation of each step of the attenuator (dB). [`DEFAULT_ATT_STEPS`]
/// for a radio that does not list them, or lists something else.
pub fn att_steps(c: &mut Guarded) -> Vec<f32> {
    usable_att_steps(listed_att_steps(c).unwrap_or_default())
}

/// `listed`, or [`DEFAULT_ATT_STEPS`] when it is empty or has no numbers.
pub fn usable_att_steps(listed: Vec<f32>) -> Vec<f32> {
    // the step goes to the radio and the library as 8 bits
    if (1..=256).contains(&listed.len()) && listed.iter().all(|a| a.is_finite()) {
        listed
    } else {
        DEFAULT_ATT_STEPS.to_vec()
    }
}

fn listed_att_steps(c: &mut Guarded) -> Option<Vec<f32>> {
    let n = c.vendor_in(req::GET_ATT_STEPS, 0, 0, 4).ok()?;
    let count = u32::from_le_bytes(n.try_into().ok()?);
    if !(1..=256).contains(&count) {
        return None;
    }
    let len = count as usize * 4;
    let v = c.vendor_in(req::GET_ATT_STEPS, 0, count as u16, len).ok()?;
    let steps: Vec<f32> = v
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    (v.len() == len).then_some(steps)
}

/// `step`: an index in the list of [`att_steps`].
pub fn set_att(c: &mut Guarded, step: u16) -> Result<()> {
    out(c, "attenuator", req::SET_ATT, step)
}

pub fn set_lna(c: &mut Guarded, on: bool) -> Result<()> {
    out(c, "preamp", req::SET_LNA, u16::from(on))
}

pub fn bias_tee_count(c: &mut Guarded) -> i32 {
    match c.vendor_in(req::GET_BIAS_TEE_COUNT, 0, 0, 4) {
        Ok(v) if v.len() == 4 => i32::from_le_bytes([v[0], v[1], v[2], v[3]]),
        _ => 0,
    }
}

pub fn set_bias_tee(c: &mut Guarded, on: bool) -> Result<()> {
    out(c, "antenna power", req::SET_BIAS_TEE, u16::from(on))
}
