// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The argument text of a SoapySDR radio: SoapySDR's own device arguments
//! ("driver=lime,serial=1D3AC", "driver=remote,remote=tcp://host") with this
//! driver's options among them (`rate=`, `gain=`, `freq=`, `ppm=`,
//! `antenna=`, `bias=on`, `amp=on`, `channel=`, `bw=`).

use crate::logic;
use rusty_air_sdr_core::{Error, Result};

/// What the argument text asks for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Options {
    /// The text SoapySDR makes the device from.
    pub dev_args: String,
    pub rate: Option<f64>,
    pub gain_db: Option<f64>,
    pub center: Option<f64>,
    pub ppm: f64,
    pub antenna: Option<String>,
    pub bias: bool,
    /// The RF amplifier on at start: only when the user wrote `amp=on`.
    pub amp: bool,
    pub channel: usize,
    pub bw: Option<f64>,
}

fn num(k: &str, v: &str) -> Result<f64> {
    let t = v.trim();
    let (t, mul) = match t.char_indices().last() {
        Some((i, 'k' | 'K')) => (&t[..i], 1e3),
        Some((i, 'm' | 'M')) => (&t[..i], 1e6),
        Some((i, 'g' | 'G')) => (&t[..i], 1e9),
        _ => (t, 1.0),
    };
    t.trim()
        .parse::<f64>()
        .map(|x| x * mul)
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| Error::Format(format!("argument {k}={v} is not a number")))
}

fn flag(k: &str, v: &str) -> Result<bool> {
    match v.to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Ok(true),
        "0" | "off" | "false" | "no" => Ok(false),
        _ => Err(Error::Format(format!("argument {k}={v} is not on or off"))),
    }
}

impl Options {
    pub fn parse(text: &str) -> Result<Options> {
        let (dev_args, own) = logic::split_args(text);
        let mut o = Options {
            dev_args,
            ..Default::default()
        };
        for (k, v) in own {
            if v.is_empty() {
                continue;
            }
            match k.as_str() {
                "rate" => o.rate = Some(num(&k, &v)?),
                "gain" => o.gain_db = Some(num(&k, &v)?),
                "freq" => o.center = Some(num(&k, &v)?),
                "ppm" => o.ppm = num(&k, &v)?,
                "antenna" => o.antenna = Some(v),
                "bias" => o.bias = flag(&k, &v)?,
                "amp" => o.amp = flag(&k, &v)?,
                "channel" => o.channel = num(&k, &v)?.max(0.0) as usize,
                "bw" => o.bw = Some(num(&k, &v)?),
                _ => {}
            }
        }
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_own_keys_and_keeps_device_args() {
        let o = Options::parse("driver=remote,remote=tcp://10.0.0.2:55132,remote:driver=lime,rate=2.4M,amp=on,freq=433.92M").unwrap();
        assert_eq!(
            o.dev_args,
            "driver=remote,remote=tcp://10.0.0.2:55132,remote:driver=lime"
        );
        assert_eq!(o.rate, Some(2.4e6));
        assert_eq!(o.center, Some(433.92e6));
        assert!(o.amp && !o.bias);
        assert!(Options::parse("driver=x,gain=lots").is_err());
        // the amp is off unless the user wrote amp=on
        assert!(!Options::parse("driver=hackrf").unwrap().amp);
    }
}
