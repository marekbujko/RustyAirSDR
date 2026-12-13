// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The SoapySDR library, loaded at run time from where its packages put it
//! (port of the module set-up in `legacy/core/src/source/source_soapy.cpp`).
//! The user installs SoapySDR and the modules of their radios; nothing of
//! it is shipped.

use super::ffi::{self, *};
use std::ffi::{CStr, CString, c_char};
use std::sync::OnceLock;

/// The functions of the library.
pub struct Api {
    _lib: libloading::Library,
    pub path: String,
    pub abi: String,
    pub lib_version: String,
    err_to_str: FnErrToStr,
    last_error: FnStr,
    free: FnFree,
    list_modules: FnListModules,
    unload_module: FnUnloadModule,
    strings_clear: FnStringsClear,
    kwargs_list_clear: FnKwargsListClear,
    enumerate: FnEnumerate,
    pub make: FnMake,
    pub unmake: FnUnmake,
    driver_key: FnDriverKey,
    pub num_channels: FnNumChannels,
    pub rate_ranges: FnRanges,
    pub set_rate: FnSetF64,
    pub get_rate: FnGetF64,
    pub freq_ranges: FnRanges,
    pub set_freq: FnSetFreq,
    pub get_freq: FnGetF64,
    pub bw_ranges: FnRanges,
    pub set_bw: FnSetF64,
    list_gains: FnList,
    pub has_gain_mode: FnHas,
    pub set_gain_mode: FnSetBool,
    pub set_gain: FnSetF64,
    pub gain_range: FnRange,
    pub set_gain_elem: FnSetElem,
    pub get_gain_elem: FnGetElem,
    pub gain_elem_range: FnElemRange,
    pub has_dc_mode: FnHas,
    pub set_dc_mode: FnSetBool,
    pub has_ppm: FnHas,
    pub set_ppm: FnSetF64,
    list_antennas: FnList,
    pub set_antenna: FnSetStr,
    pub write_setting: FnWriteSetting,
    read_setting: unsafe extern "C" fn(*const Device, *const c_char) -> *mut c_char,
    pub setup_stream: FnSetupStream,
    pub close_stream: FnCloseStream,
    pub activate: FnActivate,
    pub deactivate: FnDeactivate,
    pub read_stream: FnReadStream,
}

/// Where the packages put the library (Linux distributions, Homebrew,
/// PothosSDR and radioconda on Windows).
fn lib_names() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(p) = std::env::var("RUSTYAIRSDR_SOAPY_LIB") {
        v.push(p);
    }
    if cfg!(windows) {
        for env in ["ProgramW6432", "ProgramFiles"] {
            if let Ok(pf) = std::env::var(env) {
                v.push(format!("{pf}\\PothosSDR\\bin\\SoapySDR.dll"));
            }
        }
        if let Ok(home) = std::env::var("USERPROFILE") {
            v.push(format!("{home}\\radioconda\\Library\\bin\\SoapySDR.dll"));
        }
        v.push("SoapySDR.dll".into());
    } else if cfg!(target_os = "macos") {
        for dir in ["/opt/homebrew/lib/", "/usr/local/lib/", "/opt/local/lib/"] {
            v.push(format!("{dir}libSoapySDR.0.8.dylib"));
            v.push(format!("{dir}libSoapySDR.dylib"));
        }
        v.push("libSoapySDR.0.8.dylib".into());
        v.push("libSoapySDR.dylib".into());
    } else {
        v.push("libSoapySDR.so.0.8".into());
        for dir in ["/usr/local/lib/", "/usr/lib/", "/usr/lib64/"] {
            v.push(format!("{dir}libSoapySDR.so.0.8"));
        }
        v.push("libSoapySDR.so".into());
    }
    v
}

/// A C text owned by the library, copied.
pub(crate) fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: the library returns NUL-terminated texts
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn load() -> Option<Api> {
    for name in lib_names() {
        // SAFETY: loading SoapySDR runs its initialisers, as every program
        // that uses it does; no module is loaded until the first enumerate.
        let Ok(lib) = (unsafe { libloading::Library::new(&name) }) else {
            continue;
        };
        macro_rules! get {
            ($n:literal) => {
                // SAFETY: the symbol has this signature in ABI 0.8 (ffi.rs)
                match unsafe { lib.get($n) } {
                    Ok(f) => *f,
                    Err(_) => {
                        log::warn!(
                            "SoapySDR library {name} lacks {} (older than 0.8?)",
                            String::from_utf8_lossy($n)
                        );
                        continue;
                    }
                }
            };
        }
        let abi_fn: FnStr = get!(b"SoapySDR_getABIVersion");
        let ver_fn: FnStr = get!(b"SoapySDR_getLibVersion");
        // SAFETY: plain calls that return static texts
        let (abi, lib_version) = unsafe { (text(abi_fn()), text(ver_fn())) };
        // setupStream and the module calls changed in ABI 0.8
        if !abi.starts_with("0.8") {
            log::warn!(
                "SoapySDR library {name} has ABI {abi}; this program needs ABI 0.8 (SoapySDR 0.8.x)"
            );
            continue;
        }
        let api = Api {
            err_to_str: get!(b"SoapySDR_errToStr"),
            last_error: get!(b"SoapySDRDevice_lastError"),
            free: get!(b"SoapySDR_free"),
            list_modules: get!(b"SoapySDR_listModules"),
            unload_module: get!(b"SoapySDR_unloadModule"),
            strings_clear: get!(b"SoapySDRStrings_clear"),
            kwargs_list_clear: get!(b"SoapySDRKwargsList_clear"),
            enumerate: get!(b"SoapySDRDevice_enumerateStrArgs"),
            make: get!(b"SoapySDRDevice_makeStrArgs"),
            unmake: get!(b"SoapySDRDevice_unmake"),
            driver_key: get!(b"SoapySDRDevice_getDriverKey"),
            num_channels: get!(b"SoapySDRDevice_getNumChannels"),
            rate_ranges: get!(b"SoapySDRDevice_getSampleRateRange"),
            set_rate: get!(b"SoapySDRDevice_setSampleRate"),
            get_rate: get!(b"SoapySDRDevice_getSampleRate"),
            freq_ranges: get!(b"SoapySDRDevice_getFrequencyRange"),
            set_freq: get!(b"SoapySDRDevice_setFrequency"),
            get_freq: get!(b"SoapySDRDevice_getFrequency"),
            bw_ranges: get!(b"SoapySDRDevice_getBandwidthRange"),
            set_bw: get!(b"SoapySDRDevice_setBandwidth"),
            list_gains: get!(b"SoapySDRDevice_listGains"),
            has_gain_mode: get!(b"SoapySDRDevice_hasGainMode"),
            set_gain_mode: get!(b"SoapySDRDevice_setGainMode"),
            set_gain: get!(b"SoapySDRDevice_setGain"),
            gain_range: get!(b"SoapySDRDevice_getGainRange"),
            set_gain_elem: get!(b"SoapySDRDevice_setGainElement"),
            get_gain_elem: get!(b"SoapySDRDevice_getGainElement"),
            gain_elem_range: get!(b"SoapySDRDevice_getGainElementRange"),
            has_dc_mode: get!(b"SoapySDRDevice_hasDCOffsetMode"),
            set_dc_mode: get!(b"SoapySDRDevice_setDCOffsetMode"),
            has_ppm: get!(b"SoapySDRDevice_hasFrequencyCorrection"),
            set_ppm: get!(b"SoapySDRDevice_setFrequencyCorrection"),
            list_antennas: get!(b"SoapySDRDevice_listAntennas"),
            set_antenna: get!(b"SoapySDRDevice_setAntenna"),
            write_setting: get!(b"SoapySDRDevice_writeSetting"),
            read_setting: get!(b"SoapySDRDevice_readSetting"),
            setup_stream: get!(b"SoapySDRDevice_setupStream"),
            close_stream: get!(b"SoapySDRDevice_closeStream"),
            activate: get!(b"SoapySDRDevice_activateStream"),
            deactivate: get!(b"SoapySDRDevice_deactivateStream"),
            read_stream: get!(b"SoapySDRDevice_readStream"),
            path: name,
            abi,
            lib_version,
            _lib: lib,
        };
        log::info!("SoapySDR {} library {}", api.lib_version, api.path);
        api.prune_modules();
        return Some(api);
    }
    None
}

/// The library, or None when SoapySDR 0.8 is not installed.
pub fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(load).as_ref()
}

impl Api {
    /// The text of a stream result code.
    pub fn err(&self, code: i32) -> String {
        // SAFETY: returns a static text
        text(unsafe { (self.err_to_str)(code) })
    }

    /// The text of the last error of a device call on this thread.
    pub fn last_error(&self) -> String {
        // SAFETY: returns a thread-local text
        text(unsafe { (self.last_error)() })
    }

    /// A text the library allocated, copied and freed.
    pub(crate) fn take(&self, p: *mut c_char) -> String {
        let s = text(p);
        if !p.is_null() {
            // SAFETY: allocated by the library, freed once
            unsafe { (self.free)(p.cast()) };
        }
        s
    }

    /// A list of texts the library allocated, copied and freed.
    pub(crate) fn take_list(&self, mut p: *mut *mut c_char, n: usize) -> Vec<String> {
        if p.is_null() {
            return Vec::new();
        }
        // SAFETY: p holds n texts
        let v = (0..n).map(|i| text(unsafe { *p.add(i) })).collect();
        // SAFETY: allocated by the library, freed once
        unsafe { (self.strings_clear)(&mut p, n) };
        v
    }

    /// A list of ranges the library allocated, copied and freed.
    pub(crate) fn take_ranges(&self, p: *mut Range, n: usize) -> Vec<Range> {
        if p.is_null() {
            return Vec::new();
        }
        // SAFETY: p holds n ranges
        let v = unsafe { std::slice::from_raw_parts(p, n) }.to_vec();
        // SAFETY: allocated by the library, freed once
        unsafe { (self.free)(p.cast()) };
        v
    }

    pub(crate) fn driver_key(&self, dev: *mut Device) -> String {
        // SAFETY: a plain call on an open device
        self.take(unsafe { (self.driver_key)(dev) })
    }

    pub(crate) fn gains(&self, dev: *mut Device, ch: usize) -> Vec<String> {
        let mut n = 0;
        // SAFETY: a plain call on an open device
        let p = unsafe { (self.list_gains)(dev, ffi::RX, ch, &mut n) };
        self.take_list(p, n)
    }

    pub(crate) fn antennas(&self, dev: *mut Device, ch: usize) -> Vec<String> {
        let mut n = 0;
        // SAFETY: a plain call on an open device
        let p = unsafe { (self.list_antennas)(dev, ffi::RX, ch, &mut n) };
        self.take_list(p, n)
    }

    pub(crate) fn ranges(&self, f: FnRanges, dev: *mut Device, ch: usize) -> Vec<Range> {
        let mut n = 0;
        // SAFETY: a plain call on an open device
        let p = unsafe { f(dev, ffi::RX, ch, &mut n) };
        self.take_ranges(p, n)
    }

    pub(crate) fn read_setting(&self, dev: *mut Device, key: &str) -> String {
        let Ok(k) = CString::new(key) else {
            return String::new();
        };
        // SAFETY: a plain call on an open device
        self.take(unsafe { (self.read_setting)(dev, k.as_ptr()) })
    }

    /// The radios the modules find: one key/value list each. `args` picks
    /// a driver or adds keys ("" = every module).
    pub fn enumerate(&self, args: &str) -> Vec<Vec<(String, String)>> {
        let Ok(a) = CString::new(args) else {
            return Vec::new();
        };
        let mut n = 0;
        // SAFETY: the library returns n key/value lists, freed below
        let p = unsafe { (self.enumerate)(a.as_ptr(), &mut n) };
        if p.is_null() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for i in 0..n {
            // SAFETY: p holds n entries, each with `size` keys and values
            let kw = unsafe { &*p.add(i) };
            let mut pairs = Vec::new();
            for j in 0..kw.size {
                // SAFETY: as above
                let (k, v) = unsafe { (text(*kw.keys.add(j)), text(*kw.vals.add(j))) };
                pairs.push((k, v));
            }
            out.push(pairs);
        }
        // SAFETY: allocated by the library, freed once
        unsafe { (self.kwargs_list_clear)(p, n) };
        out
    }

    /// Loads the modules without asking any for radios (a driver name no
    /// module has), then unloads the ones that must not run: see
    /// [`crate::logic::module_unwanted`].
    fn prune_modules(&self) {
        let _ = self.enumerate("driver=rusty-air-sdr-load-modules-only");
        let mut n = 0;
        // SAFETY: returns n texts, freed by take_list
        let p = unsafe { (self.list_modules)(&mut n) };
        let sdrplay_api = crate::logic::sdrplay_api_present();
        for m in self.take_list(p, n) {
            if let Some(why) = crate::logic::module_unwanted(&m, sdrplay_api) {
                let Ok(c) = CString::new(m.as_str()) else {
                    continue;
                };
                // SAFETY: unloads a module the library loaded
                let e = self.take(unsafe { (self.unload_module)(c.as_ptr()) });
                if e.is_empty() {
                    log::info!("SoapySDR: module {m} not used: {why}");
                } else {
                    log::warn!("SoapySDR: module {m} could not be unloaded: {e}");
                }
            }
        }
    }
}
