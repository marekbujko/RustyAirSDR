// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The makers' own libraries of radios that also have a built-in Rust
//! driver: librtlsdr (RTL-SDR), libhackrf (HackRF) and libairspyhf
//! (Airspy HF+). The user picks one with `use=vendor` in the radio's
//! arguments (the Driver list of the app's Source section); the built-in
//! driver stays the default. Each library is loaded at run time when the
//! user has installed it; none is shipped.
//!
//! These are thin safe wrappers of the C calls: the drivers that use them
//! (gain, frequency, `Source`) are in `rusty-air-sdr-sdr`. Receive only, and
//! nothing here switches an amplifier on: the HackRF amp and the HF+ preamp
//! follow only the value the driver passes, which is the user's own switch.

pub mod airspyhf;
pub mod hackrf;
pub mod rtlsdr;

use rusty_air_sdr_core::Complex32;
use rusty_air_sdr_core::maker_lib::MakerLib;
use std::ffi::{CStr, c_char};
use std::sync::mpsc;
use std::time::Duration;

/// Raw sample bytes of a running stream go to this (on the library's thread).
pub type ByteSink = Box<dyn FnMut(&[u8]) + Send>;
/// Float IQ samples of a running stream go to this (on the library's thread),
/// with how many the library lost before them.
pub type IqSink = Box<dyn FnMut(&[Complex32], u64) + Send>;

/// A pointer moved to another thread. The libraries here allow their
/// handles to be used from any thread; the wrappers serialise the calls.
pub(crate) struct SendPtr<T>(pub *mut T);
// SAFETY: see above; each wrapper documents who touches the pointer when
unsafe impl<T> Send for SendPtr<T> {}

/// A C string owned by the library, as text ("" for null).
///
/// # Safety
/// `p` is null or a NUL-terminated string that outlives the call.
pub(crate) unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: as the caller promises
    unsafe { CStr::from_ptr(p) }.to_string_lossy().trim().to_owned()
}

/// A C string written into `b` (NUL-terminated within it, or cut at its end).
pub(crate) fn buf_text(b: &[c_char]) -> String {
    let bytes: Vec<u8> = b.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).trim().to_owned()
}

/// Runs `job` (stop and close a radio) on its own thread and waits at most
/// `secs` for it: a radio that hangs in the library is left to it (its
/// handle leaked) rather than the app waiting on it.
pub(crate) fn close_within(name: &str, secs: u64, job: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name(format!("rusty-air-sdr-{name}-close"))
        .spawn(move || {
            job();
            let _ = tx.send(());
        });
    if spawned.is_ok() && rx.recv_timeout(Duration::from_secs(secs)).is_err() {
        log::warn!("{name}: the library did not close the radio within {secs} s; left to it");
    }
}

/// Library names: the environment variable `env` first (another file, a
/// build of the user's own), then the usual names on this system.
pub(crate) fn candidates(base: &str, so_versions: &[&str], win: &[&str]) -> Vec<String> {
    let mut v = crate::load::names(base, so_versions, win);
    if cfg!(target_os = "macos") {
        // Homebrew and MacPorts install the versioned names too
        for dir in ["", "/opt/homebrew/lib/", "/usr/local/lib/", "/opt/local/lib/"] {
            for ver in so_versions.iter().filter_map(|s| s.strip_prefix('.')) {
                v.push(format!("{dir}lib{base}.{ver}.dylib"));
            }
        }
        v.push(format!("/opt/local/lib/lib{base}.dylib"));
    }
    v
}

/// Loads one of the libraries here, else says why not. All need libusb and pthreads.
pub(crate) fn open_lib(name: &str, env: &str, names: &[String], install: &str) -> Result<(libloading::Library, String), String> {
    let needs = "libusb-1.0.dll or the pthread DLL, such as pthreadVC2.dll";
    crate::load::open(env, names).map_err(|tried| MakerLib { name, env, needs, install }.problem(&tried))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_text() {
        let b: Vec<c_char> = b"HackRF One\0junk".iter().map(|&c| c as c_char).collect();
        assert_eq!(buf_text(&b), "HackRF One");
        let b: Vec<c_char> = b"no end".iter().map(|&c| c as c_char).collect();
        assert_eq!(buf_text(&b), "no end");
        // SAFETY: null is allowed
        assert_eq!(unsafe { text(std::ptr::null()) }, "");
    }

    #[test]
    fn names_have_the_base() {
        let v = candidates("rtlsdr", &[".0", ".2"], &["rtlsdr.dll"]);
        assert!(!v.is_empty());
        assert!(v.iter().all(|n| n.contains("rtlsdr")));
        let mut once = v.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), v.len(), "{v:?}");
    }

    #[test]
    fn missing_libraries_are_errors() {
        // RUSTY_AIR_SDR_NO_VENDOR_LIBS turns every library off; without
        // it this only checks that nothing panics
        let _ = rtlsdr::load_problem();
        let _ = hackrf::load_problem();
        let _ = airspyhf::load_problem();
        if rtlsdr::load_problem().is_some() {
            assert!(rtlsdr::Device::open(0).is_err());
            assert!(rtlsdr::list().is_empty());
        }
        if hackrf::load_problem().is_some() {
            assert!(hackrf::Device::open(None).is_err());
            assert!(hackrf::list().is_empty());
        }
        if airspyhf::load_problem().is_some() {
            assert!(airspyhf::Device::open(0).is_err());
            assert!(airspyhf::list().is_empty());
        }
    }
}
