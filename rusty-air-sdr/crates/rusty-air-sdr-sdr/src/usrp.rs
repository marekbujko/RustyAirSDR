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

/// The USB ids of the B2xx (UHD's b200_iface.hpp): Ettus B200/B210 and the
/// minis, and the NI-branded B200/B210.
pub const B2XX_USB_IDS: [(u16, u16); 6] = [
    (0x2500, 0x0020),
    (0x2500, 0x0021),
    (0x2500, 0x0022),
    (0x2500, 0x0023),
    (0x3923, 0x7813),
    (0x3923, 0x7814),
];

/// The USB USRPs UHD finds. A B2xx that is plugged in but that UHD did not
/// find (UHD not installed, its firmware image not found, or in use by
/// another program) is listed with that said, so that opening it tells why.
pub fn list() -> Vec<DeviceInfo> {
    let mut v: Vec<DeviceInfo> = rusty_air_sdr_uhd::list()
        .into_iter()
        .map(|r| DeviceInfo {
            driver: "usrp".into(),
            args: r.args,
            name: r.name,
        })
        .collect();
    if v.is_empty() {
        let uhd = rusty_air_sdr_uhd::api::api().is_some();
        for f in crate::usb::find(&B2XX_USB_IDS) {
            let model = match (f.vid, f.pid) {
                (0x3923, 0x7814) => "USRP B210",
                (0x3923, 0x7813) => "USRP B200",
                (_, 0x0021) => "USRP B200mini",
                (_, 0x0022 | 0x0023) => "USRP B205mini",
                _ => "USRP B200/B210",
            };
            v.push(DeviceInfo {
                driver: "usrp".into(),
                args: if f.serial.is_empty() {
                    "type=b200".into()
                } else {
                    format!("type=b200,serial={}", f.serial)
                },
                name: if uhd {
                    format!("{model} (UHD cannot load it: firmware images missing, or in use)")
                } else {
                    format!("{model} (needs UHD)")
                },
            });
        }
    }
    v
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
    UsrpSource::open(&o, rate).map_err(|e| match e {
        // UHD's search skips a B2xx whose firmware image it cannot find and
        // only says so in its log: with one plugged in, say what is missing
        Error::Device(t)
            if t.to_ascii_lowercase().contains("no devices found")
                && !o.device.iter().any(|(k, _)| k == "addr" || k == "resource")
                && !crate::usb::find(&B2XX_USB_IDS).is_empty() =>
        {
            Error::Device(format!(
                "{} (UHD sees no B2xx although one is plugged in; if it is not in use by another program, \
                 its firmware image is the likely cause)",
                rusty_air_sdr_uhd::images::missing_note()
            ))
        }
        e => e,
    })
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
