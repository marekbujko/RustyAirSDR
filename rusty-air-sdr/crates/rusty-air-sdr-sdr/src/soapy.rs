// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Radios through SoapySDR: the driver is the crate `rusty-air-sdr-soapy`
//! (it holds the FFI); this is its place among the drivers. The argument
//! text is SoapySDR's own device arguments ("driver=lime,serial=1D3AC")
//! with `rate=`, `gain=`, `freq=`, `ppm=`, `antenna=`, `bias=on`, `amp=on`,
//! `channel=`, `bw=` among them.

use crate::DeviceInfo;
use rusty_air_sdr_core::Result;
pub use rusty_air_sdr_soapy::{INSTALL_HINT, Options, SoapySource, available};

/// The radios the installed SoapySDR modules find (empty when SoapySDR is
/// not installed). Radios this program drives itself come last, named
/// "... via SoapySDR", as the other driver to choose.
pub fn list() -> Vec<DeviceInfo> {
    rusty_air_sdr_soapy::list()
        .into_iter()
        .map(|r| DeviceInfo {
            driver: "soapy".into(),
            args: r.args,
            name: r.name,
        })
        .collect()
}

/// `args` is the raw text: SoapySDR's keys keep their case.
pub fn open(args: &str, rate: f64) -> Result<SoapySource> {
    SoapySource::open(&Options::parse(args)?, rate)
}
