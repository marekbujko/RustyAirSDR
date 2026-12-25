// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The library's functions, its loading and the device list.

use crate::Radio;
use crate::load;
use rusty_air_sdr_core::{Error, Result};
use std::ffi::{CStr, c_char, c_int};
use std::sync::{Mutex, MutexGuard, OnceLock};
pub(super) const TOP_RATE: f64 = 56e6;
pub(super) const TOP_BW: f64 = 40e6;
pub(super) const RATE_STEPS: u32 = 13;
pub(super) const REF_TOP_DBM: f64 = 30.0;
/// Beyond 75 dB (-45 dBm) the analyser adds no sensitivity, only level.
pub const GAIN_MAX_DB: f64 = 75.0;
/// sqrt(0.05): 0 dBm into 50 ohm, as the API counts its volts.
pub(super) const ZERO_DBM_AMP: f64 = 0.223_606_797_749_978_96;
pub(super) const NO_ERROR: c_int = 0;
pub(super) const ERR_BW_RANGE: c_int = 1303;
pub(super) const MAX_DEV: usize = 20;
pub(super) const SERIAL_LEN: usize = 100;
pub(super) const TYPE_LEN: usize = 20;
pub(super) const STATUS_LOST: u32 = (1 << 1) | (1 << 3) | (1 << 5);

/// `IQSTREAM_GetIQData`'s block information.
#[repr(C)]
pub(super) struct IqInfo {
    pub(super) timestamp: u64,
    pub(super) trigger_count: c_int,
    pub(super) trigger_indices: *mut c_int,
    pub(super) scale_factor: f64,
    pub(super) acq_status: u32,
}

pub(super) type FnVoid = unsafe extern "C" fn() -> c_int;
pub(super) type FnSetD = unsafe extern "C" fn(f64) -> c_int;
pub(super) type FnGetD = unsafe extern "C" fn(*mut f64) -> c_int;

pub(super) struct Api {
    pub(super) _lib: libloading::Library,
    pub(super) err_string: unsafe extern "C" fn(c_int) -> *const c_char,
    pub(super) search: unsafe extern "C" fn(*mut c_int, *mut c_int, *mut [c_char; SERIAL_LEN], *mut [c_char; TYPE_LEN]) -> c_int,
    pub(super) connect: unsafe extern "C" fn(c_int) -> c_int,
    pub(super) disconnect: FnVoid,
    pub(super) run: FnVoid,
    pub(super) stop: FnVoid,
    pub(super) stream_start: FnVoid,
    pub(super) stream_stop: FnVoid,
    pub(super) set_center: FnSetD,
    pub(super) set_ref: FnSetD,
    pub(super) get_ref: Option<FnGetD>,
    pub(super) set_bw: FnSetD,
    pub(super) set_preamp: Option<unsafe extern "C" fn(bool) -> c_int>,
    pub(super) acq_params: unsafe extern "C" fn(*mut f64, *mut f64) -> c_int,
    pub(super) out_config: unsafe extern "C" fn(c_int, c_int) -> c_int,
    pub(super) buf_size: unsafe extern "C" fn(*mut c_int) -> c_int,
    pub(super) get_iq: unsafe extern "C" fn(*mut f32, *mut c_int, *mut IqInfo) -> c_int,
}

/// The library talks to one device at a time: its calls take turns here,
/// and the connection is kept here.
pub(super) struct Conn {
    pub(super) connected: String,
    pub(super) streaming: bool,
    pub(super) known: Vec<(String, String)>,
}

pub(super) static CONN: Mutex<Conn> = Mutex::new(Conn { connected: String::new(), streaming: false, known: Vec::new() });

pub(super) fn conn() -> MutexGuard<'static, Conn> {
    CONN.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn lib_names() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(d) = std::env::var("RUSTY_AIR_SDR_RSA_DIR") {
        v.push(format!("{d}/{}", if cfg!(windows) { "RSA_API.dll" } else { "libRSA_API.so" }));
    }
    if cfg!(windows) {
        v.push("C:\\Tektronix\\RSA_API\\lib\\x64\\RSA_API.dll".into());
        v.push("RSA_API.dll".into());
    } else {
        for d in ["/opt/tektronix/RSA_API/lib/", "/usr/local/lib/", "/usr/lib/", ""] {
            v.push(format!("{d}libRSA_API.so"));
        }
    }
    v
}

pub(super) const ENV: &str = "RUSTY_AIR_SDR_RSA_LIB";

pub(super) fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        // (on Windows the library finds the DLLs beside it, RSA300API.dll
        // and the others, when it is loaded by its full path)
        let (lib, name) = load::open(ENV, &lib_names()).ok()?;
        macro_rules! req {
            ($n:literal) => {
                // SAFETY: the symbol has this signature in the RSA API (V2)
                match unsafe { load::sym(&lib, $n) } {
                    Some(f) => f,
                    None => {
                        log::warn!("{name} lacks {}", String::from_utf8_lossy($n));
                        return None;
                    }
                }
            };
        }
        Some(Api {
            err_string: req!(b"DEVICE_GetErrorString"),
            search: req!(b"DEVICE_Search"),
            connect: req!(b"DEVICE_Connect"),
            disconnect: req!(b"DEVICE_Disconnect"),
            run: req!(b"DEVICE_Run"),
            stop: req!(b"DEVICE_Stop"),
            stream_start: req!(b"IQSTREAM_Start"),
            stream_stop: req!(b"IQSTREAM_Stop"),
            set_center: req!(b"CONFIG_SetCenterFreq"),
            set_ref: req!(b"CONFIG_SetReferenceLevel"),
            set_bw: req!(b"IQSTREAM_SetAcqBandwidth"),
            acq_params: req!(b"IQSTREAM_GetAcqParameters"),
            out_config: req!(b"IQSTREAM_SetOutputConfiguration"),
            buf_size: req!(b"IQSTREAM_GetIQDataBufferSize"),
            get_iq: req!(b"IQSTREAM_GetIQData"),
            // SAFETY: as above
            get_ref: unsafe { load::sym(&lib, b"CONFIG_GetReferenceLevel") },
            // SAFETY: as above
            set_preamp: unsafe { load::sym(&lib, b"CONFIG_SetRFPreampEnable") },
            _lib: lib,
        })
    })
    .as_ref()
}

impl Api {
    pub(super) fn text(&self, s: c_int) -> String {
        // SAFETY: the library returns a static string or null
        let p = unsafe { (self.err_string)(s) };
        let t = if p.is_null() {
            String::new()
        } else {
            // SAFETY: as above
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        };
        format!("{} ({s})", if t.is_empty() { "error" } else { &t })
    }

    /// (under CONN) the devices: (type, serial, id).
    pub(super) fn search_ids(&self) -> Vec<(String, String, c_int)> {
        let mut n: c_int = 0;
        let mut ids = [0 as c_int; MAX_DEV];
        let mut serials = vec![[0 as c_char; SERIAL_LEN]; MAX_DEV];
        let mut types = vec![[0 as c_char; TYPE_LEN]; MAX_DEV];
        // SAFETY: the arrays hold MAX_DEV entries of the manual's sizes
        if unsafe { (self.search)(&mut n, ids.as_mut_ptr(), serials.as_mut_ptr(), types.as_mut_ptr()) } != NO_ERROR {
            return Vec::new();
        }
        (0..(n.max(0) as usize).min(MAX_DEV))
            .map(|i| (text(&types[i]), text(&serials[i]), ids[i]))
            .filter(|t| !t.1.is_empty())
            .collect()
    }

    /// (under CONN) connects to `serial` unless it already is.
    pub(super) fn connect_to(&self, c: &mut Conn, serial: &str) -> Result<()> {
        if c.connected == serial && !serial.is_empty() {
            return Ok(());
        }
        if !c.connected.is_empty() {
            // SAFETY: a plain call; another device is let go of first
            unsafe { (self.disconnect)() };
            c.connected.clear();
        }
        let found = self.search_ids();
        let Some(d) = found.iter().find(|d| serial.is_empty() || d.1 == serial) else {
            return Err(Error::Device(format!("Tektronix RSA {serial} not found (unplugged, or in use by SignalVu-PC?)")));
        };
        // SAFETY: the id came from the search just made
        let s = unsafe { (self.connect)(d.2) };
        if s != NO_ERROR {
            return Err(Error::Device(format!(
                "Tektronix RSA {}: the device did not connect: {}. Is it in use by SignalVu-PC?",
                d.1,
                self.text(s)
            )));
        }
        c.connected = d.1.clone();
        Ok(())
    }
}

pub(super) fn text(f: &[c_char]) -> String {
    let b: Vec<u8> = f.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&b).trim().to_owned()
}

/// The highest frequency of a model ("RSA306B", "RSA507A" ...).
pub fn max_hz(model: &str) -> f64 {
    const M: [(&str, f64); 7] =
        [("RSA306", 6.2e9), ("RSA503", 3e9), ("RSA507", 7.5e9), ("RSA513", 13.6e9), ("RSA518", 18e9), ("RSA603", 3e9), ("RSA607", 7.5e9)];
    M.iter().find(|m| model.starts_with(m.0)).map_or(6.2e9, |m| m.1)
}

/// The rate step for a rate: the slowest of the thirteen at or above it.
pub fn step_for(want: f64) -> u32 {
    let mut k = 0;
    while k + 1 < RATE_STEPS && TOP_RATE / f64::from(1u32 << (k + 1)) >= want * 0.999 {
        k += 1;
    }
    k
}

/// The analysers the RSA API sees. While one is connected the last list
/// stands: a search then would disturb it.
pub fn list() -> Vec<Radio> {
    let Some(a) = api() else {
        return Vec::new();
    };
    let mut c = conn();
    if c.connected.is_empty() || c.known.is_empty() {
        c.known = a.search_ids().into_iter().map(|d| (d.0, d.1)).collect();
    }
    c.known
        .iter()
        .map(|(t, s)| Radio {
            driver: "rsa",
            args: format!("serial={s}"),
            name: format!("Tektronix {} {s}", if t.is_empty() { "RSA" } else { t }),
        })
        .collect()
}

pub const INSTALL_HINT: &str = "Tektronix RSA analysers need Tektronix's RSA API (a free download from tek.com: \
     Support > Software, \"RSA API\"); install it, then look for radios again";

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub serial: String,
    pub preamp: bool,
    pub ppm: f64,
    pub rate: Option<f64>,
    pub center: Option<f64>,
    pub gain_db: Option<f64>,
}

impl Options {
    pub fn from_args(a: &crate::Args) -> Result<Options> {
        Ok(Options {
            serial: a.get("serial").unwrap_or("").to_owned(),
            preamp: a.flag_or("preamp", false)?,
            ppm: a.num_or("ppm", 0.0)?,
            rate: a.num("rate")?,
            center: a.num("freq")?,
            gain_db: a.num("gain")?,
        })
    }
}
