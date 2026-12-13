// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The LimeSuite libraries, loaded at run time from where their installers
//! put them (port of `LimeApi` in `legacy/core/src/source/source_limesdr.cpp`).
//! Two may be loaded: LimeSuite (`libLimeSuite`, LimeSDR-USB and Mini 1.x;
//! from 23.11 also the Mini 2.0) and LimeSuiteNG's legacy API library
//! (`limesuiteng-legacyapi`, which the Mini 2.0 needs with older LimeSuite).
//! The user installs them; nothing is shipped. Never unloaded.

use super::ffi::*;
use std::ffi::{CStr, c_char};
use std::sync::OnceLock;

/// The functions of one library.
pub struct Api {
    _lib: libloading::Library,
    pub path: String,
    /// LimeSuiteNG's legacy API (else LimeSuite).
    pub ng: bool,
    pub device_list: FnDeviceList,
    pub open: FnOpen,
    pub close: FnDev,
    pub init: FnDev,
    pub enable_channel: FnEnable,
    pub set_sample_rate: FnSetRate,
    pub get_sample_rate_range: FnRange,
    pub set_lo_frequency: FnChanF64,
    pub get_antenna_list: FnNames,
    pub set_antenna: FnChanIndex,
    pub set_lpf_bw: FnChanF64,
    pub set_gain_db: FnGain,
    pub calibrate: FnCalibrate,
    pub setup_stream: FnStreamDev,
    pub destroy_stream: FnStreamDev,
    pub start_stream: FnStream,
    pub stop_stream: FnStream,
    pub recv_stream: FnRecv,
    // optional: older libraries may lack them
    pub get_sample_rate: Option<FnGetRate>,
    pub get_lo_range: Option<FnRange>,
    pub get_clock_freq: Option<FnGetClock>,
    pub set_clock_freq: Option<FnSetClock>,
    pub last_error: Option<FnLastError>,
    pub set_nco_frequency: Option<FnSetNco>,
    pub set_nco_index: Option<FnNcoIndex>,
    pub read_param: Option<FnReadParam>,
    pub write_param: Option<FnWriteParam>,
}

/// Library file names, LimeSuite first, then LimeSuiteNG.
pub fn lib_names() -> Vec<String> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("RUSTYAIRSDR_LIMESUITE") {
        v.push(p.to_string_lossy().into_owned());
    }
    if cfg!(windows) {
        let mut dirs = Vec::new();
        for env in ["ProgramW6432", "ProgramFiles"] {
            if let Ok(pf) = std::env::var(env) {
                for sub in ["PothosSDR\\bin", "LimeSuite\\bin", "LimeSuiteNG\\bin", "limesuiteng\\bin"] {
                    dirs.push(format!("{pf}\\{sub}\\"));
                }
            }
        }
        dirs.push(String::new());
        for w in ["LimeSuite.dll", "libLimeSuite.dll", "limesuiteng-legacyapi.dll", "liblimesuiteng-legacyapi.dll"] {
            for d in &dirs {
                v.push(format!("{d}{w}"));
            }
        }
    } else if cfg!(target_os = "macos") {
        for stem in ["libLimeSuite", "liblimesuiteng-legacyapi"] {
            for dir in ["", "/opt/homebrew/lib/", "/usr/local/lib/", "/opt/local/lib/"] {
                v.push(format!("{dir}{stem}.dylib"));
            }
        }
    } else {
        let dirs = [
            "",
            "/usr/local/lib/",
            "/usr/local/lib64/",
            "/usr/lib/",
            "/usr/lib64/",
            "/usr/lib/x86_64-linux-gnu/",
            "/usr/lib/aarch64-linux-gnu/",
            "/usr/lib/arm-linux-gnueabihf/",
        ];
        let lime = [".so.23.11-1", ".so.22.09-1", ".so.20.10-1", ".so.20.01-1", ".so.19.04-1", ".so.18.06-1", ".so"];
        for dir in dirs {
            for ver in lime {
                v.push(format!("{dir}libLimeSuite{ver}"));
            }
        }
        for dir in dirs {
            for ver in [".so.1.0.0", ".so.1", ".so"] {
                v.push(format!("{dir}liblimesuiteng-legacyapi{ver}"));
            }
        }
    }
    v
}

#[cfg(windows)]
fn open_lib(name: &str) -> Option<libloading::Library> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    let full = name.contains('\\') || name.contains('/');
    if full && !std::path::Path::new(name).exists() {
        return None;
    }
    // SAFETY: loading the library runs its initialisers, as every program
    // that uses it does. A full path: the DLLs it needs (libusb, FTDI) are
    // looked for in its own folder.
    unsafe {
        if full {
            Library::load_with_flags(name, LOAD_WITH_ALTERED_SEARCH_PATH).ok().map(Into::into)
        } else {
            libloading::Library::new(name).ok()
        }
    }
}

#[cfg(not(windows))]
fn open_lib(name: &str) -> Option<libloading::Library> {
    if name.contains('/') && !std::path::Path::new(name).exists() {
        return None;
    }
    // SAFETY: as above
    unsafe { libloading::Library::new(name).ok() }
}

fn load(name: &str) -> Option<Api> {
    let lib = open_lib(name)?;
    macro_rules! get {
        ($n:literal) => {
            // SAFETY: the symbol has this signature in LimeSuite.h (ffi.rs)
            match unsafe { lib.get($n) } {
                Ok(f) => *f,
                Err(_) => {
                    log::warn!("LimeSuite library {name} lacks {}", String::from_utf8_lossy($n));
                    return None;
                }
            }
        };
    }
    macro_rules! opt {
        ($n:literal) => {
            // SAFETY: as above
            unsafe { lib.get($n) }.ok().map(|f| *f)
        };
    }
    let api = Api {
        ng: name.to_ascii_lowercase().contains("limesuiteng"),
        path: name.to_owned(),
        device_list: get!(b"LMS_GetDeviceList"),
        open: get!(b"LMS_Open"),
        close: get!(b"LMS_Close"),
        init: get!(b"LMS_Init"),
        enable_channel: get!(b"LMS_EnableChannel"),
        set_sample_rate: get!(b"LMS_SetSampleRate"),
        get_sample_rate_range: get!(b"LMS_GetSampleRateRange"),
        set_lo_frequency: get!(b"LMS_SetLOFrequency"),
        get_antenna_list: get!(b"LMS_GetAntennaList"),
        set_antenna: get!(b"LMS_SetAntenna"),
        set_lpf_bw: get!(b"LMS_SetLPFBW"),
        set_gain_db: get!(b"LMS_SetGaindB"),
        calibrate: get!(b"LMS_Calibrate"),
        setup_stream: get!(b"LMS_SetupStream"),
        destroy_stream: get!(b"LMS_DestroyStream"),
        start_stream: get!(b"LMS_StartStream"),
        stop_stream: get!(b"LMS_StopStream"),
        recv_stream: get!(b"LMS_RecvStream"),
        get_sample_rate: opt!(b"LMS_GetSampleRate"),
        get_lo_range: opt!(b"LMS_GetLOFrequencyRange"),
        get_clock_freq: opt!(b"LMS_GetClockFreq"),
        set_clock_freq: opt!(b"LMS_SetClockFreq"),
        last_error: opt!(b"LMS_GetLastErrorMessage"),
        set_nco_frequency: opt!(b"LMS_SetNCOFrequency"),
        set_nco_index: opt!(b"LMS_SetNCOIndex"),
        read_param: opt!(b"LMS_ReadParam"),
        write_param: opt!(b"LMS_WriteParam"),
        _lib: lib,
    };
    log::info!("LimeSuite library {}", api.path);
    Some(api)
}

/// The libraries found: at most one LimeSuite and one LimeSuiteNG. Empty when
/// none is installed (or `RUSTYAIRSDR_NO_LIMESUITE` is set).
pub fn apis() -> &'static [Api] {
    static APIS: OnceLock<Vec<Api>> = OnceLock::new();
    if std::env::var_os("RUSTYAIRSDR_NO_LIMESUITE").is_some() {
        return &[];
    }
    APIS.get_or_init(|| {
        let mut v: Vec<Api> = Vec::new();
        for name in lib_names() {
            let ng = name.to_ascii_lowercase().contains("limesuiteng");
            if v.iter().any(|a| a.ng == ng) {
                continue;
            }
            if let Some(a) = load(&name) {
                v.push(a);
            }
        }
        v
    })
}

impl Api {
    /// The library's own words for the last failure, as ": ..." or empty.
    pub fn text(&self) -> String {
        let Some(f) = self.last_error else {
            return String::new();
        };
        // SAFETY: a NUL-terminated string the library owns, or null
        let p = unsafe { f() };
        if p.is_null() {
            return String::new();
        }
        // SAFETY: as above
        let t = unsafe { CStr::from_ptr(p) }.to_string_lossy().trim().to_owned();
        if t.is_empty() { t } else { format!(": {t}") }
    }

    /// The device list entries ("LimeSDR Mini, media=USB 3.0, ..., serial=...").
    pub fn devices(&self) -> Result<Vec<String>, String> {
        // SAFETY: a null list asks only for the count
        let n = unsafe { (self.device_list)(std::ptr::null_mut()) };
        if n < 0 {
            return Err(format!("LimeSuite {}: the device scan failed{}", self.path, self.text()));
        }
        if n == 0 {
            return Ok(Vec::new());
        }
        // room for a few more, in case a radio was plugged in between the calls
        let room = n as usize + 4;
        let mut raw = vec![0 as c_char; room * INFO_LEN];
        // SAFETY: room entries of INFO_LEN bytes; the library writes one per radio
        let got = unsafe { (self.device_list)(raw.as_mut_ptr()) };
        let got = (got.max(0) as usize).min(room);
        Ok((0..got).map(|i| cstr(&raw[i * INFO_LEN..(i + 1) * INFO_LEN])).filter(|s| !s.is_empty()).collect())
    }
}

/// A C string in a fixed buffer.
pub fn cstr(b: &[c_char]) -> String {
    let bytes: Vec<u8> = b.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The names of an antenna list read into `MAX_NAMES` entries of
/// `NAME_LEN_MAX` bytes: 16 bytes apart (LimeSuite) or 64 (LimeSuiteNG).
pub fn names(raw: &[c_char], n: usize, ng: bool) -> Vec<String> {
    let n = n.min(MAX_NAMES);
    let stride = if ng || (n > 1 && raw[NAME_LEN_OLD] == 0 && raw[NAME_LEN_MAX] != 0) { NAME_LEN_MAX } else { NAME_LEN_OLD };
    (0..n).map(|i| cstr(&raw[i * stride..(i * stride + stride).min(raw.len())])).collect()
}
