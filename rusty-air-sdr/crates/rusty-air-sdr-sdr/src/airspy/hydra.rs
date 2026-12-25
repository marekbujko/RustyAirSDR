// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! HydraSDR RFOne over USB without libhydrasdr. The RFOne is the Airspy
//! R2's successor by its designers and keeps the Airspy's vendor requests,
//! so [`super::AirspySource`] drives it with [`Board::HydraSdr`]. What
//! differs, from the open-source host library (`hydrasdr_commands.h`,
//! `hydrasdr_shared.c`, `hydrasdr_rfone.c` of github.com/hydrasdr/rfone_host,
//! MIT, Benjamin Vernoux; no code is copied):
//!
//! - USB id 38af:0001, or the Airspy's 1d50:60a1 with firmware before
//!   1.0.2: those tell themselves apart by the serial text ("HYDRASDR SN:");
//! - the frequency is 64 bits;
//! - antenna power has a request of its own, on the ANT input only;
//! - three RF inputs (`port=ant|cable1|cable2`);
//! - newer firmware lists its capabilities, the ADC format of each rate and
//!   filter bandwidths. Only 12-bit real rates (the Airspy's format) are
//!   used here; the vendor library driver (`libhydrasdr`) does the others.
//!
//! Receive only: the RFOne cannot transmit, and it has no RF amplifier
//! switch (its LNA is a gain stage).

use super::{Board, dev_err};
use crate::guard::{self, Guarded, Rules};
use crate::usb::Found;
use rusty_air_sdr_core::{Error, Result};

/// Both ids of the RFOne; 1d50:60a1 is also the Airspy's (see [`is_hydra`]).
pub const IDS: [(u16, u16); 2] = [(0x38af, 0x0001), (0x1d50, 0x60a1)];

pub const SET_RF_BIAS: u8 = 20;
pub const SET_RF_PORT: u8 = 28;
pub const GET_CAPABILITIES: u8 = 29;
pub const SET_BANDWIDTH: u8 = 30;
pub const GET_BANDWIDTHS: u8 = 31;

/// Capability bits (word 0 of GET_CAPABILITIES).
pub const CAP_BANDWIDTH: u32 = 1 << 18;
pub const CAP_EXTENDED_SAMPLERATES: u32 = 1 << 21;

/// The RF inputs, by number.
pub const PORTS: [&str; 3] = ["ANT", "CABLE1", "CABLE2"];

/// A found device is a HydraSDR: its own id, or the Airspy id with a
/// HydraSDR serial text.
pub fn is_hydra(f: &Found) -> bool {
    is_hydra_id(f.vid, f.pid, &f.serial)
}

pub fn is_hydra_id(vid: u16, pid: u16, serial: &str) -> bool {
    (vid, pid) == IDS[0]
        || ((vid, pid) == IDS[1] && serial.to_ascii_uppercase().starts_with("HYDRASDR"))
}

/// The HydraSDRs connected now.
pub fn find() -> Vec<Found> {
    crate::usb::find(&IDS)
        .into_iter()
        .filter(is_hydra)
        .collect()
}

/// `port=`: a number 0..2 or a name (ant, cable1, cable2).
pub fn parse_port(s: &str) -> Result<u8> {
    let t = s.trim();
    if let Some(i) = PORTS.iter().position(|p| p.eq_ignore_ascii_case(t)) {
        return Ok(i as u8);
    }
    match t.parse::<u8>() {
        Ok(n) if usize::from(n) < PORTS.len() => Ok(n),
        _ => Err(Error::Format(format!(
            "HydraSDR: port={t} is not an input (ant, cable1 or cable2)"
        ))),
    }
}

fn word(v: &[u8]) -> Option<u32> {
    (v.len() >= 4).then(|| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
}

/// The capability word; 0 when the firmware is older than the request.
pub fn capabilities(c: &mut Guarded) -> u32 {
    c.vendor_in(GET_CAPABILITIES, 0, 0, 4)
        .ok()
        .and_then(|v| word(&v))
        .unwrap_or(0)
}

/// The sample rates as the radio lists them, with 0 in place of a rate
/// whose samples are not 12-bit real (so that the indices stay the radio's).
pub fn usable_rates(c: &mut Guarded, caps: u32) -> Result<Vec<u32>> {
    let mut rates = super::proto::listed_samplerates(c)?;
    if caps & CAP_EXTENDED_SAMPLERATES == 0 || rates.is_empty() {
        return Ok(rates);
    }
    // 8 bytes a rate: rate (u32), ADC bits, data format (0 = raw ADC), 2 reserved
    let n = rates.len();
    let info = c
        .vendor_in(super::req::GET_SAMPLERATES, 1, n as u16, n * 8)
        .map_err(|e| dev_err("sample rate formats", e))?;
    for (r, e) in rates.iter_mut().zip(info.chunks_exact(8)) {
        if e[4] != 12 || e[5] != 0 {
            log::info!(
                "HydraSDR: {} sps sends {}-bit samples in format {}: left to libhydrasdr",
                *r,
                e[4],
                e[5]
            );
            *r = 0;
        }
    }
    if info.len() < n * 8 {
        // a short answer: trust only the rates it described
        for r in rates.iter_mut().skip(info.len() / 8) {
            *r = 0;
        }
    }
    if rates.iter().all(|&r| r == 0) {
        return Err(Error::Device(
            "HydraSDR: this firmware sends no 12-bit real sample rate; choose the radio's \
             \"HydraSDR library\" entry (libhydrasdr) instead"
                .into(),
        ));
    }
    Ok(rates)
}

/// The RF input. The radio answers 1 when it took it.
pub fn set_port(c: &mut Guarded, port: u8) -> Result<()> {
    match super::proto::set(c, "RF input", SET_RF_PORT, u16::from(port))? {
        1 => Ok(()),
        n => Err(dev_err("RF input", format!("the radio refused it ({n})"))),
    }
}

/// The filter bandwidths the firmware lists (empty on older firmware).
pub fn bandwidths(c: &mut Guarded) -> Vec<u32> {
    let Some(n) = c
        .vendor_in(GET_BANDWIDTHS, 0, 0, 4)
        .ok()
        .and_then(|v| word(&v))
    else {
        return Vec::new();
    };
    let n = n.min(32) as usize;
    if n == 0 {
        return Vec::new();
    }
    c.vendor_in(GET_BANDWIDTHS, 0, n as u16, n * 4)
        .map(|v| v.chunks_exact(4).filter_map(word).collect())
        .unwrap_or_default()
}

/// The bandwidth that the host library picks: the narrowest filter that
/// passes the whole rate, as its index in the list of the radio.
pub fn bandwidth_for(c: &mut Guarded, caps: u32, rate: u32) -> Option<u16> {
    if caps & CAP_BANDWIDTH == 0 {
        return None;
    }
    let wide_enough = bandwidths(c).into_iter().enumerate();
    wide_enough
        .filter(|&(_, b)| b >= rate)
        .min_by_key(|&(_, b)| b)
        .map(|(i, _)| i as u16)
}

/// Only once the receiver is on: the firmware sets a bandwidth of its own
/// then. It has that one when this fails, so it is no error.
pub fn set_bandwidth(c: &mut Guarded, index: u16) {
    if let Err(e) = super::proto::set(c, "filter bandwidth", SET_BANDWIDTH, index) {
        log::warn!("{}", Board::HydraSdr.relabel(e));
    }
}

impl Board {
    /// What may be sent to this radio.
    pub fn rules(self) -> &'static Rules {
        match self {
            Board::Airspy => &guard::AIRSPY,
            Board::HydraSdr => &guard::HYDRASDR,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Board::Airspy => "Airspy",
            Board::HydraSdr => "HydraSDR",
        }
    }

    /// The first part of the gain stage keys ("airspy.lna").
    pub fn family(self) -> &'static str {
        match self {
            Board::Airspy => "airspy",
            Board::HydraSdr => "hydrasdr",
        }
    }

    /// The protocol's messages say "Airspy:"; a HydraSDR's say its name.
    pub fn relabel(self, e: Error) -> Error {
        match (self, e) {
            (Board::HydraSdr, Error::Device(m)) => {
                Error::Device(m.replacen("Airspy:", "HydraSDR:", 1))
            }
            (_, e) => e,
        }
    }
}
