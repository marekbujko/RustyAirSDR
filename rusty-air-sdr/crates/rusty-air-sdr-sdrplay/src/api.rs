// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The SDRplay API library, loaded at run time from where SDRplay's
//! installer puts it (port of `SdrplayApi` in
//! `legacy/core/src/source/source_sdrplay.cpp`). The user installs it from
//! sdrplay.com; it is not shipped.

use super::ffi::{self, CallbackFns, Device, DeviceParams, ErrorInfo};
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Mutex, OnceLock};

type FnVoid = unsafe extern "C" fn() -> ffi::Err;
type FnVersion = unsafe extern "C" fn(*mut f32) -> ffi::Err;
type FnGetDevices = unsafe extern "C" fn(*mut Device, *mut u32, u32) -> ffi::Err;
type FnDevice = unsafe extern "C" fn(*mut Device) -> ffi::Err;
type FnErrString = unsafe extern "C" fn(ffi::Err) -> *const c_char;
type FnLastError = unsafe extern "C" fn(*mut Device) -> *mut ErrorInfo;
type FnParams = unsafe extern "C" fn(*mut c_void, *mut *mut DeviceParams) -> ffi::Err;
type FnInit = unsafe extern "C" fn(*mut c_void, *mut CallbackFns, *mut c_void) -> ffi::Err;
type FnUninit = unsafe extern "C" fn(*mut c_void) -> ffi::Err;
type FnUpdate = unsafe extern "C" fn(*mut c_void, i32, u32, u32) -> ffi::Err;

/// The functions of the library.
pub struct Api {
    _lib: libloading::Library,
    pub path: String,
    open: FnVoid,
    version: FnVersion,
    pub lock: FnVoid,
    pub unlock: FnVoid,
    pub get_devices: FnGetDevices,
    pub select: FnDevice,
    pub release: FnDevice,
    err_string: FnErrString,
    last_error: Option<FnLastError>,
    pub params: FnParams,
    pub init: FnInit,
    pub uninit: FnUninit,
    pub update: FnUpdate,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    opened: bool,
    version: f32,
    problem: String,
}

/// Where the installer puts the library.
fn lib_names() -> Vec<String> {
    let mut v = Vec::new();
    if cfg!(windows) {
        for env in ["ProgramW6432", "ProgramFiles"] {
            if let Ok(pf) = std::env::var(env) {
                v.push(format!("{pf}\\SDRplay\\API\\x64\\sdrplay_api.dll"));
            }
        }
        v.push("C:\\Program Files\\SDRplay\\API\\x64\\sdrplay_api.dll".into());
        v.push("sdrplay_api.dll".into());
    } else {
        // macOS too installs a .so
        for dir in ["/usr/local/lib/", "/usr/lib/", "/opt/homebrew/lib/"] {
            v.push(format!("{dir}libsdrplay_api.so.3"));
            v.push(format!("{dir}libsdrplay_api.so"));
        }
        v.push("libsdrplay_api.so.3".into());
        v.push("libsdrplay_api.so".into());
    }
    v
}

fn load() -> Option<Api> {
    for name in lib_names() {
        // SAFETY: loading the SDRplay library runs its initialisers, as every
        // program that uses the API does.
        let Ok(lib) = (unsafe { libloading::Library::new(&name) }) else {
            continue;
        };
        macro_rules! get {
            ($n:literal) => {
                // SAFETY: the symbol has this signature in API 3.x (ffi.rs).
                match unsafe { lib.get($n) } {
                    Ok(f) => *f,
                    Err(_) => {
                        log::warn!(
                            "SDRplay API library {name} lacks {} (older than 3.x?)",
                            String::from_utf8_lossy($n)
                        );
                        return None;
                    }
                }
            };
        }
        // SAFETY: as above
        let last_error = unsafe { lib.get::<FnLastError>(b"sdrplay_api_GetLastError") }
            .ok()
            .map(|f| *f);
        let api = Api {
            open: get!(b"sdrplay_api_Open"),
            version: get!(b"sdrplay_api_ApiVersion"),
            lock: get!(b"sdrplay_api_LockDeviceApi"),
            unlock: get!(b"sdrplay_api_UnlockDeviceApi"),
            get_devices: get!(b"sdrplay_api_GetDevices"),
            select: get!(b"sdrplay_api_SelectDevice"),
            release: get!(b"sdrplay_api_ReleaseDevice"),
            err_string: get!(b"sdrplay_api_GetErrorString"),
            params: get!(b"sdrplay_api_GetDeviceParams"),
            init: get!(b"sdrplay_api_Init"),
            uninit: get!(b"sdrplay_api_Uninit"),
            update: get!(b"sdrplay_api_Update"),
            last_error,
            path: name,
            _lib: lib,
            state: Mutex::new(State::default()),
        };
        log::info!("SDRplay API library {}", api.path);
        return Some(api);
    }
    None
}

/// The library, loaded once; None when it is not installed. Never closed:
/// at exit its own state is already gone on Linux (the legacy driver
/// aborted in `sdrplay_api_Close` there).
pub fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    if std::env::var_os("RUSTYAIRSDR_NO_SDRPLAY_API").is_some() {
        return None;
    }
    API.get_or_init(load).as_ref()
}

impl Api {
    pub fn err(&self, e: ffi::Err) -> String {
        // SAFETY: returns a static C string or null
        let p = unsafe { (self.err_string)(e) };
        if p.is_null() {
            return format!("error {e}");
        }
        // SAFETY: a NUL-terminated string owned by the library
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }

    /// The API's own detail of the last error on a radio.
    pub fn detail(&self, d: &mut Device) -> String {
        let Some(f) = self.last_error else {
            return String::new();
        };
        // SAFETY: a pointer into the library's own storage, or null
        let p = unsafe { f(d) };
        if p.is_null() {
            return String::new();
        }
        // SAFETY: message is NUL-terminated in the 1024 bytes
        let m = unsafe { CStr::from_ptr((*p).message.as_ptr()) };
        m.to_string_lossy().trim().to_owned()
    }

    /// Opens the API once (the service must answer). Err: a one-line reason.
    pub fn ensure_open(&self) -> Result<f32, String> {
        let mut st = crate::feed::lock(&self.state);
        if st.opened {
            return Ok(st.version);
        }
        // SAFETY: plain calls of the API
        let e = unsafe { (self.open)() };
        if e != ffi::SUCCESS {
            st.problem = "the SDRplay API is installed but its service is not running: start it (sudo systemctl start sdrplay), or reinstall the API".into();
            return Err(st.problem.clone());
        }
        let mut v = 0f32;
        // SAFETY: writes one float
        let e = unsafe { (self.version)(&mut v) };
        if e != ffi::SUCCESS {
            st.problem = format!(
                "the SDRplay API library and its service do not match ({}): reinstall the API",
                self.err(e)
            );
            return Err(st.problem.clone());
        }
        if !(3.065..4.0).contains(&v) {
            st.problem = format!(
                "SDRplay API {v:.2} is not supported: install the current 3.x from sdrplay.com"
            );
            return Err(st.problem.clone());
        }
        log::info!("SDRplay API {v:.2}");
        st.opened = true;
        st.version = v;
        st.problem.clear();
        Ok(v)
    }

    /// The radios the service offers now (not those in use).
    pub fn devices(&self) -> Result<Vec<Device>, String> {
        let v = self.ensure_open()?;
        let mut devs = [Device::default(); ffi::MAX_DEVICES];
        let mut n = 0u32;
        // SAFETY: the array holds MAX_DEVICES entries
        let e = unsafe {
            (self.lock)();
            let e = (self.get_devices)(devs.as_mut_ptr(), &mut n, ffi::MAX_DEVICES as u32);
            (self.unlock)();
            e
        };
        if e != ffi::SUCCESS {
            return Err(format!(
                "SDRplay API: cannot list the radios: {}",
                self.err(e)
            ));
        }
        let valid_flag = v > 3.075;
        Ok(devs[..(n as usize).min(ffi::MAX_DEVICES)]
            .iter()
            .filter(|d| !valid_flag || d.valid != 0)
            .copied()
            .collect())
    }
}

/// The model name of a `hwVer`.
pub fn model(hw: u8) -> String {
    match hw {
        ffi::RSP1 => "RSP1".into(),
        ffi::RSP1A => "RSP1A".into(),
        ffi::RSP1B => "RSP1B".into(),
        ffi::RSP2 => "RSP2".into(),
        ffi::RSPDUO => "RSPduo".into(),
        ffi::RSPDX => "RSPdx".into(),
        ffi::RSPDX_R2 => "RSPdx-R2".into(),
        h => format!("RSP (model {h})"),
    }
}
