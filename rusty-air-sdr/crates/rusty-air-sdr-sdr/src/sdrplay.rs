// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! SDRplay RSPs through SDRplay's own API: the driver is the crate
//! `rusty-air-sdr-sdrplay` (it holds the FFI); this is its place among the
//! drivers. Arguments: `serial=`, `port=0|1|2`, `rate=`, `gain=`, `freq=`,
//! `bias=on`, `fmnotch=on`, `dabnotch=on`, `ppm=`.

use crate::DeviceInfo;
use crate::args::Args;
use rusty_air_sdr_core::Result;
pub use rusty_air_sdr_sdrplay::{INSTALL_HINT, SdrplaySource, install_note, problem};

/// The radios the API offers (empty when it is not installed).
pub fn list() -> Vec<DeviceInfo> {
    rusty_air_sdr_sdrplay::list()
        .into_iter()
        .map(|r| DeviceInfo {
            driver: "sdrplay".into(),
            args: r.args,
            name: r.name,
        })
        .collect()
}

pub fn open(a: &Args, rate: f64) -> Result<SdrplaySource> {
    let o = rusty_air_sdr_sdrplay::Options {
        serial: a.str_or("serial", "").to_owned(),
        port: a.num_or("port", 0.0)?.clamp(0.0, 2.0) as usize,
        rate: a.num("rate")?,
        gain_db: a.num("gain")?,
        center: a.num("freq")?,
        bias: a.flag_or("bias", false)?,
        fm_notch: a.flag_or("fmnotch", false)?,
        dab_notch: a.flag_or("dabnotch", false)?,
        ppm: a.num_or("ppm", 0.0)?,
    };
    SdrplaySource::open(&o, rate)
}
