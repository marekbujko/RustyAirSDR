// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Radios through SoapySDR: the catch-all for radios this program has no
//! driver of its own for (LimeSDR, USRP, bladeRF, PlutoSDR, ... whatever
//! modules the user installed), and an alternative driver for the ones it
//! has. SoapySDR 0.8 is loaded at run time; it is not shipped. Port of
//! `legacy/core/src/source/source_soapy.cpp`.
//!
//! Receive only: no transmit stream is set up. A gain element that is an RF
//! amplifier (HackRF "AMP") is set off at start and only the user's own
//! switch, or `amp=on` in the arguments, turns it on.
//!
//! Listing asks every module but the network searches (SoapyRemote is
//! given its "no deeper" key), so no device on the network is contacted
//! just by listing; a remote radio is opened by typing its arguments.

pub mod api;
mod feed;
pub mod ffi;
pub mod logic;
pub mod opts;
mod source;
mod stream;

pub use opts::Options;
pub use source::SoapySource;

use std::sync::mpsc::channel;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// A radio SoapySDR found: the argument text that opens it, its name, and
/// the Soapy driver key.
#[derive(Debug, Clone, PartialEq)]
pub struct Radio {
    pub args: String,
    pub name: String,
    pub driver: String,
}

/// How to get SoapySDR.
pub const INSTALL_HINT: &str = rusty_air_sdr_core::maker_lib::here(
    "SoapySDR radios need SoapySDR 0.8 and the module of the radio: install the packages libsoapysdr0.8 and \
     soapysdr0.8-module-<radio> (or soapysdr-module-all), then look for radios again",
    "SoapySDR radios need SoapySDR 0.8 and the module of the radio: run `brew install soapysdr` and install the radio's module, then \
     look for radios again",
    "SoapySDR radios need SoapySDR 0.8 and the module of the radio: install PothosSDR \
     (https://downloads.myriadrf.org/builds/PothosSDR/), then look for radios again",
);

/// True when SoapySDR 0.8 could be loaded.
pub fn available() -> bool {
    api::api().is_some()
}

/// Every module asked, the network searches left out.
fn enumerate() -> Vec<Radio> {
    let Some(a) = api::api() else {
        return Vec::new();
    };
    let mut v: Vec<Radio> = a
        .enumerate("soapy_remote_no_deeper=1")
        .into_iter()
        .filter_map(|kw| {
            let driver = kw.iter().find(|p| p.0 == "driver").map(|p| p.1.clone())?;
            if logic::hidden(&driver) {
                return None;
            }
            Some(Radio {
                args: logic::args_of(&kw),
                name: logic::name_of(&kw),
                driver,
            })
        })
        .collect();
    // the program's own radios first, then the alternatives
    v.sort_by_key(|r| logic::native_alternative(&r.driver));
    let mut names: Vec<String> = v.iter().map(|r| r.name.clone()).collect();
    logic::unique_names(&mut names);
    for (r, n) in v.iter_mut().zip(names) {
        r.name = n;
    }
    v
}

/// The radios the installed modules find; empty when SoapySDR is not
/// installed. Waits at most about one second: a slow module (a USRP search
/// on the network) finishes in the background, and its radios are in the
/// next list.
pub fn list() -> Vec<Radio> {
    static LAST: OnceLock<Mutex<(Vec<Radio>, bool)>> = OnceLock::new();
    let last = LAST.get_or_init(|| Mutex::new((Vec::new(), false)));
    let lock = || last.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut l = lock();
        if l.1 {
            // a search is still running
            return l.0.clone();
        }
        l.1 = true;
    }
    let (tx, rx) = channel();
    let spawned = std::thread::Builder::new()
        .name("rusty-air-sdr-soapy-list".into())
        .spawn(move || {
            let v = enumerate();
            let mut l = LAST
                .get()
                .map(|m| m.lock().unwrap_or_else(|e| e.into_inner()));
            if let Some(l) = l.as_mut() {
                **l = (v.clone(), false);
            }
            let _ = tx.send(v);
        });
    if spawned.is_err() {
        lock().1 = false;
        return Vec::new();
    }
    match rx.recv_timeout(Duration::from_millis(1200)) {
        Ok(v) => v,
        Err(_) => {
            log::info!("SoapySDR: the radio search is slow; its result comes with the next list");
            lock().0.clone()
        }
    }
}
