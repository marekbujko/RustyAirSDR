// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The libhydrasdr / libairspy functions this driver calls, found at run
//! time. The declarations follow `hydrasdr.h` of github.com/hydrasdr/rfone_host
//! (MIT, Benjamin Vernoux) and `airspy.h` of github.com/airspy/airspyone_host
//! (BSD-3-Clause), which are the same API under two prefixes (libhydrasdr
//! began as libairspy); the libraries themselves are not shipped.

use libloading::Library;
use rusty_air_sdr_core::maker_lib::{MakerLib, error_text};
use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

/// Which of the two libraries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lib {
    /// libhydrasdr, for the HydraSDR RFOne.
    HydraSdr,
    /// libairspy, for the Airspy R2 and Mini.
    Airspy,
}

impl Lib {
    /// The prefix of its function names.
    pub fn prefix(self) -> &'static str {
        match self {
            Lib::HydraSdr => "hydrasdr",
            Lib::Airspy => "airspy",
        }
    }

    /// Its name in messages ("libairspy").
    pub fn name(self) -> &'static str {
        match self {
            Lib::HydraSdr => "libhydrasdr",
            Lib::Airspy => "libairspy",
        }
    }

    /// The radio's name in messages.
    pub fn radio(self) -> &'static str {
        match self {
            Lib::HydraSdr => "HydraSDR",
            Lib::Airspy => "Airspy",
        }
    }

    fn env(self) -> &'static str {
        match self {
            Lib::HydraSdr => "RUSTY_AIR_SDR_LIBHYDRASDR",
            Lib::Airspy => "RUSTY_AIR_SDR_LIBAIRSPY",
        }
    }

    fn index(self) -> usize {
        match self {
            Lib::HydraSdr => 0,
            Lib::Airspy => 1,
        }
    }
}

/// `struct hydrasdr_device` / `struct airspy_device` (opaque).
#[repr(C)]
pub struct Dev {
    _p: [u8; 0],
}

/// `hydrasdr_transfer_t` / `airspy_transfer_t` (the same layout).
#[repr(C)]
pub struct Transfer {
    pub device: *mut Dev,
    pub ctx: *mut c_void,
    pub samples: *mut c_void,
    pub sample_count: c_int,
    /// libairspy: lost since the transfer before this one. libhydrasdr: lost
    /// since the start.
    pub dropped_samples: u64,
    pub sample_type: c_int,
}

/// `HYDRASDR_SAMPLE_FLOAT32_IQ` / `AIRSPY_SAMPLE_FLOAT32_IQ`.
pub const SAMPLE_FLOAT32_IQ: c_int = 0;

/// `hydrasdr_sample_block_cb_fn` (the default C calling convention).
pub type Callback = unsafe extern "C" fn(*mut Transfer) -> c_int;

pub type DevU8 = unsafe extern "C" fn(*mut Dev, u8) -> c_int;

/// `set_freq`: libhydrasdr takes a 64-bit frequency, libairspy a 32-bit one.
#[derive(Clone, Copy)]
pub enum SetFreq {
    U64(unsafe extern "C" fn(*mut Dev, u64) -> c_int),
    U32(unsafe extern "C" fn(*mut Dev, u32) -> c_int),
}

pub struct Api {
    _lib: Library,
    pub lib: Lib,
    pub path: String,
    pub list_devices: Option<unsafe extern "C" fn(*mut u64, c_int) -> c_int>,
    pub open_sn: unsafe extern "C" fn(*mut *mut Dev, u64) -> c_int,
    pub open: unsafe extern "C" fn(*mut *mut Dev) -> c_int,
    pub close: unsafe extern "C" fn(*mut Dev) -> c_int,
    pub get_samplerates: unsafe extern "C" fn(*mut Dev, *mut u32, u32) -> c_int,
    pub set_samplerate: unsafe extern "C" fn(*mut Dev, u32) -> c_int,
    pub set_sample_type: unsafe extern "C" fn(*mut Dev, c_int) -> c_int,
    pub set_freq: SetFreq,
    pub set_lna_gain: DevU8,
    pub set_mixer_gain: DevU8,
    pub set_vga_gain: DevU8,
    pub set_lna_agc: DevU8,
    pub set_mixer_agc: DevU8,
    pub set_rf_bias: Option<DevU8>,
    pub set_rf_port: Option<unsafe extern "C" fn(*mut Dev, c_int) -> c_int>,
    pub start_rx: unsafe extern "C" fn(*mut Dev, Callback, *mut c_void) -> c_int,
    pub stop_rx: unsafe extern "C" fn(*mut Dev) -> c_int,
    pub is_streaming: Option<unsafe extern "C" fn(*mut Dev) -> c_int>,
    pub error_name: Option<unsafe extern "C" fn(c_int) -> *const c_char>,
    pub version_string_read: Option<unsafe extern "C" fn(*mut Dev, *mut c_char, u8) -> c_int>,
}

/// The names the library has once installed, most likely first. The
/// environment variable `RUSTY_AIR_SDR_LIBHYDRASDR` (`RUSTY_AIR_SDR_LIBAIRSPY`)
/// names another file.
fn candidates(lib: Lib) -> Vec<String> {
    let mut v: Vec<String> = std::env::var(lib.env())
        .ok()
        .filter(|p| !p.trim().is_empty())
        .into_iter()
        .collect();
    let base = lib.prefix();
    if cfg!(windows) {
        v.push(format!("{base}.dll"));
        v.push(format!("lib{base}.dll"));
    } else if cfg!(target_os = "macos") {
        for dir in [
            "",
            "/usr/local/lib/",
            "/opt/homebrew/lib/",
            "/opt/local/lib/",
        ] {
            v.push(format!("{dir}lib{base}.0.dylib"));
            v.push(format!("{dir}lib{base}.dylib"));
        }
    } else {
        for name in [
            format!("lib{base}.so.0"),
            format!("lib{base}.so.1"),
            format!("lib{base}.so"),
            format!("/usr/local/lib/lib{base}.so.0"),
            format!("/usr/local/lib/lib{base}.so"),
        ] {
            v.push(name);
        }
    }
    v
}

/// Copies a function pointer out of the library.
///
/// # Safety
/// `T` must be the function's true type.
unsafe fn sym<T: Copy>(lib: &Library, name: &str) -> Option<T> {
    // SAFETY: the caller gives the C declaration's type
    unsafe { lib.get::<T>(name.as_bytes()).ok().map(|s| *s) }
}

impl Api {
    /// Calls the library's set_freq (a frequency above 4.29 GHz is cut for
    /// libairspy, whose radios stop at 1.8 GHz anyway).
    ///
    /// # Safety
    /// `dev` is an open handle of this library.
    pub unsafe fn call_set_freq(&self, dev: *mut Dev, hz: u64) -> c_int {
        // SAFETY: as the caller promises
        unsafe {
            match self.set_freq {
                SetFreq::U64(f) => f(dev, hz),
                SetFreq::U32(f) => f(dev, hz.min(u64::from(u32::MAX)) as u32),
            }
        }
    }
}

/// Why one file gave no driver.
enum Fail {
    Load(String),
    /// It loaded and is not the library, or too old.
    Wrong(String),
}

fn load_from(l: Lib, path: &str) -> Result<Api, Fail> {
    // SAFETY: loading runs the library's initialisers; libhydrasdr and
    // libairspy have none beyond libusb's, and the file is the one the user
    // installed
    let lib = unsafe { Library::new(path) }.map_err(|e| Fail::Load(error_text(&e)))?;
    let p = l.prefix();
    let need = |n: &str| Fail::Wrong(format!("{path} has no {p}_{n} (too old a {}?). {}", l.name(), crate::install_hint(l)));
    macro_rules! req {
        ($n:literal) => {
            // SAFETY: the type is the declaration in the header
            unsafe { sym(&lib, &format!("{p}_{}", $n)) }.ok_or_else(|| need($n))?
        };
    }
    macro_rules! opt {
        ($n:literal) => {
            // SAFETY: as req!
            unsafe { sym(&lib, &format!("{p}_{}", $n)) }
        };
    }
    let set_freq = match l {
        Lib::HydraSdr => SetFreq::U64(req!("set_freq")),
        Lib::Airspy => SetFreq::U32(req!("set_freq")),
    };
    Ok(Api {
        list_devices: opt!("list_devices"),
        open_sn: req!("open_sn"),
        open: req!("open"),
        close: req!("close"),
        get_samplerates: req!("get_samplerates"),
        set_samplerate: req!("set_samplerate"),
        set_sample_type: req!("set_sample_type"),
        set_freq,
        set_lna_gain: req!("set_lna_gain"),
        set_mixer_gain: req!("set_mixer_gain"),
        set_vga_gain: req!("set_vga_gain"),
        set_lna_agc: req!("set_lna_agc"),
        set_mixer_agc: req!("set_mixer_agc"),
        set_rf_bias: opt!("set_rf_bias"),
        set_rf_port: opt!("set_rf_port"),
        start_rx: req!("start_rx"),
        stop_rx: req!("stop_rx"),
        is_streaming: opt!("is_streaming"),
        error_name: opt!("error_name"),
        version_string_read: opt!("version_string_read"),
        lib: l,
        path: path.to_owned(),
        _lib: lib,
    })
}

static API: [OnceLock<Result<Api, String>>; 2] = [OnceLock::new(), OnceLock::new()];

/// The library, loaded once (and never unloaded); Err says why not.
pub fn api(l: Lib) -> Result<&'static Api, &'static str> {
    API[l.index()]
        .get_or_init(|| {
            let mut tried = Vec::new();
            for p in candidates(l) {
                match load_from(l, &p) {
                    Ok(a) => {
                        log::info!("{}: loaded {p}", l.name());
                        return Ok(a);
                    }
                    // a file that is there but wrong tells most
                    Err(Fail::Wrong(e)) => return Err(e),
                    Err(Fail::Load(e)) => tried.push((p, e)),
                }
            }
            let needs = "libusb-1.0.dll or the pthread DLL, such as pthreadVC2.dll";
            Err(MakerLib { name: l.name(), env: l.env(), needs, install: crate::install_hint(l) }.problem(&tried))
        })
        .as_ref()
        .map_err(String::as_str)
}

impl Api {
    /// "libhydrasdr error -5 HYDRASDR_ERROR_LIBUSB".
    pub fn error_text(&self, rc: c_int) -> String {
        let mut s = format!("{} error {rc}", self.lib.name());
        if let Some(f) = self.error_name {
            // SAFETY: returns a static C string or null
            let p = unsafe { f(rc) };
            if !p.is_null() {
                // SAFETY: a NUL-terminated string owned by the library
                let n = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy();
                if !n.is_empty() {
                    s.push(' ');
                    s.push_str(&n);
                }
            }
        }
        s
    }
}
