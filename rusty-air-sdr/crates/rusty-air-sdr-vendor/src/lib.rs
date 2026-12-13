// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Lab and specialist receivers through their makers' own libraries, which
//! the user installs (each loaded at run time; none is shipped). Ports of
//! the matching `legacy/core/src/source/source_*.cpp` drivers.
//!
//! Every driver here is receive only and switches no amplifier or preamp
//! by itself: only `preamp=on` in the radio's arguments or the user's own
//! amp switch does. A missing library, a refused call or a radio that stops
//! answering gives an error, never a crash.

pub mod feed;
pub mod g33ddc;
pub mod load;
pub mod native;
pub mod perseus;
pub mod rsa;
pub mod signalhound;

/// A radio a library offers: the driver key and arguments that open it,
/// and its name for the picker.
#[derive(Debug, Clone, PartialEq)]
pub struct Radio {
    pub driver: &'static str,
    pub args: String,
    pub name: String,
}

/// The radios of every library here that is installed.
pub fn list() -> Vec<Radio> {
    let mut v = Vec::new();
    v.extend(perseus::list());
    v.extend(rsa::list());
    v.extend(signalhound::list());
    v.extend(g33ddc::list());
    v
}

/// The driver keys of this crate.
pub const DRIVERS: &[&str] = &["perseus", "rsa", "signalhound-bb", "signalhound-sp", "signalhound-sm", "g33ddc"];

use rusty_air_sdr_core::{Error, Result, Source};

/// The `key=value,key=value` driver arguments.
pub struct Args(Vec<(String, String)>);

impl Args {
    pub fn parse(text: &str) -> Args {
        Args(
            text.split(',')
                .filter_map(|p| {
                    let p = p.trim();
                    (!p.is_empty()).then(|| match p.split_once('=') {
                        Some((k, v)) => (k.trim().to_lowercase(), v.trim().to_owned()),
                        None => (p.to_lowercase(), "on".to_owned()),
                    })
                })
                .collect(),
        )
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    pub fn num(&self, key: &str) -> Result<Option<f64>> {
        self.get(key)
            .map(|v| v.parse::<f64>().map_err(|_| Error::Format(format!("{key}={v} is not a number"))))
            .transpose()
    }
    pub fn num_or(&self, key: &str, default: f64) -> Result<f64> {
        Ok(self.num(key)?.unwrap_or(default))
    }
    pub fn flag_or(&self, key: &str, default: bool) -> Result<bool> {
        match self.get(key) {
            None => Ok(default),
            Some("on" | "1" | "true" | "yes") => Ok(true),
            Some("off" | "0" | "false" | "no") => Ok(false),
            Some(v) => Err(Error::Format(format!("{key}={v}: use on or off"))),
        }
    }
}

/// Opens a radio of this crate by its driver key and arguments.
pub fn open(driver: &str, args: &str, rate: f64) -> Result<Box<dyn Source>> {
    let a = Args::parse(args);
    Ok(match driver {
        "perseus" => Box::new(perseus::PerseusSource::open(&perseus::Options::from_args(&a)?, rate)?),
        "rsa" => Box::new(rsa::RsaSource::open(&rsa::Options::from_args(&a)?, rate)?),
        "signalhound-bb" | "signalhound-sp" | "signalhound-sm" => {
            let fam = match driver {
                "signalhound-bb" => signalhound::Family::Bb,
                "signalhound-sp" => signalhound::Family::Sp,
                _ => signalhound::Family::Sm,
            };
            Box::new(signalhound::SignalHoundSource::open(fam, &signalhound::Options::from_args(&a)?, rate)?)
        }
        "g33ddc" => Box::new(g33ddc::G33Source::open(&g33ddc::Options::from_args(&a)?, rate)?),
        _ => return Err(Error::Unsupported(format!("radio driver \"{driver}\""))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args() {
        let a = Args::parse("index=1, preamp, atten=20,dither=off");
        assert_eq!(a.num_or("index", 0.0).unwrap(), 1.0);
        assert!(a.flag_or("preamp", false).unwrap());
        assert!(!a.flag_or("dither", true).unwrap());
        assert!(a.flag_or("presel", true).unwrap());
        assert!(Args::parse("rate=x").num("rate").is_err());
    }

    #[test]
    fn no_library_no_crash() {
        if !list().is_empty() {
            return;
        }
        for d in DRIVERS {
            assert!(open(d, "", 1e6).is_err(), "{d}");
        }
    }
}
