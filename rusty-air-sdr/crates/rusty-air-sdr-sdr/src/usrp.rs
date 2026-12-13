// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Ettus USRPs through UHD: the driver is the crate `rusty-air-sdr-uhd`
//! (it holds the FFI); this is its place among the drivers. Our arguments:
//! `channel=`, `antenna=`, `rate=`, `gain=`, `freq=`, `bw=`, `ppm=`,
//! `wire=sc16|sc8`, `clock=`, `time=`. Every other `key=value` is UHD's own
//! device argument (`serial=`, `addr=`, `type=` ...) and passes through.

use crate::DeviceInfo;
use crate::args::Args;
use rusty_air_sdr_core::{Error, Result};
pub use rusty_air_sdr_uhd::{INSTALL_HINT, UsrpSource, install_note};

/// The keys this driver reads; the others go to UHD.
const OURS: [&str; 10] = [
    "channel", "antenna", "rate", "gain", "freq", "bw", "ppm", "wire", "clock", "time",
];

/// The USB USRPs UHD finds (empty when UHD is not installed).
pub fn list() -> Vec<DeviceInfo> {
    rusty_air_sdr_uhd::list()
        .into_iter()
        .map(|r| DeviceInfo {
            driver: "usrp".into(),
            args: r.args,
            name: r.name,
        })
        .collect()
}

pub fn options(a: &Args) -> Result<rusty_air_sdr_uhd::Options> {
    let wire = a.str_or("wire", "sc16").to_ascii_lowercase();
    if wire != "sc16" && wire != "sc8" {
        return Err(Error::Format(format!(
            "argument wire={wire} is not sc16 or sc8"
        )));
    }
    Ok(rusty_air_sdr_uhd::Options {
        device: a
            .pairs()
            .iter()
            .filter(|(k, v)| !OURS.contains(&k.as_str()) && k != "host" && !v.is_empty())
            .cloned()
            .collect(),
        channel: a.num_or("channel", 0.0)?.clamp(0.0, 31.0) as usize,
        antenna: a.str_or("antenna", "").to_owned(),
        rate: a.num("rate")?,
        gain_db: a.num("gain")?,
        center: a.num("freq")?,
        bandwidth: a.num("bw")?,
        ppm: a.num_or("ppm", 0.0)?,
        wire,
        clock: a.str_or("clock", "").to_ascii_lowercase(),
        time: a.str_or("time", "").to_ascii_lowercase(),
    })
}

pub fn open(a: &Args, rate: f64) -> Result<UsrpSource> {
    // a bare address ("192.168.10.2") is the network USRP's addr
    let mut o = options(a)?;
    if let Some(h) = a.get("host") {
        o.device.push(("addr".into(), h.to_owned()));
    }
    UsrpSource::open(&o, rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uhd_arguments_pass_through() {
        let a = Args::parse(
            "serial=30C6B1F, channel=1, antenna=TX/RX, gain=40, wire=sc8, recv_frame_size=8000",
        );
        let o = options(&a).unwrap();
        assert_eq!(
            o.device,
            vec![
                ("serial".into(), "30C6B1F".into()),
                ("recv_frame_size".into(), "8000".into())
            ]
        );
        assert_eq!(
            (o.channel, o.antenna.as_str(), o.gain_db, o.wire.as_str()),
            (1, "TX/RX", Some(40.0), "sc8")
        );
        assert!(options(&Args::parse("wire=sc12")).is_err());
    }
}
