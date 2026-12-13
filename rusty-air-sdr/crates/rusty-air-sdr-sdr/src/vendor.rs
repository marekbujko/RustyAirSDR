// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Lab and specialist receivers through their makers' libraries: the
//! drivers are the crate `rusty-air-sdr-vendor` (it holds the FFI); this is
//! their place among the drivers.

use crate::DeviceInfo;
pub use rusty_air_sdr_vendor::{DRIVERS, open};

/// The radios of the makers' libraries that are installed.
pub fn list() -> Vec<DeviceInfo> {
    rusty_air_sdr_vendor::list()
        .into_iter()
        .map(|r| DeviceInfo {
            driver: r.driver.into(),
            args: r.args,
            name: r.name,
        })
        .collect()
}
