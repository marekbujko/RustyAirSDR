// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Analog Devices' libiio (the 0.x API, 0.21 to 0.26), loaded at run time,
//! behind a small safe interface: a context from a URI, attributes of
//! devices and channels, a receive buffer, and the USB scan. The user
//! installs libiio; the app does not ship it. This is the vendor-library
//! choice of the PlutoSDR driver in `rusty-air-sdr-sdr` (the other choice is
//! its own IIOD client in Rust).
//!
//! libiio 1.x has another API; it is refused with a message that says so.

use rusty_air_sdr_core::maker_lib::{MakerLib, error_text, here};
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::sync::{Arc, Mutex, OnceLock};

type Ptr = *mut c_void;

/// The functions of libiio that are used.
struct Api {
    _lib: Library,
    version: (u32, u32, String),
    create_context_from_uri: unsafe extern "C" fn(*const c_char) -> Ptr,
    context_destroy: unsafe extern "C" fn(Ptr),
    context_get_attr_value: Option<unsafe extern "C" fn(Ptr, *const c_char) -> *const c_char>,
    context_set_timeout: unsafe extern "C" fn(Ptr, c_uint) -> c_int,
    context_find_device: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr,
    device_find_channel: unsafe extern "C" fn(Ptr, *const c_char, bool) -> Ptr,
    device_attr_read: unsafe extern "C" fn(Ptr, *const c_char, *mut c_char, usize) -> isize,
    device_attr_write: unsafe extern "C" fn(Ptr, *const c_char, *const c_char) -> isize,
    channel_attr_read: unsafe extern "C" fn(Ptr, *const c_char, *mut c_char, usize) -> isize,
    channel_attr_write: unsafe extern "C" fn(Ptr, *const c_char, *const c_char) -> isize,
    channel_enable: unsafe extern "C" fn(Ptr),
    device_create_buffer: unsafe extern "C" fn(Ptr, usize, bool) -> Ptr,
    buffer_destroy: unsafe extern "C" fn(Ptr),
    buffer_refill: unsafe extern "C" fn(Ptr) -> isize,
    buffer_cancel: unsafe extern "C" fn(Ptr),
    buffer_start: unsafe extern "C" fn(Ptr) -> *mut c_void,
    buffer_end: unsafe extern "C" fn(Ptr) -> *mut c_void,
    create_scan_context: Option<unsafe extern "C" fn(*const c_char, c_uint) -> Ptr>,
    scan_context_destroy: Option<unsafe extern "C" fn(Ptr)>,
    scan_context_get_info_list: Option<unsafe extern "C" fn(Ptr, *mut *mut Ptr) -> isize>,
    context_info_list_free: Option<unsafe extern "C" fn(*mut Ptr)>,
    context_info_get_description: Option<unsafe extern "C" fn(Ptr) -> *const c_char>,
    context_info_get_uri: Option<unsafe extern "C" fn(Ptr) -> *const c_char>,
}

/// The names libiio has on each system, the most likely first.
fn names() -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    if let Ok(p) = std::env::var("RUSTY_AIR_SDR_LIBIIO") {
        v.push(p);
    }
    if cfg!(windows) {
        v.extend(["libiio.dll", "iio.dll"].map(String::from));
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Ok(pf) = std::env::var(var) {
                v.push(format!("{pf}\\libiio\\libiio.dll"));
                v.push(format!("{pf}\\Analog Devices\\libiio\\libiio.dll"));
            }
        }
    } else if cfg!(target_os = "macos") {
        v.extend(
            [
                "libiio.dylib",
                "libiio.0.dylib",
                "/Library/Frameworks/iio.framework/iio",
                "/opt/homebrew/lib/libiio.dylib",
                "/usr/local/lib/libiio.dylib",
            ]
            .map(String::from),
        );
    } else {
        v.extend(["libiio.so.0", "libiio.so"].map(String::from));
    }
    v
}

fn load() -> Result<Api, String> {
    let mut tried = Vec::new();
    for n in names() {
        // SAFETY: loading libiio runs its initialisers; it is a plain C library.
        match unsafe { Library::new(&n) } {
            Ok(lib) => return bind(lib),
            Err(e) => tried.push((n, error_text(&e))),
        }
    }
    let install = here(
        "Install libiio 0.x: your distribution's libiio0 package.",
        "Install libiio 0.x from Analog Devices (libiio.pkg).",
        "Install libiio 0.x with the installer from Analog Devices.",
    );
    Err(MakerLib { name: "libiio", env: "RUSTY_AIR_SDR_LIBIIO", needs: "", install }.problem(&tried))
}

fn bind(lib: Library) -> Result<Api, String> {
    macro_rules! get {
        ($name:literal) => {
            // SAFETY: the type is the one of libiio 0.x's iio.h for this name.
            *unsafe { lib.get(concat!($name, "\0").as_bytes()) }.map_err(|_| {
                format!("this libiio has no {}: libiio 1.x is not supported, install libiio 0.x (0.21 to 0.26)", $name)
            })?
        };
    }
    macro_rules! opt {
        ($name:literal) => {
            // SAFETY: as get!
            unsafe { lib.get(concat!($name, "\0").as_bytes()) }
                .ok()
                .map(|s| *s)
        };
    }
    let get_version: Option<unsafe extern "C" fn(*mut c_uint, *mut c_uint, *mut c_char)> =
        opt!("iio_library_get_version");
    let mut version = (0, 0, String::new());
    if let Some(f) = get_version {
        let (mut a, mut b) = (0 as c_uint, 0 as c_uint);
        let mut tag = [0 as c_char; 16];
        // SAFETY: libiio writes two numbers and a git tag of at most 8 bytes.
        unsafe { f(&mut a, &mut b, tag.as_mut_ptr()) };
        tag[15] = 0;
        // SAFETY: NUL-terminated just above.
        let t = unsafe { CStr::from_ptr(tag.as_ptr()) }
            .to_string_lossy()
            .into_owned();
        version = (a, b, t);
    }
    if version.0 >= 1 {
        return Err(format!(
            "libiio {}.{} is installed; this driver needs libiio 0.x (0.21 to 0.26), or choose the built-in driver",
            version.0, version.1
        ));
    }
    let api = Api {
        version,
        create_context_from_uri: get!("iio_create_context_from_uri"),
        context_destroy: get!("iio_context_destroy"),
        context_get_attr_value: opt!("iio_context_get_attr_value"),
        context_set_timeout: get!("iio_context_set_timeout"),
        context_find_device: get!("iio_context_find_device"),
        device_find_channel: get!("iio_device_find_channel"),
        device_attr_read: get!("iio_device_attr_read"),
        device_attr_write: get!("iio_device_attr_write"),
        channel_attr_read: get!("iio_channel_attr_read"),
        channel_attr_write: get!("iio_channel_attr_write"),
        channel_enable: get!("iio_channel_enable"),
        device_create_buffer: get!("iio_device_create_buffer"),
        buffer_destroy: get!("iio_buffer_destroy"),
        buffer_refill: get!("iio_buffer_refill"),
        buffer_cancel: get!("iio_buffer_cancel"),
        buffer_start: get!("iio_buffer_start"),
        buffer_end: get!("iio_buffer_end"),
        create_scan_context: opt!("iio_create_scan_context"),
        scan_context_destroy: opt!("iio_scan_context_destroy"),
        scan_context_get_info_list: opt!("iio_scan_context_get_info_list"),
        context_info_list_free: opt!("iio_context_info_list_free"),
        context_info_get_description: opt!("iio_context_info_get_description"),
        context_info_get_uri: opt!("iio_context_info_get_uri"),
        _lib: lib,
    };
    Ok(api)
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Result<Api, String>> = OnceLock::new();
    API.get_or_init(load).as_ref().map_err(Clone::clone)
}

/// The version of the libiio found ("0.25 v0.25"), or why none can be used.
pub fn version() -> Result<String, String> {
    api().map(|a| format!("{}.{} {}", a.version.0, a.version.1, a.version.2))
}

fn cstr(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| format!("\"{s}\" has a NUL byte"))
}

/// The text of a negative libiio result (-errno).
fn err_text(r: isize) -> String {
    std::io::Error::from_raw_os_error(-(r as i32)).to_string()
}

/// The contexts libiio finds on `backends` ("usb", "ip,usb"): (URI, description).
/// Empty when libiio is missing.
pub fn scan(backends: &str) -> Vec<(String, String)> {
    let Ok(a) = api() else {
        return Vec::new();
    };
    let (Some(create), Some(destroy), Some(list), Some(free), Some(desc), Some(uri)) = (
        a.create_scan_context,
        a.scan_context_destroy,
        a.scan_context_get_info_list,
        a.context_info_list_free,
        a.context_info_get_description,
        a.context_info_get_uri,
    ) else {
        return Vec::new();
    };
    let Ok(b) = cstr(backends) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // SAFETY: the scan context and the info list are freed here, after their strings are copied.
    unsafe {
        let sc = create(b.as_ptr(), 0);
        if sc.is_null() {
            return out;
        }
        let mut info: *mut Ptr = std::ptr::null_mut();
        let n = list(sc, &mut info);
        if n > 0 && !info.is_null() {
            for i in 0..n as usize {
                let e = *info.add(i);
                let text = |p: *const c_char| {
                    if p.is_null() {
                        String::new()
                    } else {
                        CStr::from_ptr(p).to_string_lossy().into_owned()
                    }
                };
                out.push((text(uri(e)), text(desc(e))));
            }
            free(info);
        }
        destroy(sc);
    }
    out
}

struct Ctx {
    api: &'static Api,
    ptr: Ptr,
}

// SAFETY: libiio contexts may be used from several threads (its backends lock
// what they share); the pointer is only freed on drop.
unsafe impl Send for Ctx {}
// SAFETY: as above.
unsafe impl Sync for Ctx {}

impl Drop for Ctx {
    fn drop(&mut self) {
        // SAFETY: the buffers hold an Arc of this, so none is left.
        unsafe { (self.api.context_destroy)(self.ptr) };
    }
}

/// A libiio context (one radio). Clones share it.
#[derive(Clone)]
pub struct Context(Arc<Ctx>);

impl Context {
    /// Opens the context of `uri` ("usb:1.5.5", "ip:192.168.2.1").
    pub fn open(uri: &str) -> Result<Context, String> {
        let a = api()?;
        let u = cstr(uri)?;
        // SAFETY: a plain call; NULL is an error (errno says which).
        let p = unsafe { (a.create_context_from_uri)(u.as_ptr()) };
        if p.is_null() {
            return Err(format!(
                "libiio cannot open {uri}: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Context(Arc::new(Ctx { api: a, ptr: p })))
    }

    /// A context attribute ("hw_model", "hw_serial" ...).
    pub fn attr(&self, name: &str) -> Option<String> {
        let f = self.0.api.context_get_attr_value?;
        let n = cstr(name).ok()?;
        // SAFETY: the string belongs to the context, which lives.
        let p = unsafe { f(self.0.ptr, n.as_ptr()) };
        // SAFETY: a NUL-terminated string or NULL.
        (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    }

    /// The time limit of libiio's calls, in ms.
    pub fn set_timeout(&self, ms: u32) {
        // SAFETY: a plain call.
        let _ = unsafe { (self.0.api.context_set_timeout)(self.0.ptr, ms) };
    }

    fn device(&self, dev: &str) -> Result<Ptr, String> {
        let d = cstr(dev)?;
        // SAFETY: the device belongs to the context, which lives.
        let p = unsafe { (self.0.api.context_find_device)(self.0.ptr, d.as_ptr()) };
        if p.is_null() {
            Err(format!("the radio has no device {dev}"))
        } else {
            Ok(p)
        }
    }

    fn channel(&self, dev: Ptr, id: &str, output: bool) -> Result<Ptr, String> {
        let c = cstr(id)?;
        // SAFETY: as device().
        let p = unsafe { (self.0.api.device_find_channel)(dev, c.as_ptr(), output) };
        if p.is_null() {
            Err(format!("the radio has no channel {id}"))
        } else {
            Ok(p)
        }
    }

    /// Reads an attribute of a device (`chan` None) or of a channel (id, output).
    pub fn read_attr(
        &self,
        dev: &str,
        chan: Option<(&str, bool)>,
        attr: &str,
    ) -> Result<String, String> {
        let d = self.device(dev)?;
        let at = cstr(attr)?;
        let mut buf = vec![0 as c_char; 4096];
        // SAFETY: libiio writes at most buf.len() bytes, NUL-terminated.
        let r = unsafe {
            match chan {
                Some((c, out)) => (self.0.api.channel_attr_read)(
                    self.channel(d, c, out)?,
                    at.as_ptr(),
                    buf.as_mut_ptr(),
                    buf.len(),
                ),
                None => (self.0.api.device_attr_read)(d, at.as_ptr(), buf.as_mut_ptr(), buf.len()),
            }
        };
        if r < 0 {
            return Err(format!("{attr}: {}", err_text(r)));
        }
        *buf.last_mut().unwrap_or(&mut 0) = 0;
        // SAFETY: NUL-terminated just above.
        Ok(unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .trim()
            .to_owned())
    }

    /// Writes an attribute.
    pub fn write_attr(
        &self,
        dev: &str,
        chan: Option<(&str, bool)>,
        attr: &str,
        value: &str,
    ) -> Result<(), String> {
        let d = self.device(dev)?;
        let (at, v) = (cstr(attr)?, cstr(value)?);
        // SAFETY: plain calls with NUL-terminated strings.
        let r = unsafe {
            match chan {
                Some((c, out)) => (self.0.api.channel_attr_write)(
                    self.channel(d, c, out)?,
                    at.as_ptr(),
                    v.as_ptr(),
                ),
                None => (self.0.api.device_attr_write)(d, at.as_ptr(), v.as_ptr()),
            }
        };
        if r < 0 {
            Err(format!("{attr} = {value}: {}", err_text(r)))
        } else {
            Ok(())
        }
    }

    /// A receive buffer of `samples` samples of the input channels `chans` of `dev`.
    pub fn rx_buffer(&self, dev: &str, chans: &[&str], samples: usize) -> Result<RxBuffer, String> {
        let d = self.device(dev)?;
        for c in chans {
            let ch = self.channel(d, c, false)?;
            // SAFETY: a plain call.
            unsafe { (self.0.api.channel_enable)(ch) };
        }
        // SAFETY: a plain call; NULL is an error.
        let b = unsafe { (self.0.api.device_create_buffer)(d, samples, false) };
        if b.is_null() {
            return Err(format!(
                "libiio cannot open the sample stream: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(RxBuffer {
            ctx: Arc::clone(&self.0),
            buf: Arc::new(Mutex::new(Some(Buf(b)))),
        })
    }
}

struct Buf(Ptr);
// SAFETY: a libiio buffer may be cancelled from another thread; it is freed
// under the mutex, so a cancel never sees a freed buffer.
unsafe impl Send for Buf {}

/// A receive buffer; [`Canceller`] stops a refill from another thread.
pub struct RxBuffer {
    ctx: Arc<Ctx>,
    buf: Arc<Mutex<Option<Buf>>>,
}

impl RxBuffer {
    /// Waits for the next buffer of samples and hands its bytes to `sink`.
    pub fn refill(&mut self, sink: &mut dyn FnMut(&[u8])) -> Result<(), String> {
        let p = match self.buf.lock() {
            Ok(g) => g.as_ref().map(|b| b.0),
            Err(e) => e.into_inner().as_ref().map(|b| b.0),
        }
        .ok_or("the stream is closed")?;
        let a = self.ctx.api;
        // SAFETY: the buffer is only freed by this struct's drop, not during this call.
        let r = unsafe { (a.buffer_refill)(p) };
        if r < 0 {
            return Err(err_text(r));
        }
        // SAFETY: start..end is the buffer's memory, valid until the next refill.
        unsafe {
            let s = (a.buffer_start)(p) as *const u8;
            let e = (a.buffer_end)(p) as *const u8;
            if !s.is_null() && e > s {
                sink(std::slice::from_raw_parts(s, e.offset_from(s) as usize));
            }
        }
        Ok(())
    }

    pub fn canceller(&self) -> Canceller {
        Canceller {
            api: self.ctx.api,
            buf: Arc::clone(&self.buf),
        }
    }
}

impl Drop for RxBuffer {
    fn drop(&mut self) {
        let taken = match self.buf.lock() {
            Ok(mut g) => g.take(),
            Err(e) => e.into_inner().take(),
        };
        if let Some(b) = taken {
            // SAFETY: taken out under the lock: no cancel can use it now.
            unsafe { (self.ctx.api.buffer_destroy)(b.0) };
        }
    }
}

/// Stops a waiting [`RxBuffer::refill`] (it then returns an error).
#[derive(Clone)]
pub struct Canceller {
    api: &'static Api,
    buf: Arc<Mutex<Option<Buf>>>,
}

impl Canceller {
    pub fn cancel(&self) {
        let g = match self.buf.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if let Some(b) = g.as_ref() {
            // SAFETY: the buffer is alive while the lock is held.
            unsafe { (self.api.buffer_cancel)(b.0) };
        }
    }
}
