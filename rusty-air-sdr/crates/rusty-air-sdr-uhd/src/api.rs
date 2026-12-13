// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! UHD's library, loaded at run time from the user's install (port of
//! `UhdApi` in `legacy/core/src/source/source_usrp.cpp`). Not shipped: the
//! user installs UHD from Ettus (or their package manager) and runs
//! `uhd_images_downloader` once.

use super::ffi::{self, Err, FnHandleOut, Range, StrVec, Usrp};
use std::ffi::{CString, c_char};
use std::sync::OnceLock;

/// The functions of the library this driver calls. The ones in `Option`
/// are missing from some versions; the driver works without them.
pub struct Api {
    _lib: libloading::Library,
    pub path: String,
    find: ffi::FnFind,
    strvec_make: FnHandleOut,
    strvec_free: FnHandleOut,
    strvec_size: ffi::FnStrVecSize,
    strvec_at: ffi::FnStrVecAt,
    pub make: ffi::FnMake,
    pub free: FnHandleOut,
    pub set_rx_rate: ffi::FnSetRate,
    pub get_rx_rate: ffi::FnGetRate,
    pub get_rx_rates: ffi::FnChanRange,
    pub set_rx_freq: ffi::FnSetFreq,
    pub get_rx_freq: ffi::FnGetFreq,
    pub set_rx_gain: ffi::FnSetGain,
    pub get_rx_gain: ffi::FnGetGain,
    pub get_rx_gain_range: ffi::FnGainRange,
    pub set_rx_bandwidth: ffi::FnSetBw,
    pub get_rx_stream: ffi::FnGetStream,
    pub rx_streamer_make: FnHandleOut,
    pub rx_streamer_free: FnHandleOut,
    pub rx_streamer_max_num_samps: ffi::FnMaxSamps,
    pub rx_streamer_recv: ffi::FnRecv,
    pub rx_streamer_issue_stream_cmd: ffi::FnStreamCmd,
    pub rx_metadata_make: FnHandleOut,
    pub rx_metadata_free: FnHandleOut,
    pub rx_metadata_error_code: ffi::FnMdErr,
    range_make: FnHandleOut,
    range_free: FnHandleOut,
    range_start: ffi::FnRangeEnd,
    range_stop: ffi::FnRangeEnd,
    get_last_error: Option<ffi::FnLastError>,
    usrp_last_error: Option<ffi::FnUsrpLastError>,
    pub get_rx_freq_range: Option<ffi::FnChanRange>,
    pub get_rx_num_channels: Option<ffi::FnNumChannels>,
    pub get_rx_antennas: Option<ffi::FnChanStrings>,
    pub set_rx_antenna: Option<ffi::FnSetAntenna>,
    pub get_rx_gain_names: Option<ffi::FnChanStrings>,
    pub set_rx_agc: Option<ffi::FnSetAgc>,
    pub set_clock_source: Option<ffi::FnSetSource>,
    pub set_time_source: Option<ffi::FnSetSource>,
    pub get_clock_sources: Option<ffi::FnChanStrings>,
    pub get_time_sources: Option<ffi::FnChanStrings>,
    pub get_mboard_sensor: Option<ffi::FnMboardSensor>,
    pub sensor_make: Option<FnHandleOut>,
    pub sensor_free: Option<FnHandleOut>,
    pub sensor_to_bool: Option<ffi::FnSensorBool>,
}

/// Where UHD's installers and packages put the library, newest first.
fn lib_names() -> Vec<String> {
    let mut v = Vec::new();
    if cfg!(windows) {
        // the Ettus installer's uhd.dll (on the PATH, or in its bin folder) first
        v.push("uhd.dll".into());
        for env in ["ProgramW6432", "ProgramFiles"] {
            if let Ok(pf) = std::env::var(env) {
                v.push(format!("{pf}\\UHD\\bin\\uhd.dll"));
            }
        }
        v.push("libuhd.dll".into());
    } else if cfg!(target_os = "macos") {
        for dir in [
            "",
            "/opt/homebrew/lib/",
            "/usr/local/lib/",
            "/opt/local/lib/",
        ] {
            v.push(format!("{dir}libuhd.dylib"));
        }
    } else {
        v.push("libuhd.so".into());
        for ver in [
            "4.9.0", "4.8.0", "4.7.0", "4.6.0", "4.5.0", "4.4.0", "4.3.0", "4.2.0", "4.1.0",
            "4.0.0", "3.15.0",
        ] {
            v.push(format!("libuhd.so.{ver}"));
        }
        v.push("/usr/local/lib/libuhd.so".into());
    }
    v
}

fn load_from(name: &str) -> Option<Api> {
    // SAFETY: loading UHD runs its initialisers, as every program that uses it does.
    let lib = unsafe { libloading::Library::new(name) }.ok()?;
    macro_rules! get {
        ($n:literal) => {
            // SAFETY: the symbol has this signature in UHD 3.15 and 4.x (ffi.rs).
            match unsafe { lib.get($n) } {
                Ok(f) => *f,
                Err(_) => {
                    log::warn!(
                        "UHD library {name} lacks {} (older than 3.15?)",
                        String::from_utf8_lossy($n)
                    );
                    return None;
                }
            }
        };
    }
    macro_rules! opt {
        ($n:literal) => {
            // SAFETY: as above; missing in some versions
            unsafe { lib.get($n) }.ok().map(|f| *f)
        };
    }
    Some(Api {
        find: get!(b"uhd_usrp_find"),
        strvec_make: get!(b"uhd_string_vector_make"),
        strvec_free: get!(b"uhd_string_vector_free"),
        strvec_size: get!(b"uhd_string_vector_size"),
        strvec_at: get!(b"uhd_string_vector_at"),
        make: get!(b"uhd_usrp_make"),
        free: get!(b"uhd_usrp_free"),
        set_rx_rate: get!(b"uhd_usrp_set_rx_rate"),
        get_rx_rate: get!(b"uhd_usrp_get_rx_rate"),
        get_rx_rates: get!(b"uhd_usrp_get_rx_rates"),
        set_rx_freq: get!(b"uhd_usrp_set_rx_freq"),
        get_rx_freq: get!(b"uhd_usrp_get_rx_freq"),
        set_rx_gain: get!(b"uhd_usrp_set_rx_gain"),
        get_rx_gain: get!(b"uhd_usrp_get_rx_gain"),
        get_rx_gain_range: get!(b"uhd_usrp_get_rx_gain_range"),
        set_rx_bandwidth: get!(b"uhd_usrp_set_rx_bandwidth"),
        get_rx_stream: get!(b"uhd_usrp_get_rx_stream"),
        rx_streamer_make: get!(b"uhd_rx_streamer_make"),
        rx_streamer_free: get!(b"uhd_rx_streamer_free"),
        rx_streamer_max_num_samps: get!(b"uhd_rx_streamer_max_num_samps"),
        rx_streamer_recv: get!(b"uhd_rx_streamer_recv"),
        rx_streamer_issue_stream_cmd: get!(b"uhd_rx_streamer_issue_stream_cmd"),
        rx_metadata_make: get!(b"uhd_rx_metadata_make"),
        rx_metadata_free: get!(b"uhd_rx_metadata_free"),
        rx_metadata_error_code: get!(b"uhd_rx_metadata_error_code"),
        range_make: get!(b"uhd_meta_range_make"),
        range_free: get!(b"uhd_meta_range_free"),
        range_start: get!(b"uhd_meta_range_start"),
        range_stop: get!(b"uhd_meta_range_stop"),
        get_last_error: opt!(b"uhd_get_last_error"),
        usrp_last_error: opt!(b"uhd_usrp_last_error"),
        get_rx_freq_range: opt!(b"uhd_usrp_get_rx_freq_range"),
        get_rx_num_channels: opt!(b"uhd_usrp_get_rx_num_channels"),
        get_rx_antennas: opt!(b"uhd_usrp_get_rx_antennas"),
        set_rx_antenna: opt!(b"uhd_usrp_set_rx_antenna"),
        get_rx_gain_names: opt!(b"uhd_usrp_get_rx_gain_names"),
        set_rx_agc: opt!(b"uhd_usrp_set_rx_agc"),
        set_clock_source: opt!(b"uhd_usrp_set_clock_source"),
        set_time_source: opt!(b"uhd_usrp_set_time_source"),
        get_clock_sources: opt!(b"uhd_usrp_get_clock_sources"),
        get_time_sources: opt!(b"uhd_usrp_get_time_sources"),
        get_mboard_sensor: opt!(b"uhd_usrp_get_mboard_sensor"),
        sensor_make: opt!(b"uhd_sensor_value_make"),
        sensor_free: opt!(b"uhd_sensor_value_free"),
        sensor_to_bool: opt!(b"uhd_sensor_value_to_bool"),
        path: name.to_owned(),
        _lib: lib,
    })
}

/// The library, loaded once; None when UHD is not installed (or
/// `RUSTYAIRSDR_NO_UHD` is set). Never unloaded: UHD keeps threads and
/// static state until the program ends.
pub fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    if std::env::var_os("RUSTYAIRSDR_NO_UHD").is_some() {
        return None;
    }
    API.get_or_init(|| {
        let a = lib_names().iter().find_map(|n| load_from(n));
        if let Some(a) = &a {
            log::info!("UHD library {}", a.path);
        }
        a
    })
    .as_ref()
}

/// A C string for UHD; a NUL inside (never in real arguments) ends it.
pub fn cstr(s: &str) -> CString {
    CString::new(s.split('\0').next().unwrap_or("")).unwrap_or_default()
}

/// One line of at most 400 characters from a C buffer.
pub fn one_line(b: &[c_char]) -> String {
    let bytes: Vec<u8> = b
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| *c as u8)
        .collect();
    let t: String = String::from_utf8_lossy(&bytes)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > 400 {
        format!("{}...", t.chars().take(400).collect::<String>())
    } else {
        t
    }
}

impl Api {
    /// UHD's own text for the last failure (of `dev`, else of the library).
    pub(crate) fn text(&self, dev: Usrp) -> String {
        let mut b = [0 as c_char; 1024];
        if let Some(f) = self.usrp_last_error
            && !dev.is_null()
        {
            // SAFETY: writes at most len bytes into b
            unsafe { f(dev, b.as_mut_ptr(), b.len()) };
        }
        if b[0] == 0
            && let Some(f) = self.get_last_error
        {
            // SAFETY: as above
            unsafe { f(b.as_mut_ptr(), b.len()) };
        }
        one_line(&b)
    }

    /// A list of strings that `fill` writes into a new string vector.
    pub fn strings(&self, fill: impl FnOnce(*mut StrVec) -> Err) -> Option<Vec<String>> {
        let mut v: StrVec = std::ptr::null_mut();
        // SAFETY: makes a vector for the library to fill
        if unsafe { (self.strvec_make)(&mut v) } != ffi::ERROR_NONE || v.is_null() {
            return None;
        }
        let mut out = None;
        let mut n = 0usize;
        if fill(&mut v) == ffi::ERROR_NONE
            && !v.is_null()
            && unsafe { (self.strvec_size)(v, &mut n) } == ffi::ERROR_NONE
        {
            let mut list = Vec::new();
            for i in 0..n.min(64) {
                let mut b = [0 as c_char; 512];
                // SAFETY: writes at most len bytes into b
                if unsafe { (self.strvec_at)(v, i, b.as_mut_ptr(), b.len()) } == ffi::ERROR_NONE {
                    let s = one_line(&b);
                    if !s.is_empty() {
                        list.push(s);
                    }
                }
            }
            out = Some(list);
        }
        // SAFETY: the vector made above
        unsafe { (self.strvec_free)(&mut v) };
        out
    }

    /// The device address strings of the USRPs that match `hint`.
    pub fn find(&self, hint: &str) -> Vec<String> {
        let h = cstr(hint);
        // SAFETY: the vector is the library's, made by `strings`
        self.strings(|v| unsafe { (self.find)(h.as_ptr(), v) })
            .unwrap_or_default()
    }

    /// The start and stop of a range that `fill` writes.
    pub fn range(&self, fill: impl FnOnce(Range) -> Err) -> Option<(f64, f64)> {
        let mut r: Range = std::ptr::null_mut();
        // SAFETY: makes a range for the library to fill
        if unsafe { (self.range_make)(&mut r) } != ffi::ERROR_NONE || r.is_null() {
            return None;
        }
        let (mut a, mut b) = (0.0, 0.0);
        // SAFETY: the range made above; writes one double each
        let ok = fill(r) == ffi::ERROR_NONE
            && unsafe { (self.range_start)(r, &mut a) } == ffi::ERROR_NONE
            && unsafe { (self.range_stop)(r, &mut b) } == ffi::ERROR_NONE;
        // SAFETY: the range made above
        unsafe { (self.range_free)(&mut r) };
        (ok && b >= a).then_some((a, b))
    }
}
