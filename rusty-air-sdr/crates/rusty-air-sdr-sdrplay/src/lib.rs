// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! SDRplay RSPs (RSP1, RSP1A, RSP1B, RSP2, RSPduo, RSPdx, RSPdx-R2) through
//! SDRplay's own API 3.x, which the user installs from sdrplay.com (a
//! service plus a library, loaded at run time; not shipped). Port of
//! `legacy/core/src/source/source_sdrplay.cpp`.
//!
//! Arguments: `serial=`, `port=0|1|2` (RSP2: antenna A, B, Hi-Z; RSPduo:
//! tuner 1, tuner 2, tuner 1 Hi-Z; RSPdx: antenna A, B, C), `gain=` (dB,
//! 0..the model's top), `bias=on`, `fmnotch=on`, `dabnotch=on`, `ppm=`,
//! `freq=`.
//!
//! The LNA state is the RSPs' RF gain stage (on the RSP1A/1B/dx it also
//! switches their front-end amplifier and pads, inside the API). It is a gain
//! stage like the others, set by the gain slider and the stage sliders.

pub mod api;
mod feed;
pub mod ffi;
pub mod gain;
mod notch;
mod setup;
mod source;

pub use source::{Options, SdrplaySource};

/// A radio the API offers: the driver arguments that open it, and its name.
#[derive(Debug, Clone, PartialEq)]
pub struct Radio {
    pub args: String,
    pub name: String,
}

/// The antenna inputs of the models that have several.
pub fn ports(hw: u8) -> &'static [&'static str] {
    match hw {
        ffi::RSPDUO => &["tuner 1", "tuner 2", "tuner 1 Hi-Z"],
        ffi::RSP2 => &["antenna A", "antenna B", "Hi-Z"],
        ffi::RSPDX | ffi::RSPDX_R2 => &["antenna A", "antenna B", "antenna C"],
        _ => &[],
    }
}

/// The radios this program has open now: (model, serial). The API leaves a
/// selected radio out of its list, so without these the radio that is
/// streaming would show as not found in the picker.
static OPEN: std::sync::Mutex<Vec<(u8, String)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn opened(hw: u8, serial: &str) {
    if let Ok(mut v) = OPEN.lock() {
        v.push((hw, serial.to_owned()));
    }
}

pub(crate) fn closed(serial: &str) {
    if let Ok(mut v) = OPEN.lock()
        && let Some(i) = v.iter().position(|o| o.1 == serial)
    {
        v.remove(i);
    }
}

/// The radios the SDRplay API offers, plus those this program has open (the
/// API does not list them while they are selected); empty when it is not
/// installed or its service does not answer (see [`problem`]).
pub fn list() -> Vec<Radio> {
    let open = OPEN.lock().map(|v| v.clone()).unwrap_or_default();
    let Some(a) = api::api() else {
        return entries(Vec::new(), &open);
    };
    let devs = match a.devices() {
        Ok(d) => d,
        Err(e) => {
            log::warn!("{e}");
            return entries(Vec::new(), &open);
        }
    };
    let mut free = Vec::new();
    for d in devs {
        if d.hwVer == ffi::RSPDUO && d.rspDuoMode & ffi::RSPDUO_SINGLE_TUNER == 0 {
            log::warn!("SDRplay RSPduo {} is in use by another program", d.serial());
            continue;
        }
        free.push((d.hwVer, d.serial()));
    }
    entries(free, &open)
}

/// The picker entries of the free radios and of the ones open here (once
/// each, by serial).
fn entries(free: Vec<(u8, String)>, open: &[(u8, String)]) -> Vec<Radio> {
    let mut all = free;
    for o in open {
        if !all.iter().any(|f| f.1 == o.1) {
            all.push(o.clone());
        }
    }
    let mut v = Vec::new();
    for (hw, serial) in all {
        let name = format!("SDRplay {} {}", api::model(hw), serial)
            .trim()
            .to_owned();
        let p = ports(hw);
        if p.is_empty() {
            v.push(Radio {
                args: format!("serial={serial}"),
                name: name.clone(),
            });
        }
        for (i, port) in p.iter().enumerate() {
            v.push(Radio {
                args: format!("serial={serial},port={i}"),
                name: format!("{name} {port}"),
            });
        }
    }
    v
}

/// Why SDRplay radios cannot be used now, for the messages; None when the
/// API answers (or is not installed at all: then [`install_note`]).
pub fn problem() -> Option<String> {
    api::api().and_then(|a| a.ensure_open().err())
}

/// What to tell the owner of an RSP when the API is missing.
pub fn install_note(name: &str) -> String {
    format!("{name} is connected. {INSTALL_HINT}")
}

/// How to get SDRplay's API.
pub const INSTALL_HINT: &str = rusty_air_sdr_core::maker_lib::here(
    "SDRplay radios run through SDRplay's own API: install it from https://www.sdrplay.com/api/ (it installs libsdrplay_api.so.3 and the sdrplay service), then look for radios again",
    "SDRplay radios run through SDRplay's own API: install it from https://www.sdrplay.com/api/, then look for radios again",
    "SDRplay radios run through SDRplay's own API: install it from https://www.sdrplay.com/api/, then look for radios again",
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_radio_stays_listed() {
        // the API lists nothing while our RSP1B streams
        let v = entries(Vec::new(), &[(ffi::RSP1B, "2405210760".into())]);
        assert_eq!(
            v,
            vec![Radio {
                args: "serial=2405210760".into(),
                name: "SDRplay RSP1B 2405210760".into()
            }]
        );
        // listed once when the API lists it too
        let v = entries(
            vec![(ffi::RSP2, "B".into()), (ffi::RSP1A, "A".into())],
            &[(ffi::RSP1A, "A".into())],
        );
        assert_eq!(v.len(), 4);
        assert_eq!(v[3].args, "serial=A");
    }

    #[test]
    fn open_and_closed() {
        opened(ffi::RSP1B, "T1");
        assert!(OPEN.lock().unwrap().iter().any(|o| o.1 == "T1"));
        closed("T1");
        assert!(!OPEN.lock().unwrap().iter().any(|o| o.1 == "T1"));
    }
}
