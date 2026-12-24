// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The library's functions, its loading and the device list.

use crate::Radio;
use crate::load;
use rusty_air_sdr_core::Result;
use std::ffi::{CStr, c_char, c_int};
use std::sync::{Mutex, MutexGuard, OnceLock};
pub(super) const REF_TOP_DBM: f64 = 20.0;
pub(super) const REF_STEP_DB: f64 = 5.0;
pub(super) const AUTO: c_int = -1;
pub(super) const DATA_32FC: c_int = 0;
pub(super) const IQ_STREAMING: c_int = 3;

/// The three libraries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Bb,
    Sp,
    Sm,
}

impl Family {
    pub const ALL: [Family; 3] = [Family::Bb, Family::Sp, Family::Sm];
    pub(super) fn stem(self) -> &'static str {
        match self {
            Family::Bb => "bb_api",
            Family::Sp => "sp_api",
            Family::Sm => "sm_api",
        }
    }
    pub fn driver(self) -> &'static str {
        match self {
            Family::Bb => "signalhound-bb",
            Family::Sp => "signalhound-sp",
            Family::Sm => "signalhound-sm",
        }
    }
    pub(super) fn base_rate(self) -> f64 {
        match self {
            Family::Bb => 40e6,
            Family::Sp => 61.44e6,
            Family::Sm => 50e6,
        }
    }
    pub(super) fn steps(self) -> u32 {
        if self == Family::Sm { 13 } else { 14 }
    }
    /// The gain at which the reference level stops adding sensitivity.
    pub(super) fn gain_max(self) -> f64 {
        if self == Family::Sp { 50.0 } else { 60.0 }
    }
    /// The widest bandwidth for a decimation step.
    pub fn bandwidth(self, step: u32) -> f64 {
        const BB: [f64; 14] = [27e6, 17.8e6, 8e6, 3.75e6, 2e6, 1e6, 0.5e6, 0.25e6, 140e3, 65e3, 30e3, 15e3, 8e3, 4e3];
        match self {
            Family::Bb => BB[step.min(13) as usize],
            Family::Sp => 40e6 / f64::from(1u32 << step),
            Family::Sm if step == 0 => 41.5e6,
            Family::Sm => 38.4e6 / f64::from(1u32 << step),
        }
    }
    pub(super) fn range(self, model: &str) -> (f64, f64) {
        match self {
            Family::Bb => (9e3, if model == "BB60D" { 6.4e9 } else { 6e9 }),
            Family::Sp => (9e3, 15e9),
            Family::Sm => (100e3, if model.starts_with("SM435") { 44.2e9 } else { 20.6e9 }),
        }
    }
}

pub(super) type FnDev = unsafe extern "C" fn(c_int) -> c_int;
pub(super) type FnSetI = unsafe extern "C" fn(c_int, c_int) -> c_int;
pub(super) type FnSetD = unsafe extern "C" fn(c_int, f64) -> c_int;
pub(super) type FnParams = unsafe extern "C" fn(c_int, *mut f64, *mut f64) -> c_int;
pub(super) type FnBbGetIq =
    unsafe extern "C" fn(c_int, *mut f32, c_int, *mut c_int, c_int, c_int, *mut c_int, *mut c_int, *mut c_int, *mut c_int) -> c_int;
pub(super) type FnGetIq = unsafe extern "C" fn(c_int, *mut f32, c_int, *mut f64, c_int, *mut i64, c_int, *mut c_int, *mut c_int) -> c_int;

/// One library's functions, the BB, SP and SM shapes side by side.
pub(super) struct Api {
    pub(super) _lib: libloading::Library,
    pub(super) fam: Family,
    pub(super) open: unsafe extern "C" fn(*mut c_int, c_int) -> c_int,
    pub(super) close: FnDev,
    pub(super) abort: FnDev,
    pub(super) ref_level: FnSetD,
    pub(super) centre: FnSetD,
    pub(super) params: FnParams,
    pub(super) err_string: Option<unsafe extern "C" fn(c_int) -> *const c_char>,
    // BB
    pub(super) bb_list: Option<unsafe extern "C" fn(*mut c_int, *mut c_int, *mut c_int) -> c_int>,
    pub(super) bb_gain_atten: Option<unsafe extern "C" fn(c_int, c_int, c_int) -> c_int>,
    pub(super) bb_configure_iq: Option<unsafe extern "C" fn(c_int, c_int, f64) -> c_int>,
    pub(super) bb_initiate: Option<unsafe extern "C" fn(c_int, u32, u32) -> c_int>,
    pub(super) bb_io: Option<unsafe extern "C" fn(c_int, u32, u32) -> c_int>,
    pub(super) bb_get_iq: Option<FnBbGetIq>,
    // SP and SM
    pub(super) sp_list: Option<unsafe extern "C" fn(*mut c_int, *mut c_int) -> c_int>,
    pub(super) sm_list: Option<unsafe extern "C" fn(*mut c_int, *mut c_int, *mut c_int) -> c_int>,
    pub(super) attenuator: Option<FnSetI>,
    pub(super) decimation: Option<FnSetI>,
    pub(super) configure: Option<FnSetI>,
    pub(super) reference: Option<FnSetI>,
    pub(super) preselector: Option<FnSetI>,
    pub(super) sp_filter: Option<FnSetI>,
    pub(super) sp_bandwidth: Option<FnSetD>,
    pub(super) sm_bandwidth: Option<unsafe extern "C" fn(c_int, c_int, f64) -> c_int>,
    pub(super) get_iq: Option<FnGetIq>,
    pub(super) data_type: FnSetI,
    /// The library's calls take turns.
    pub(super) mu: Mutex<()>,
}

pub(super) fn lib_names(stem: &str) -> Vec<String> {
    let file = if cfg!(windows) {
        format!("{stem}.dll")
    } else if cfg!(target_os = "macos") {
        format!("lib{stem}.dylib")
    } else {
        format!("lib{stem}.so")
    };
    let mut v = Vec::new();
    if let Ok(d) = std::env::var("RUSTY_AIR_SDR_SIGNALHOUND_DIR") {
        v.push(format!("{d}/{file}"));
    }
    if cfg!(windows) {
        // Spike's folder has the three libraries (and ftd2xx for bb_api)
        for var in ["ProgramW6432", "ProgramFiles"] {
            if let Ok(pf) = std::env::var(var) {
                v.push(format!("{pf}\\Signal Hound\\Spike\\{file}"));
            }
        }
    } else {
        for d in ["/usr/local/lib/", "/usr/lib/"] {
            v.push(format!("{d}{file}"));
        }
    }
    v.push(file);
    v
}

pub(super) fn env(fam: Family) -> &'static str {
    match fam {
        Family::Bb => "RUSTY_AIR_SDR_BB_API_LIB",
        Family::Sp => "RUSTY_AIR_SDR_SP_API_LIB",
        Family::Sm => "RUSTY_AIR_SDR_SM_API_LIB",
    }
}

pub(super) fn load_api(fam: Family) -> Option<Api> {
    let (lib, name) = load::open(env(fam), &lib_names(fam.stem())).ok()?;
    macro_rules! opt {
        ($n:literal) => {
            // SAFETY: the symbol has this signature in Signal Hound's API
            unsafe { load::sym(&lib, $n) }
        };
    }
    let (p, names): (&str, [&[u8]; 6]) = match fam {
        Family::Bb => (
            "bb",
            [
                b"bbOpenDeviceBySerialNumber",
                b"bbCloseDevice",
                b"bbAbort",
                b"bbConfigureRefLevel",
                b"bbConfigureIQCenter",
                b"bbQueryIQParameters",
            ],
        ),
        Family::Sp => (
            "sp",
            [b"spOpenDeviceBySerial", b"spCloseDevice", b"spAbort", b"spSetRefLevel", b"spSetIQCenterFreq", b"spGetIQParameters"],
        ),
        Family::Sm => (
            "sm",
            [b"smOpenDeviceBySerial", b"smCloseDevice", b"smAbort", b"smSetRefLevel", b"smSetIQCenterFreq", b"smGetIQParameters"],
        ),
    };
    let data_name: &[u8] = match fam {
        Family::Bb => b"bbConfigureIQDataType",
        Family::Sp => b"spSetIQDataType",
        Family::Sm => b"smSetIQDataType",
    };
    // SAFETY: as above, for each name with its type
    let (open, close, abort, ref_level, centre, params, data_type) = unsafe {
        (
            load::sym(&lib, names[0]),
            load::sym::<FnDev>(&lib, names[1]),
            load::sym::<FnDev>(&lib, names[2]),
            load::sym::<FnSetD>(&lib, names[3]),
            load::sym::<FnSetD>(&lib, names[4]),
            load::sym::<FnParams>(&lib, names[5]),
            load::sym::<FnSetI>(&lib, data_name),
        )
    };
    let (Some(open), Some(close), Some(abort), Some(ref_level), Some(centre), Some(params), Some(data_type)) =
        (open, close, abort, ref_level, centre, params, data_type)
    else {
        log::warn!("{name} lacks a function this driver needs ({p} API too old?)");
        return None;
    };
    let a = Api {
        fam,
        open,
        close,
        abort,
        ref_level,
        centre,
        params,
        data_type,
        err_string: match fam {
            Family::Bb => opt!(b"bbGetErrorString"),
            Family::Sp => opt!(b"spGetErrorString"),
            Family::Sm => opt!(b"smGetErrorString"),
        },
        bb_list: opt!(b"bbGetSerialNumberList2"),
        bb_gain_atten: opt!(b"bbConfigureGainAtten"),
        bb_configure_iq: opt!(b"bbConfigureIQ"),
        bb_initiate: opt!(b"bbInitiate"),
        bb_io: opt!(b"bbConfigureIO"),
        bb_get_iq: opt!(b"bbGetIQUnpacked"),
        sp_list: opt!(b"spGetDeviceList"),
        sm_list: opt!(b"smGetDeviceList2"),
        attenuator: match fam {
            Family::Sp => opt!(b"spSetAttenuator"),
            _ => opt!(b"smSetAttenuator"),
        },
        decimation: match fam {
            Family::Sp => opt!(b"spSetIQSampleRate"),
            _ => opt!(b"smSetIQSampleRate"),
        },
        configure: match fam {
            Family::Sp => opt!(b"spConfigure"),
            _ => opt!(b"smConfigure"),
        },
        reference: match fam {
            Family::Sp => opt!(b"spSetReference"),
            _ => opt!(b"smSetReference"),
        },
        preselector: match fam {
            Family::Sp => opt!(b"spSetPreselector"),
            _ => opt!(b"smSetPreselector"),
        },
        sp_filter: opt!(b"spSetIQSoftwareFilter"),
        sp_bandwidth: opt!(b"spSetIQBandwidth"),
        sm_bandwidth: opt!(b"smSetIQBandwidth"),
        get_iq: match fam {
            Family::Sp => opt!(b"spGetIQ"),
            _ => opt!(b"smGetIQ"),
        },
        mu: Mutex::new(()),
        _lib: lib,
    };
    let complete = match fam {
        Family::Bb => {
            a.bb_list.is_some()
                && a.bb_gain_atten.is_some()
                && a.bb_configure_iq.is_some()
                && a.bb_initiate.is_some()
                && a.bb_get_iq.is_some()
        }
        Family::Sp | Family::Sm => {
            (if fam == Family::Sp { a.sp_list.is_some() } else { a.sm_list.is_some() })
                && a.attenuator.is_some()
                && a.decimation.is_some()
                && a.configure.is_some()
                && a.get_iq.is_some()
        }
    };
    if !complete {
        log::warn!("{name} lacks a function this driver needs ({p} API too old?)");
        return None;
    }
    Some(a)
}

pub(super) fn api(fam: Family) -> Option<&'static Api> {
    static APIS: [OnceLock<Option<Api>>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    APIS[fam as usize].get_or_init(|| load_api(fam)).as_ref()
}

impl Api {
    pub(super) fn lock(&self) -> MutexGuard<'_, ()> {
        self.mu.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn text(&self, s: c_int) -> String {
        let t = self.err_string.and_then(|f| {
            // SAFETY: the library returns a static string or null
            let p = unsafe { f(s) };
            (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
        });
        format!("{} ({s})", t.filter(|t| !t.is_empty()).unwrap_or_else(|| "error".into()))
    }

    /// (serial, model) of the devices the library sees.
    pub(super) fn devices(&self) -> Vec<(c_int, &'static str)> {
        let _g = self.lock();
        let mut serials = [0 as c_int; 16];
        let mut types = [0 as c_int; 16];
        let mut n: c_int = 0;
        // SAFETY: the arrays hold more entries than each API's maximum
        // (BB 8, SP 9, SM 16); SP takes their size in n
        let ok = unsafe {
            match self.fam {
                Family::Bb => self.bb_list.map(|f| f(serials.as_mut_ptr(), types.as_mut_ptr(), &mut n)),
                Family::Sp => {
                    n = 9;
                    self.sp_list.map(|f| f(serials.as_mut_ptr(), &mut n))
                }
                Family::Sm => self.sm_list.map(|f| f(serials.as_mut_ptr(), types.as_mut_ptr(), &mut n)),
            }
        };
        if ok.is_none_or(|s| s < 0) {
            return Vec::new();
        }
        (0..(n.max(0) as usize).min(16))
            .filter_map(|i| {
                let model = match (self.fam, types[i]) {
                    (Family::Bb, 1) => "BB60A",
                    (Family::Bb, 2) => "BB60C",
                    (Family::Bb, 3) => "BB60D",
                    (Family::Bb, _) => "BB60",
                    (Family::Sp, _) => "SP145",
                    (Family::Sm, 0) => "SM200A",
                    (Family::Sm, 1) => "SM200B",
                    (Family::Sm, 3) => "SM435B",
                    // 10 GbE models on their USB port: not streamed by this driver
                    (Family::Sm, 2 | 4) => return None,
                    (Family::Sm, _) => "SM200",
                };
                Some((serials[i], model))
            })
            .collect()
    }
}

/// The analysers of the Signal Hound libraries that are installed.
pub fn list() -> Vec<Radio> {
    let mut v = Vec::new();
    for fam in Family::ALL {
        let Some(a) = api(fam) else { continue };
        for (serial, model) in a.devices() {
            v.push(Radio { driver: fam.driver(), args: format!("serial={serial}"), name: format!("Signal Hound {model} {serial}") });
        }
    }
    v
}

pub const INSTALL_HINT: &str = "Signal Hound analysers need Signal Hound's API library (bb_api, sp_api or sm_api), which comes \
     with Spike and with Signal Hound's SDK (signalhound.com); install Spike, then look for radios again";

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub serial: Option<i32>,
    pub ext_ref: bool,
    pub presel: bool,
    pub ppm: f64,
    pub rate: Option<f64>,
    pub center: Option<f64>,
    pub gain_db: Option<f64>,
}

impl Options {
    pub fn from_args(a: &crate::Args) -> Result<Options> {
        Ok(Options {
            serial: a.num("serial")?.map(|s| s as i32),
            ext_ref: a.get("clock") == Some("external"),
            presel: a.flag_or("presel", true)?,
            ppm: a.num_or("ppm", 0.0)?,
            rate: a.num("rate")?,
            center: a.num("freq")?,
            gain_db: a.num("gain")?,
        })
    }
}

/// The device's reference level for a wanted one: on the 5 dB grid, at or
/// above it.
pub fn device_ref(r: f64) -> f64 {
    REF_TOP_DBM.min((r / REF_STEP_DB - 1e-9).ceil() * REF_STEP_DB)
}
