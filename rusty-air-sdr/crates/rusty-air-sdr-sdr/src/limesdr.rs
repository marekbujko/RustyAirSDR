// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! LimeSDR (LimeSDR-USB, Mini, Mini 2.0) through the LimeSuite library: the
//! driver is the crate `rusty-air-sdr-lime` (it holds the FFI); this is its
//! place among the drivers. Arguments: `serial=`, `port=LNAL|LNAH|LNAW`,
//! `lib=limesuite|limesuiteng`, `rate=`, `gain=`, `freq=`, `ppm=`,
//! `extref=` (Hz), `cal=off`, `scan=on`.

use crate::DeviceInfo;
use crate::args::Args;
use rusty_air_sdr_core::Result;
pub use rusty_air_sdr_lime::{INSTALL_HINT, LimeSource, install_note, problem};

pub fn list() -> Vec<DeviceInfo> {
    rusty_air_sdr_lime::list().into_iter().map(|r| DeviceInfo { driver: "limesdr".into(), args: r.args, name: r.name }).collect()
}

pub fn open(a: &Args, rate: f64) -> Result<LimeSource> {
    let o = rusty_air_sdr_lime::Options {
        serial: a.str_or("serial", "").to_owned(),
        port: a.str_or("port", "").to_owned(),
        lib: a.str_or("lib", "").to_owned(),
        rate: a.num("rate")?,
        gain_db: a.num("gain")?,
        center: a.num("freq")?,
        ppm: a.num_or("ppm", 0.0)?,
        ext_ref: a.num("extref")?,
        calibrate: a.flag_or("cal", true)?,
        scan: a.flag_or("scan", false)?,
    };
    LimeSource::open(&o, rate)
}

#[cfg(test)]
mod tests {
    /// Without the library (as in CI) or without a radio: a clear error, no crash.
    #[test]
    fn opening_without_a_radio_fails_cleanly() {
        let e = crate::open("limesdr", "serial=1D40CA8B2ED29A,port=LNAW", 2.4e6).err().expect("no LimeSDR here");
        assert!(e.to_string().contains("LimeS"), "{e}");
        assert!(crate::drivers().contains(&"limesdr"));
    }
}
