// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! RigExpert's own Fobos SDR libraries, loaded at run time when the user has
//! installed them (nothing is shipped): libfobos (`fobos_rx_*`, the stock
//! firmware) and libfobos_sdr (`fobos_sdr_*`, the "agile" firmware). Each
//! lists only the radios with its firmware. The function names and types
//! are those of `fobos.h` and `fobos_sdr.h` (LGPL-2.1-or-later, RigExpert);
//! port of `legacy/core/src/source/source_fobos.cpp`, which loaded the
//! agile one.
//!
//! The rest of the driver (the HF inputs, the gain split) is in
//! `rusty-air-sdr-sdr`'s `fobos` module; this crate only holds the FFI.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Which library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavour {
    /// libfobos: the stock firmware.
    Stock,
    /// libfobos_sdr: the agile firmware.
    Agile,
}

type Dev = c_void;
type CbStock = unsafe extern "C" fn(*mut f32, u32, *mut c_void);
type CbAgile = unsafe extern "C" fn(*mut f32, u32, *mut Dev, *mut c_void);
type FnList = unsafe extern "C" fn(*mut c_char) -> c_int;
type FnOpen = unsafe extern "C" fn(*mut *mut Dev, u32) -> c_int;
type FnDev = unsafe extern "C" fn(*mut Dev) -> c_int;
type FnInfo = unsafe extern "C" fn(
    *mut Dev,
    *mut c_char,
    *mut c_char,
    *mut c_char,
    *mut c_char,
    *mut c_char,
) -> c_int;
type FnFreqStock = unsafe extern "C" fn(*mut Dev, f64, *mut f64) -> c_int;
type FnFreqAgile = unsafe extern "C" fn(*mut Dev, f64) -> c_int;
type FnUint = unsafe extern "C" fn(*mut Dev, c_uint) -> c_int;
type FnInt = unsafe extern "C" fn(*mut Dev, c_int) -> c_int;
type FnRates = unsafe extern "C" fn(*mut Dev, *mut f64, *mut c_uint) -> c_int;
type FnReadStock = unsafe extern "C" fn(*mut Dev, CbStock, *mut c_void, u32, u32) -> c_int;
type FnReadAgile = unsafe extern "C" fn(*mut Dev, CbAgile, *mut c_void, u32, u32) -> c_int;
type FnErrName = unsafe extern "C" fn(c_int) -> *const c_char;

enum Freq {
    Stock(FnFreqStock),
    Agile(FnFreqAgile),
}
enum Read {
    Stock(FnReadStock),
    Agile(FnReadAgile),
}

/// The functions of one library.
pub struct Lib {
    pub flavour: Flavour,
    pub path: String,
    _lib: libloading::Library,
    list: FnList,
    open: FnOpen,
    close: FnDev,
    info: FnInfo,
    freq: Freq,
    // the stock library's set_samplerate also takes a pointer for the rate in use
    rate_stock: Option<FnFreqStock>,
    rate_agile: Option<FnFreqAgile>,
    direct: FnUint,
    lna: FnUint,
    vga: FnUint,
    rates: FnRates,
    read: Read,
    cancel: FnDev,
    clock: Option<FnInt>,
    err_name: Option<FnErrName>,
    /// The library opens a libusb context of its own for every listing and
    /// open: these take turns.
    pub usb: Mutex<()>,
}

// SAFETY: the function pointers and the library handle may be used from any
// thread; the library's own state is per device.
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

fn names(f: Flavour) -> Vec<String> {
    let base = match f {
        Flavour::Stock => "fobos",
        Flavour::Agile => "fobos_sdr",
    };
    let mut v = Vec::new();
    let files: Vec<String> = if cfg!(windows) {
        vec![format!("{base}.dll"), format!("lib{base}.dll")]
    } else if cfg!(target_os = "macos") {
        vec![format!("lib{base}.dylib"), format!("lib{base}.0.dylib")]
    } else {
        vec![format!("lib{base}.so.0"), format!("lib{base}.so")]
    };
    // next to the program first (where the legacy docs tell users to put it)
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    {
        v.extend(
            files
                .iter()
                .map(|f| dir.join(f).to_string_lossy().into_owned()),
        );
    }
    if !cfg!(windows) {
        for dir in ["/usr/local/lib/", "/usr/lib/", "/opt/homebrew/lib/"] {
            v.extend(files.iter().map(|f| format!("{dir}{f}")));
        }
    }
    v.extend(files);
    v
}

macro_rules! sym {
    ($lib:expr, $name:expr) => {
        // SAFETY: the symbol has the type of RigExpert's header.
        match unsafe { $lib.get($name) } {
            Ok(s) => *s,
            Err(_) => return None,
        }
    };
}
macro_rules! opt {
    ($lib:expr, $name:expr) => {
        // SAFETY: as above; a missing optional function is None.
        unsafe { $lib.get($name) }.ok().map(|s| *s)
    };
}

fn load(f: Flavour) -> Option<Lib> {
    for path in names(f) {
        // SAFETY: loading the library runs its initialisers, as every program
        // that uses it does.
        let Ok(lib) = (unsafe { libloading::Library::new(&path) }) else {
            continue;
        };
        let l = match f {
            Flavour::Stock => bind_stock(lib, path.clone()),
            Flavour::Agile => bind_agile(lib, path.clone()),
        };
        match l {
            Some(l) => {
                log::info!("Fobos SDR: loaded {path}");
                return Some(l);
            }
            None => log::warn!("Fobos SDR: {path} lacks a function this driver needs"),
        }
    }
    None
}

fn bind_stock(lib: libloading::Library, path: String) -> Option<Lib> {
    Some(Lib {
        flavour: Flavour::Stock,
        path,
        list: sym!(lib, b"fobos_rx_list_devices\0"),
        open: sym!(lib, b"fobos_rx_open\0"),
        close: sym!(lib, b"fobos_rx_close\0"),
        info: sym!(lib, b"fobos_rx_get_board_info\0"),
        freq: Freq::Stock(sym!(lib, b"fobos_rx_set_frequency\0")),
        rate_stock: Some(sym!(lib, b"fobos_rx_set_samplerate\0")),
        rate_agile: None,
        direct: sym!(lib, b"fobos_rx_set_direct_sampling\0"),
        lna: sym!(lib, b"fobos_rx_set_lna_gain\0"),
        vga: sym!(lib, b"fobos_rx_set_vga_gain\0"),
        rates: sym!(lib, b"fobos_rx_get_samplerates\0"),
        read: Read::Stock(sym!(lib, b"fobos_rx_read_async\0")),
        cancel: sym!(lib, b"fobos_rx_cancel_async\0"),
        clock: opt!(lib, b"fobos_rx_set_clk_source\0"),
        err_name: opt!(lib, b"fobos_rx_error_name\0"),
        usb: Mutex::new(()),
        _lib: lib,
    })
}

fn bind_agile(lib: libloading::Library, path: String) -> Option<Lib> {
    Some(Lib {
        flavour: Flavour::Agile,
        path,
        list: sym!(lib, b"fobos_sdr_list_devices\0"),
        open: sym!(lib, b"fobos_sdr_open\0"),
        close: sym!(lib, b"fobos_sdr_close\0"),
        info: sym!(lib, b"fobos_sdr_get_board_info\0"),
        freq: Freq::Agile(sym!(lib, b"fobos_sdr_set_frequency\0")),
        rate_stock: None,
        rate_agile: Some(sym!(lib, b"fobos_sdr_set_samplerate\0")),
        direct: sym!(lib, b"fobos_sdr_set_direct_sampling\0"),
        lna: sym!(lib, b"fobos_sdr_set_lna_gain\0"),
        vga: sym!(lib, b"fobos_sdr_set_vga_gain\0"),
        rates: sym!(lib, b"fobos_sdr_get_samplerates\0"),
        read: Read::Agile(sym!(lib, b"fobos_sdr_read_async\0")),
        cancel: sym!(lib, b"fobos_sdr_cancel_async\0"),
        clock: opt!(lib, b"fobos_sdr_set_clk_source\0"),
        err_name: opt!(lib, b"fobos_sdr_error_name\0"),
        usb: Mutex::new(()),
        _lib: lib,
    })
}

/// The library, loaded once (None when it is not installed). The variable
/// `RUSTY_AIR_SDR_NO_VENDOR_LIBS` set to anything keeps it unloaded.
pub fn lib(f: Flavour) -> Option<&'static Lib> {
    static STOCK: OnceLock<Option<Lib>> = OnceLock::new();
    static AGILE: OnceLock<Option<Lib>> = OnceLock::new();
    let cell = match f {
        Flavour::Stock => &STOCK,
        Flavour::Agile => &AGILE,
    };
    cell.get_or_init(|| {
        if std::env::var_os("RUSTY_AIR_SDR_NO_VENDOR_LIBS").is_some() {
            None
        } else {
            load(f)
        }
    })
    .as_ref()
}

/// What to install, for the messages.
pub const INSTALL_HINT: &str = "install RigExpert's Fobos SDR library: libfobos for the stock firmware, libfobos_sdr for the \
     agile firmware (https://github.com/rigexpert/libfobos and .../libfobos-sdr-agile; on Windows put fobos.dll or \
     fobos_sdr.dll next to the program)";

fn text(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| *c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).trim().to_owned()
}

impl Lib {
    /// The error's name in the library's words.
    pub fn error(&self, code: i32) -> String {
        let name = self.err_name.and_then(|f| {
            // SAFETY: the library returns a static string or null.
            let p = unsafe { f(code) };
            (!p.is_null()).then(|| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
        });
        match name {
            Some(n) if !n.is_empty() => format!("{n} ({code})"),
            _ => format!("library error {code}"),
        }
    }

    /// The serials of the radios this library sees, in the order `open`
    /// counts. A radio another program holds lists as XXXXXXXXXXXX.
    pub fn serials(&self) -> Vec<String> {
        let _g = self.usb.lock().unwrap_or_else(|e| e.into_inner());
        // the library appends without a limit: 13 characters per radio
        let mut buf = vec![0 as c_char; 16384];
        // SAFETY: the buffer is far larger than the library writes for any
        // plausible count of radios.
        let n = unsafe { (self.list)(buf.as_mut_ptr()) };
        let mut v: Vec<String> = text(&buf).split(' ').map(str::to_owned).collect();
        v.resize(n.clamp(0, 64) as usize, String::new());
        v
    }

    /// Opens radio `index` (in the order of [`Lib::serials`]).
    pub fn open(&'static self, index: u32) -> Result<Device, String> {
        let _g = self.usb.lock().unwrap_or_else(|e| e.into_inner());
        let mut dev: *mut Dev = std::ptr::null_mut();
        // SAFETY: the library writes a device pointer on success.
        let r = unsafe { (self.open)(&mut dev, index) };
        if r != 0 || dev.is_null() {
            return Err(self.error(r));
        }
        Ok(Device {
            lib: self,
            dev: Arc::new(DevPtr(dev)),
            closed: false,
        })
    }
}

/// An open device pointer (the library's own state).
struct DevPtr(*mut Dev);
// SAFETY: the library's calls on one device may come from the control thread
// and from the stream thread, as in its own examples.
unsafe impl Send for DevPtr {}
unsafe impl Sync for DevPtr {}

/// An open radio. Closing happens on drop.
pub struct Device {
    lib: &'static Lib,
    dev: Arc<DevPtr>,
    closed: bool,
}

fn check(lib: &Lib, r: c_int) -> Result<(), String> {
    if r == 0 { Ok(()) } else { Err(lib.error(r)) }
}

impl Device {
    pub fn lib(&self) -> &'static Lib {
        self.lib
    }

    /// (hardware, firmware, product, serial).
    pub fn board(&self) -> (String, String, String, String) {
        let mut b = [[0 as c_char; 256]; 5];
        let [hw, fw, man, prod, ser] = &mut b;
        // SAFETY: each buffer is larger than the library's 64-byte strings
        // (firmware = version + build, two of them).
        unsafe {
            (self.lib.info)(
                self.dev.0,
                hw.as_mut_ptr(),
                fw.as_mut_ptr(),
                man.as_mut_ptr(),
                prod.as_mut_ptr(),
                ser.as_mut_ptr(),
            )
        };
        (text(hw), text(fw), text(prod), text(ser))
    }

    /// The rates, ascending; empty when the library does not say.
    pub fn rates(&self) -> Vec<f64> {
        let mut count: c_uint = 0;
        // SAFETY: a null array asks for the count only.
        if unsafe { (self.lib.rates)(self.dev.0, std::ptr::null_mut(), &mut count) } != 0
            || count == 0
            || count > 64
        {
            return Vec::new();
        }
        let mut v = vec![0f64; count as usize];
        // SAFETY: room for `count` values.
        if unsafe { (self.lib.rates)(self.dev.0, v.as_mut_ptr(), &mut count) } != 0 {
            return Vec::new();
        }
        v.truncate(count as usize);
        v.retain(|r| *r > 0.0);
        v.sort_by(f64::total_cmp);
        v
    }

    pub fn set_rate(&self, hz: f64) -> Result<f64, String> {
        // SAFETY: plain calls on an open device.
        unsafe {
            if let Some(f) = self.lib.rate_stock {
                let mut got = hz;
                check(self.lib, f(self.dev.0, hz, &mut got))?;
                Ok(got)
            } else if let Some(f) = self.lib.rate_agile {
                check(self.lib, f(self.dev.0, hz)).map(|_| hz)
            } else {
                Err("no sample rate function".into())
            }
        }
    }

    pub fn set_freq(&self, hz: f64) -> Result<f64, String> {
        // SAFETY: plain calls on an open device.
        unsafe {
            match self.lib.freq {
                Freq::Stock(f) => {
                    let mut got = hz;
                    check(self.lib, f(self.dev.0, hz, &mut got))?;
                    Ok(got)
                }
                Freq::Agile(f) => check(self.lib, f(self.dev.0, hz)).map(|_| hz),
            }
        }
    }

    pub fn set_direct(&self, on: bool) -> Result<(), String> {
        // SAFETY: plain call on an open device.
        check(self.lib, unsafe {
            (self.lib.direct)(self.dev.0, c_uint::from(on))
        })
    }

    pub fn set_gain(&self, lna: u8, vga: u8) -> Result<(), String> {
        // SAFETY: plain calls on an open device.
        check(self.lib, unsafe {
            (self.lib.lna)(self.dev.0, c_uint::from(lna))
        })?;
        check(self.lib, unsafe {
            (self.lib.vga)(self.dev.0, c_uint::from(vga))
        })
    }

    /// False when the library has no clock switch.
    pub fn set_clock(&self, external: bool) -> Result<bool, String> {
        match self.lib.clock {
            // SAFETY: plain call on an open device.
            Some(f) => {
                check(self.lib, unsafe { f(self.dev.0, c_int::from(external)) }).map(|_| true)
            }
            None => Ok(false),
        }
    }

    /// Runs the library's stream on this thread until `stop` is set or the
    /// stream ends: `sink` gets interleaved I/Q floats. `alive` is set at
    /// each block (for a stall check). Returns the library's last result.
    pub fn stream(
        &self,
        stop: &AtomicBool,
        alive: &Mutex<Instant>,
        sink: &mut dyn FnMut(&[f32]),
    ) -> Result<(), String> {
        struct Ctx<'a> {
            sink: &'a mut dyn FnMut(&[f32]),
            alive: &'a Mutex<Instant>,
        }
        unsafe extern "C" fn cb_stock(buf: *mut f32, n: u32, ctx: *mut c_void) {
            // SAFETY: ctx is the Ctx below, alive while read_async runs; buf
            // holds n complex samples.
            unsafe { deliver(buf, n, ctx) }
        }
        unsafe extern "C" fn cb_agile(buf: *mut f32, n: u32, _dev: *mut Dev, ctx: *mut c_void) {
            // SAFETY: as cb_stock.
            unsafe { deliver(buf, n, ctx) }
        }
        unsafe fn deliver(buf: *mut f32, n: u32, ctx: *mut c_void) {
            if buf.is_null() || ctx.is_null() || n == 0 {
                return;
            }
            // SAFETY: see the callers.
            let c = unsafe { &mut *(ctx as *mut Ctx) };
            let s = unsafe { std::slice::from_raw_parts(buf, n as usize * 2) };
            // a panic must not unwind into C
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                *c.alive.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
                (c.sink)(s);
            }));
        }
        let mut ctx = Ctx { sink, alive };
        let reading = AtomicBool::new(true);
        let dev = Arc::clone(&self.dev);
        let (lib, cancel) = (self.lib, self.lib.cancel);
        let r = std::thread::scope(|s| {
            // the libraries only take a cancel once their stream runs, so it
            // is repeated until read_async is back (legacy source_fobos.cpp)
            s.spawn(|| {
                while reading.load(Ordering::Relaxed) {
                    if stop.load(Ordering::Relaxed) {
                        // SAFETY: cancel only sets flags of the device.
                        unsafe { cancel(dev.0) };
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
            let p = &mut ctx as *mut Ctx as *mut c_void;
            // SAFETY: blocks until cancelled; the callbacks get `p`, which
            // lives across the call. 16 transfers of 65536 samples, as
            // RigExpert's recorder.
            let r = unsafe {
                match lib.read {
                    Read::Stock(f) => f(dev.0, cb_stock, p, 16, 65536),
                    Read::Agile(f) => f(dev.0, cb_agile, p, 16, 65536),
                }
            };
            reading.store(false, Ordering::Relaxed);
            r
        });
        check(self.lib, r)
    }

    /// Asks a running stream to end (the stream thread repeats it).
    pub fn cancel(&self) {
        // SAFETY: cancel only sets flags of the device.
        unsafe { (self.lib.cancel)(self.dev.0) };
    }

    /// Closes the radio (also on drop). Only after the stream has ended.
    pub fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            let _g = self.lib.usb.lock().unwrap_or_else(|e| e.into_inner());
            // SAFETY: the device is open and no stream runs.
            unsafe { (self.lib.close)(self.dev.0) };
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.close();
    }
}
