// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The libhydrasdr functions this driver calls, found at run time. The
//! declarations follow `hydrasdr.h` of github.com/hydrasdr/rfone_host (MIT,
//! Benjamin Vernoux); the library itself is not shipped.

use libloading::Library;
use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

/// `struct hydrasdr_device` (opaque).
#[repr(C)]
pub struct Dev {
    _p: [u8; 0],
}

/// `hydrasdr_transfer_t`.
#[repr(C)]
pub struct Transfer {
    pub device: *mut Dev,
    pub ctx: *mut c_void,
    pub samples: *mut c_void,
    pub sample_count: c_int,
    pub dropped_samples: u64,
    pub sample_type: c_int,
}

/// `HYDRASDR_SAMPLE_FLOAT32_IQ`.
pub const SAMPLE_FLOAT32_IQ: c_int = 0;

/// `hydrasdr_sample_block_cb_fn` (the default C calling convention).
pub type Callback = unsafe extern "C" fn(*mut Transfer) -> c_int;

pub type DevU8 = unsafe extern "C" fn(*mut Dev, u8) -> c_int;

pub struct Api {
    _lib: Library,
    pub path: String,
    pub list_devices: Option<unsafe extern "C" fn(*mut u64, c_int) -> c_int>,
    pub open_sn: unsafe extern "C" fn(*mut *mut Dev, u64) -> c_int,
    pub open: unsafe extern "C" fn(*mut *mut Dev) -> c_int,
    pub close: unsafe extern "C" fn(*mut Dev) -> c_int,
    pub get_samplerates: unsafe extern "C" fn(*mut Dev, *mut u32, u32) -> c_int,
    pub set_samplerate: unsafe extern "C" fn(*mut Dev, u32) -> c_int,
    pub set_sample_type: unsafe extern "C" fn(*mut Dev, c_int) -> c_int,
    pub set_freq: unsafe extern "C" fn(*mut Dev, u64) -> c_int,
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
/// environment variable `RUSTY_AIR_SDR_LIBHYDRASDR` names another file.
fn candidates() -> Vec<String> {
    let mut v: Vec<String> = std::env::var("RUSTY_AIR_SDR_LIBHYDRASDR")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .into_iter()
        .collect();
    let names: &[&str] = if cfg!(windows) {
        &["hydrasdr.dll", "libhydrasdr.dll"]
    } else if cfg!(target_os = "macos") {
        &[
            "libhydrasdr.0.dylib",
            "libhydrasdr.dylib",
            "/usr/local/lib/libhydrasdr.0.dylib",
            "/usr/local/lib/libhydrasdr.dylib",
            "/opt/homebrew/lib/libhydrasdr.0.dylib",
            "/opt/homebrew/lib/libhydrasdr.dylib",
        ]
    } else {
        &[
            "libhydrasdr.so.0",
            "libhydrasdr.so.1",
            "libhydrasdr.so",
            "/usr/local/lib/libhydrasdr.so.0",
            "/usr/local/lib/libhydrasdr.so",
        ]
    };
    v.extend(names.iter().map(|s| (*s).to_owned()));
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

fn load_from(path: &str) -> Result<Api, String> {
    // SAFETY: loading runs the library's initialisers; libhydrasdr has none
    // beyond libusb's, and the file is the one the user installed
    let lib = unsafe { Library::new(path) }.map_err(|e| e.to_string())?;
    let need = |n: &str| format!("{path} has no {n} (too old a libhydrasdr?)");
    // SAFETY: each type is the declaration in hydrasdr.h
    unsafe {
        Ok(Api {
            list_devices: sym(&lib, "hydrasdr_list_devices"),
            open_sn: sym(&lib, "hydrasdr_open_sn").ok_or_else(|| need("hydrasdr_open_sn"))?,
            open: sym(&lib, "hydrasdr_open").ok_or_else(|| need("hydrasdr_open"))?,
            close: sym(&lib, "hydrasdr_close").ok_or_else(|| need("hydrasdr_close"))?,
            get_samplerates: sym(&lib, "hydrasdr_get_samplerates")
                .ok_or_else(|| need("hydrasdr_get_samplerates"))?,
            set_samplerate: sym(&lib, "hydrasdr_set_samplerate")
                .ok_or_else(|| need("hydrasdr_set_samplerate"))?,
            set_sample_type: sym(&lib, "hydrasdr_set_sample_type")
                .ok_or_else(|| need("hydrasdr_set_sample_type"))?,
            set_freq: sym(&lib, "hydrasdr_set_freq").ok_or_else(|| need("hydrasdr_set_freq"))?,
            set_lna_gain: sym(&lib, "hydrasdr_set_lna_gain")
                .ok_or_else(|| need("hydrasdr_set_lna_gain"))?,
            set_mixer_gain: sym(&lib, "hydrasdr_set_mixer_gain")
                .ok_or_else(|| need("hydrasdr_set_mixer_gain"))?,
            set_vga_gain: sym(&lib, "hydrasdr_set_vga_gain")
                .ok_or_else(|| need("hydrasdr_set_vga_gain"))?,
            set_lna_agc: sym(&lib, "hydrasdr_set_lna_agc")
                .ok_or_else(|| need("hydrasdr_set_lna_agc"))?,
            set_mixer_agc: sym(&lib, "hydrasdr_set_mixer_agc")
                .ok_or_else(|| need("hydrasdr_set_mixer_agc"))?,
            set_rf_bias: sym(&lib, "hydrasdr_set_rf_bias"),
            set_rf_port: sym(&lib, "hydrasdr_set_rf_port"),
            start_rx: sym(&lib, "hydrasdr_start_rx").ok_or_else(|| need("hydrasdr_start_rx"))?,
            stop_rx: sym(&lib, "hydrasdr_stop_rx").ok_or_else(|| need("hydrasdr_stop_rx"))?,
            is_streaming: sym(&lib, "hydrasdr_is_streaming"),
            error_name: sym(&lib, "hydrasdr_error_name"),
            version_string_read: sym(&lib, "hydrasdr_version_string_read"),
            path: path.to_owned(),
            _lib: lib,
        })
    }
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

/// The library, loaded once (and never unloaded); Err says why not.
pub fn api() -> Result<&'static Api, &'static str> {
    API.get_or_init(|| {
        let mut tried = Vec::new();
        for p in candidates() {
            match load_from(&p) {
                Ok(a) => {
                    log::info!("libhydrasdr: loaded {p}");
                    return Ok(a);
                }
                // a file that is there but wrong tells most
                Err(e) if e.contains("has no") => return Err(e),
                Err(_) => tried.push(p),
            }
        }
        Err(format!("not found as {}", tried.join(", ")))
    })
    .as_ref()
    .map_err(String::as_str)
}

impl Api {
    /// "libhydrasdr error -5 HYDRASDR_ERROR_LIBUSB".
    pub fn error_text(&self, rc: c_int) -> String {
        let mut s = format!("libhydrasdr error {rc}");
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
