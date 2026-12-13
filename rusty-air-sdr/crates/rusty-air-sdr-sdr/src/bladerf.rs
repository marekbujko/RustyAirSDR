// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Nuand bladeRF 1 and 2.0 through libbladeRF: the driver is the crate
//! `rusty-air-sdr-bladerf` (it holds the FFI); this is its place among the
//! drivers. Arguments: `serial=`, `port=0|1`, `rate=`, `gain=`,
//! `gainmode=`, `freq=`, `bias=on`, `xb200=on`, `fpga=`, `ppm=`.

use crate::DeviceInfo;
use crate::args::Args;
use crate::usb;
use rusty_air_sdr_bladerf as blade;
pub use rusty_air_sdr_bladerf::{BladeRfSource, INSTALL_HINT};
use rusty_air_sdr_core::{Error, Result};

/// The radios libbladeRF offers; when it is not installed, the bladeRFs
/// on USB, listed so that choosing one tells what is missing.
pub fn list() -> Vec<DeviceInfo> {
    if blade::installed() {
        return blade::list()
            .into_iter()
            .map(|r| DeviceInfo {
                driver: "bladerf".into(),
                args: r.args,
                name: r.name,
            })
            .collect();
    }
    usb::find(&blade::USB_IDS)
        .into_iter()
        .map(|f| DeviceInfo {
            driver: "bladerf".into(),
            args: "missing=1".into(),
            name: format!(
                "{} (needs libbladeRF)",
                if f.product.is_empty() {
                    "bladeRF"
                } else {
                    &f.product
                }
            ),
        })
        .collect()
}

pub fn open(a: &Args, rate: f64) -> Result<BladeRfSource> {
    let mode = a.str_or("gainmode", "");
    let o = blade::Options {
        serial: a.str_or("serial", "").to_owned(),
        port: a.num_or("port", 0.0)?.clamp(0.0, 1.0) as usize,
        rate: a.num("rate")?,
        gain_db: a.num("gain")?,
        gain_mode: if mode.is_empty() {
            None
        } else {
            Some(blade::gain_mode(mode).ok_or_else(|| {
                Error::Format(format!(
                    "bladeRF: gainmode={mode} is not one of manual, agc, slow, fast, hybrid"
                ))
            })?)
        },
        center: a.num("freq")?,
        bias: a.flag_or("bias", false)?,
        xb200: a.flag_or("xb200", false)?,
        fpga: a.get("fpga").map(str::to_owned),
        ppm: a.num_or("ppm", 0.0)?,
    };
    BladeRfSource::open(&o, rate)
}
