// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! libbladeRF, loaded at run time from where Nuand's packages put it (port
//! of `BladeApi` in `legacy/core/src/source/source_bladerf.cpp`). The user
//! installs it from nuand.com or their distribution; it is not shipped.
//! Only receive functions are looked up: nothing here can transmit.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;

/// `struct bladerf_devinfo` (libbladeRF.h).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DevInfo {
    pub backend: c_int,
    pub serial: [c_char; 33],
    pub usb_bus: u8,
    pub usb_addr: u8,
    pub instance: c_uint,
    pub manufacturer: [c_char; 33],
    pub product: [c_char; 33],
}

/// `struct bladerf_range`.
#[repr(C)]
pub struct Range {
    pub min: i64,
    pub max: i64,
    pub step: i64,
    pub scale: f32,
}

impl Range {
    /// (min, max) in the unit of the call (Hz, dB ...).
    pub fn bounds(&self) -> (f64, f64) {
        let s = if self.scale > 0.0 {
            f64::from(self.scale)
        } else {
            1.0
        };
        (self.min as f64 * s, self.max as f64 * s)
    }
}

/// `BLADERF_CHANNEL_RX(n)`: RX1 = 0, RX2 = 2.
pub fn channel_rx(n: usize) -> c_int {
    (n.min(1) as c_int) << 1
}
/// `BLADERF_RX_X1`: one receive channel.
pub const RX_X1: c_int = 0;
/// `BLADERF_FORMAT_SC16_Q11`: 16-bit I and Q, +-2048 full scale.
pub const FORMAT_SC16_Q11: c_int = 0;
/// `bladerf_gain_mode`: DEFAULT is the board's own AGC, MGC manual.
pub const GAIN_DEFAULT: c_int = 0;
pub const GAIN_MGC: c_int = 1;
pub const GAIN_FASTATTACK: c_int = 2;
pub const GAIN_SLOWATTACK: c_int = 3;
pub const GAIN_HYBRID: c_int = 4;
/// `bladerf_xb`: the XB-200 transverter (a receive mixer and filters).
/// The XB-300 amplifier board is never attached here.
pub const XB_200: c_int = 2;
pub const ERR_TIMEOUT: c_int = -6;

pub type Dev = *mut c_void;
type FnList = unsafe extern "C" fn(*mut *mut DevInfo) -> c_int;
type FnFreeList = unsafe extern "C" fn(*mut DevInfo);
type FnOpen = unsafe extern "C" fn(*mut Dev, *const c_char) -> c_int;
type FnClose = unsafe extern "C" fn(Dev);
type FnSetFreq = unsafe extern "C" fn(Dev, c_int, u64) -> c_int;
type FnSetU = unsafe extern "C" fn(Dev, c_int, c_uint, *mut c_uint) -> c_int;
type FnSetI = unsafe extern "C" fn(Dev, c_int, c_int) -> c_int;
type FnRange = unsafe extern "C" fn(Dev, c_int, *mut *const Range) -> c_int;
type FnEnable = unsafe extern "C" fn(Dev, c_int, bool) -> c_int;
type FnSyncConfig =
    unsafe extern "C" fn(Dev, c_int, c_int, c_uint, c_uint, c_uint, c_uint) -> c_int;
type FnSyncRx = unsafe extern "C" fn(Dev, *mut c_void, c_uint, *mut c_void, c_uint) -> c_int;
type FnStrerror = unsafe extern "C" fn(c_int) -> *const c_char;
type FnDev = unsafe extern "C" fn(Dev) -> c_int;
type FnFpgaSize = unsafe extern "C" fn(Dev, *mut c_int) -> c_int;
type FnLoadFpga = unsafe extern "C" fn(Dev, *const c_char) -> c_int;
type FnBoardName = unsafe extern "C" fn(Dev) -> *const c_char;
type FnAttach = unsafe extern "C" fn(Dev, c_int) -> c_int;

/// The functions of the library. The optional ones are missing from older
/// versions.
pub struct Api {
    _lib: libloading::Library,
    pub path: String,
    pub get_device_list: FnList,
    pub free_device_list: FnFreeList,
    pub open: FnOpen,
    pub close: FnClose,
    pub set_frequency: FnSetFreq,
    pub set_sample_rate: FnSetU,
    pub set_bandwidth: FnSetU,
    pub set_gain: FnSetI,
    pub set_gain_mode: FnSetI,
    pub get_gain_range: FnRange,
    pub enable_module: FnEnable,
    pub sync_config: FnSyncConfig,
    pub sync_rx: FnSyncRx,
    strerror: Option<FnStrerror>,
    pub is_fpga_configured: Option<FnDev>,
    pub get_fpga_size: Option<FnFpgaSize>,
    pub load_fpga: Option<FnLoadFpga>,
    pub get_board_name: Option<FnBoardName>,
    pub get_frequency_range: Option<FnRange>,
    pub get_sample_rate_range: Option<FnRange>,
    /// bladeRF 2.0 only (libbladeRF 2.4 and later).
    pub set_bias_tee: Option<FnEnable>,
    pub expansion_attach: Option<FnAttach>,
}

// SAFETY: the library's functions may be called from any thread (libbladeRF
// locks each device itself); the struct holds only function pointers.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

/// Where Nuand's packages and installers put the library.
fn lib_names() -> Vec<String> {
    let mut v = Vec::new();
    // a library elsewhere (a build of the user's own, or a test stand-in)
    if let Ok(p) = std::env::var("RUSTY_AIR_SDR_BLADERF_LIB") {
        v.push(p);
    }
    if cfg!(windows) {
        for env in ["ProgramW6432", "ProgramFiles"] {
            if let Ok(pf) = std::env::var(env) {
                v.push(format!("{pf}\\bladeRF\\x64\\bladeRF.dll"));
                v.push(format!("{pf}\\bladeRF\\bladeRF.dll"));
            }
        }
        v.push("bladeRF.dll".into());
        v.push("libbladeRF.dll".into());
    } else if cfg!(target_os = "macos") {
        for dir in [
            "/opt/homebrew/lib/",
            "/usr/local/lib/",
            "/opt/local/lib/",
            "",
        ] {
            v.push(format!("{dir}libbladeRF.2.dylib"));
            v.push(format!("{dir}libbladeRF.dylib"));
        }
    } else {
        v.push("libbladeRF.so.2".into());
        v.push("libbladeRF.so".into());
        for dir in ["/usr/local/lib/", "/usr/lib/"] {
            v.push(format!("{dir}libbladeRF.so.2"));
        }
    }
    v
}

fn load() -> Option<Api> {
    for name in lib_names() {
        // SAFETY: loading libbladeRF runs its initialisers, as every program
        // that uses it does.
        let Ok(lib) = (unsafe { libloading::Library::new(&name) }) else {
            continue;
        };
        macro_rules! get {
            ($n:literal) => {
                // SAFETY: the symbol has this signature in libbladeRF 2.x.
                match unsafe { lib.get($n) } {
                    Ok(f) => *f,
                    Err(_) => {
                        log::warn!(
                            "libbladeRF {name} lacks {} (too old?)",
                            String::from_utf8_lossy($n)
                        );
                        continue;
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
            get_device_list: get!(b"bladerf_get_device_list"),
            free_device_list: get!(b"bladerf_free_device_list"),
            open: get!(b"bladerf_open"),
            close: get!(b"bladerf_close"),
            set_frequency: get!(b"bladerf_set_frequency"),
            set_sample_rate: get!(b"bladerf_set_sample_rate"),
            set_bandwidth: get!(b"bladerf_set_bandwidth"),
            set_gain: get!(b"bladerf_set_gain"),
            set_gain_mode: get!(b"bladerf_set_gain_mode"),
            get_gain_range: get!(b"bladerf_get_gain_range"),
            enable_module: get!(b"bladerf_enable_module"),
            sync_config: get!(b"bladerf_sync_config"),
            sync_rx: get!(b"bladerf_sync_rx"),
            strerror: opt!(b"bladerf_strerror"),
            is_fpga_configured: opt!(b"bladerf_is_fpga_configured"),
            get_fpga_size: opt!(b"bladerf_get_fpga_size"),
            load_fpga: opt!(b"bladerf_load_fpga"),
            get_board_name: opt!(b"bladerf_get_board_name"),
            get_frequency_range: opt!(b"bladerf_get_frequency_range"),
            get_sample_rate_range: opt!(b"bladerf_get_sample_rate_range"),
            set_bias_tee: opt!(b"bladerf_set_bias_tee"),
            expansion_attach: opt!(b"bladerf_expansion_attach"),
            path: name,
            _lib: lib,
        };
        log::info!("libbladeRF {}", api.path);
        return Some(api);
    }
    None
}

/// The library, loaded once; None when it is not installed.
pub fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        if std::env::var_os("RUSTY_AIR_SDR_NO_BLADERF").is_some() {
            return None;
        }
        load()
    })
    .as_ref()
}

/// A C string of a fixed-size field, up to its first zero.
pub fn text(field: &[c_char]) -> String {
    let b: Vec<u8> = field
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&b).trim().to_owned()
}

impl Api {
    /// The library's words for an error code, with the code.
    pub fn err(&self, code: c_int) -> String {
        let t = self.strerror.and_then(|f| {
            // SAFETY: bladerf_strerror returns a static string or null
            let p = unsafe { f(code) };
            (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
        });
        format!(
            "{} ({code})",
            t.filter(|s| !s.is_empty())
                .unwrap_or_else(|| "error".into())
        )
    }

    /// The board name ("bladerf1", "bladerf2"), empty when not known.
    pub(crate) fn board(&self, dev: Dev) -> String {
        let Some(f) = self.get_board_name else {
            return String::new();
        };
        // SAFETY: dev is open; the name is a static string or null
        let p = unsafe { f(dev) };
        if p.is_null() {
            String::new()
        } else {
            // SAFETY: as above
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        }
    }

    /// A range call's (min, max), None when the library has no answer.
    pub(crate) fn range(&self, f: Option<FnRange>, dev: Dev, ch: c_int) -> Option<(f64, f64)> {
        let mut r: *const Range = std::ptr::null();
        // SAFETY: dev is open; the library points r at its own constant range
        let ok = f.is_some_and(|f| unsafe { f(dev, ch, &mut r) } == 0) && !r.is_null();
        // SAFETY: r is valid when the call succeeded
        ok.then(|| unsafe { &*r }.bounds())
            .filter(|(lo, hi)| hi > lo)
    }
}

/// The radios the library sees.
pub(crate) fn devices(a: &Api) -> Vec<DevInfo> {
    let mut list: *mut DevInfo = std::ptr::null_mut();
    // SAFETY: the library allocates the list, freed below
    let n = unsafe { (a.get_device_list)(&mut list) };
    if n <= 0 || list.is_null() {
        return Vec::new();
    }
    // SAFETY: the list holds n entries until it is freed
    let v = unsafe { std::slice::from_raw_parts(list, n.min(16) as usize) }.to_vec();
    // SAFETY: the list came from get_device_list
    unsafe { (a.free_device_list)(list) };
    v
}
