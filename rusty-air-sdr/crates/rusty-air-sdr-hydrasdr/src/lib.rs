// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The HydraSDR RFOne through the vendor's own libhydrasdr
//! (github.com/hydrasdr/rfone_host, MIT), loaded at run time when the user
//! has installed it; not shipped. Port of
//! `legacy/core/src/source/source_hydrasdr.cpp`.
//!
//! The app also has its own driver for the RFOne (driver "hydrasdr", no
//! library needed); this one ("libhydrasdr") is there so that the user can
//! fall back on the vendor's code, which also has the decimated rates down
//! to about 150 ksps and the newer firmware's sample formats.
//!
//! The same wrapper also drives the Airspy R2 / Mini through libairspy
//! (github.com/airspy/airspyone_host, BSD-3-Clause), whose API libhydrasdr
//! copies under another prefix: pick the library with [`Lib`].
//!
//! This crate is a safe wrapper of the library ([`Device`]); the driver
//! (gain, frequency, `Source`) is in `rusty-air-sdr-sdr`. Receive only.

pub mod ffi;

pub use ffi::Lib;

use rusty_air_sdr_core::Complex32;
use rusty_air_sdr_core::maker_lib::here;
use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// How to get libhydrasdr.
pub const INSTALL_HINT: &str = here(
    "Build it from https://github.com/hydrasdr/rfone_host, or install your distribution's hydrasdr package.",
    "Build and install it from https://github.com/hydrasdr/rfone_host.",
    "Put hydrasdr.dll from https://github.com/hydrasdr/rfone_host and the DLLs that came with it next to the app.",
);

/// How to get libairspy.
pub const AIRSPY_INSTALL_HINT: &str = here(
    "Install your distribution's libairspy0 or airspy package.",
    "Run: brew install airspy.",
    "Put airspy.dll and the DLLs that came with it next to the app.",
);

/// How to get this library.
pub fn install_hint(l: Lib) -> &'static str {
    match l {
        Lib::HydraSdr => INSTALL_HINT,
        Lib::Airspy => AIRSPY_INSTALL_HINT,
    }
}

/// Why the library cannot be used, or None when it is loaded.
pub fn load_problem_of(l: Lib) -> Option<String> {
    ffi::api(l).err().map(str::to_owned)
}

/// Why libhydrasdr cannot be used, or None when it is loaded.
pub fn load_problem() -> Option<String> {
    load_problem_of(Lib::HydraSdr)
}

/// Listing, opening and closing go one at a time; the last list is kept for
/// while a radio is open (the library may not list a radio in use).
struct Registry {
    open: usize,
    known: Vec<u64>,
}

static REG: [Mutex<Registry>; 2] = [
    Mutex::new(Registry {
        open: 0,
        known: Vec::new(),
    }),
    Mutex::new(Registry {
        open: 0,
        known: Vec::new(),
    }),
];

fn reg(l: Lib) -> MutexGuard<'static, Registry> {
    let i = usize::from(l == Lib::Airspy);
    REG[i].lock().unwrap_or_else(|e| e.into_inner())
}

/// The serial numbers of the RFOnes libhydrasdr sees; empty without it.
pub fn list() -> Vec<u64> {
    list_of(Lib::HydraSdr)
}

/// The serial numbers of the radios the library sees; empty without it.
pub fn list_of(l: Lib) -> Vec<u64> {
    let Ok(a) = ffi::api(l) else {
        return Vec::new();
    };
    let Some(list_devices) = a.list_devices else {
        return Vec::new();
    };
    let mut r = reg(l);
    if r.open > 0 {
        return r.known.clone();
    }
    let mut sn = [0u64; 16];
    // SAFETY: the buffer holds 16 serials, as told
    let n = unsafe { list_devices(sn.as_mut_ptr(), sn.len() as c_int) };
    let found: Vec<u64> = sn.iter().take(n.clamp(0, 16) as usize).copied().collect();
    r.known.clone_from(&found);
    found
}

/// The samples of a running stream go to this, with how many the library lost
/// before them.
pub type Sink = Box<dyn FnMut(&[Complex32], u64) + Send>;

struct DevPtr(*mut ffi::Dev);
// SAFETY: libhydrasdr's handle may be used from any thread, one call at a
// time; `Device` takes `&mut self` for every call
unsafe impl Send for DevPtr {}

/// The callback's context: the sink, boxed so that its address holds.
struct Ctx {
    sink: Mutex<Sink>,
    lib: Lib,
    /// All that libhydrasdr has told as lost so far.
    told: AtomicU64,
}

impl Ctx {
    fn new(lib: Lib, sink: Sink) -> Ctx {
        Ctx {
            sink: Mutex::new(sink),
            lib,
            told: AtomicU64::new(0),
        }
    }

    /// The samples lost since the last transfer, from what this one tells.
    fn newly_lost(&self, dropped: u64) -> u64 {
        match self.lib {
            Lib::Airspy => dropped,
            Lib::HydraSdr => {
                dropped.saturating_sub(self.told.swap(dropped, Ordering::Relaxed))
            }
        }
    }
}

/// An open RFOne (libhydrasdr) or Airspy (libairspy).
pub struct Device {
    dev: DevPtr,
    api: &'static ffi::Api,
    ctx: Option<*mut Ctx>,
    bias: bool,
}

// SAFETY: see DevPtr; the context is only touched by the library's thread
// between start and stop, and freed after stop
unsafe impl Send for Device {}

/// Turns a library return code into a message.
fn check(api: &ffi::Api, what: &str, rc: c_int) -> Result<(), String> {
    if rc == 0 {
        Ok(())
    } else {
        Err(format!("{}: {what}: {}", api.lib.radio(), api.error_text(rc)))
    }
}

unsafe extern "C" fn on_samples(t: *mut ffi::Transfer) -> c_int {
    // a panic must not cross into C: it is caught and the stream goes on
    let _ = std::panic::catch_unwind(|| {
        // SAFETY: the library passes a valid transfer for this call
        let Some(t) = (unsafe { t.as_ref() }) else {
            return;
        };
        if t.ctx.is_null()
            || t.samples.is_null()
            || t.sample_count <= 0
            || t.sample_type != ffi::SAMPLE_FLOAT32_IQ
        {
            return;
        }
        // SAFETY: ctx is the Ctx this Device gave start_rx, alive until stop_rx returned
        let ctx = unsafe { &*(t.ctx as *const Ctx) };
        // SAFETY: float32 IQ: sample_count pairs of f32, laid out as Complex32
        let s = unsafe {
            std::slice::from_raw_parts(t.samples as *const Complex32, t.sample_count as usize)
        };
        let mut sink = ctx.sink.lock().unwrap_or_else(|e| e.into_inner());
        sink(s, ctx.newly_lost(t.dropped_samples));
    });
    0
}

impl Device {
    /// Opens the RFOne with this serial (0: the first one) through libhydrasdr.
    pub fn open(serial: u64) -> Result<Device, String> {
        Self::open_with(Lib::HydraSdr, serial)
    }

    /// Opens the radio with this serial (0: the first one) through `l`.
    pub fn open_with(l: Lib, serial: u64) -> Result<Device, String> {
        let api = ffi::api(l)?;
        let mut r = reg(l);
        let mut p: *mut ffi::Dev = std::ptr::null_mut();
        // SAFETY: p receives the handle
        let rc = unsafe {
            if serial == 0 {
                (api.open)(&mut p)
            } else {
                (api.open_sn)(&mut p, serial)
            }
        };
        if rc != 0 || p.is_null() {
            return Err(format!(
                "{}: {} cannot open the radio (not connected, in use by another program, or no access): {}",
                l.radio(),
                l.name(),
                api.error_text(rc)
            ));
        }
        r.open += 1;
        drop(r);
        let d = Device {
            dev: DevPtr(p),
            api,
            ctx: None,
            bias: false,
        };
        // SAFETY: an open handle
        let rc = unsafe { (api.set_sample_type)(d.dev.0, ffi::SAMPLE_FLOAT32_IQ) };
        check(api, "float samples", rc)?;
        Ok(d)
    }

    /// The firmware's name and version.
    pub fn version(&mut self) -> String {
        let Some(f) = self.api.version_string_read else {
            return String::new();
        };
        let mut b = [0 as c_char; 128];
        // SAFETY: the buffer is 128 bytes; one is kept for the NUL
        if unsafe { f(self.dev.0, b.as_mut_ptr(), 127) } != 0 {
            return String::new();
        }
        // SAFETY: NUL-terminated within the buffer (the last byte stays 0)
        unsafe { std::ffi::CStr::from_ptr(b.as_ptr()) }
            .to_string_lossy()
            .trim()
            .to_owned()
    }

    /// The IQ rates the library offers (the decimated ones included).
    pub fn samplerates(&mut self) -> Vec<u32> {
        let mut n = 0u32;
        // SAFETY: with len 0 the library writes the count into the first word
        if unsafe { (self.api.get_samplerates)(self.dev.0, &mut n, 0) } != 0 || n == 0 {
            return Vec::new();
        }
        let mut v = vec![0u32; n.min(64) as usize];
        // SAFETY: the buffer holds v.len() words, as told
        if unsafe { (self.api.get_samplerates)(self.dev.0, v.as_mut_ptr(), v.len() as u32) } != 0 {
            return Vec::new();
        }
        v.retain(|&r| r > 0);
        v
    }

    pub fn set_samplerate(&mut self, hz: u32) -> Result<(), String> {
        // SAFETY: an open handle
        let rc = unsafe { (self.api.set_samplerate)(self.dev.0, hz) };
        check(self.api, &format!("sample rate {hz}"), rc)
    }

    pub fn set_freq(&mut self, hz: u64) -> Result<(), String> {
        // SAFETY: an open handle of this library
        let rc = unsafe { self.api.call_set_freq(self.dev.0, hz) };
        check(self.api, "set frequency", rc)
    }

    fn u8_call(&mut self, what: &str, f: ffi::DevU8, v: u8) -> Result<(), String> {
        // SAFETY: an open handle
        let rc = unsafe { f(self.dev.0, v) };
        check(self.api, what, rc)
    }

    /// 0..14.
    pub fn set_lna_gain(&mut self, v: u8) -> Result<(), String> {
        self.u8_call("LNA gain", self.api.set_lna_gain, v.min(14))
    }

    /// 0..15.
    pub fn set_mixer_gain(&mut self, v: u8) -> Result<(), String> {
        self.u8_call("mixer gain", self.api.set_mixer_gain, v.min(15))
    }

    /// 0..15.
    pub fn set_vga_gain(&mut self, v: u8) -> Result<(), String> {
        self.u8_call("VGA gain", self.api.set_vga_gain, v.min(15))
    }

    pub fn set_lna_agc(&mut self, on: bool) -> Result<(), String> {
        self.u8_call("LNA AGC", self.api.set_lna_agc, u8::from(on))
    }

    pub fn set_mixer_agc(&mut self, on: bool) -> Result<(), String> {
        self.u8_call("mixer AGC", self.api.set_mixer_agc, u8::from(on))
    }

    /// True when the library can switch antenna power.
    pub fn has_bias(&self) -> bool {
        self.api.set_rf_bias.is_some()
    }

    /// Antenna power on the ANT input.
    pub fn set_bias(&mut self, on: bool) -> Result<(), String> {
        let Some(f) = self.api.set_rf_bias else {
            return Err(format!("{}: this {} has no antenna power", self.api.lib.radio(), self.api.lib.name()));
        };
        // before the call: also after a failed one it goes off at the end
        self.bias |= on;
        self.u8_call("antenna power", f, u8::from(on))?;
        self.bias = on;
        Ok(())
    }

    /// The RF input: 0 ANT, 1 CABLE1, 2 CABLE2.
    pub fn set_port(&mut self, port: u8) -> Result<(), String> {
        let Some(f) = self.api.set_rf_port else {
            return if port == 0 {
                Ok(())
            } else {
                Err(format!("{}: this {} cannot choose the RF input", self.api.lib.radio(), self.api.lib.name()))
            };
        };
        // SAFETY: an open handle
        let rc = unsafe { f(self.dev.0, c_int::from(port)) };
        check(self.api, "RF input", rc)
    }

    /// Starts the stream; `sink` gets the samples on the library's thread.
    pub fn start(&mut self, sink: Sink) -> Result<(), String> {
        if self.ctx.is_some() {
            return Ok(());
        }
        let ctx = Box::into_raw(Box::new(Ctx::new(self.api.lib, sink)));
        // SAFETY: an open handle; ctx lives until after stop_rx
        let rc = unsafe { (self.api.start_rx)(self.dev.0, on_samples, ctx as *mut c_void) };
        if rc != 0 {
            // SAFETY: the library did not start, so nothing holds ctx
            drop(unsafe { Box::from_raw(ctx) });
            return check(self.api, "start", rc);
        }
        self.ctx = Some(ctx);
        Ok(())
    }

    /// False once the library has stopped the stream (a USB error, the
    /// radio unplugged). True when the library cannot tell.
    pub fn is_streaming(&mut self) -> bool {
        match (self.api.is_streaming, self.ctx) {
            // SAFETY: an open handle
            (Some(f), Some(_)) => (unsafe { f(self.dev.0) }) != 0,
            _ => self.ctx.is_some(),
        }
    }
}

/// Stops and closes the radio within 4 s; a radio that hangs is left (and
/// its handle leaked) rather than the app waiting on it.
impl Drop for Device {
    fn drop(&mut self) {
        struct Job {
            dev: DevPtr,
            api: &'static ffi::Api,
            ctx: Option<*mut Ctx>,
            bias: bool,
        }
        // SAFETY: as DevPtr; the context is freed by this job only
        unsafe impl Send for Job {}
        let job = Job {
            dev: DevPtr(self.dev.0),
            api: self.api,
            ctx: self.ctx.take(),
            bias: self.bias,
        };
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("rusty-air-sdr-hydrasdr-close".into())
            .spawn(move || {
                let j = job;
                // SAFETY: an open handle; after stop_rx no callback runs
                unsafe {
                    if let Some(ctx) = j.ctx {
                        (j.api.stop_rx)(j.dev.0);
                        drop(Box::from_raw(ctx));
                    }
                    if j.bias
                        && let Some(f) = j.api.set_rf_bias
                    {
                        f(j.dev.0, 0);
                    }
                    let _r = reg(j.api.lib);
                    (j.api.close)(j.dev.0);
                }
                {
                    let mut r = reg(j.api.lib);
                    r.open = r.open.saturating_sub(1);
                }
                let _ = tx.send(());
            });
        if spawned.is_ok() && rx.recv_timeout(Duration::from_secs(4)).is_err() {
            log::warn!("{}: {} did not close the radio within 4 s; left to it", self.api.lib.radio(), self.api.lib.name());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The samples lost before each transfer, when the library tells `dropped`.
    fn lost(lib: Lib, dropped: &[u64]) -> Vec<u64> {
        let (tx, rx) = mpsc::channel();
        let ctx = Ctx::new(lib, Box::new(move |_, n| tx.send(n).unwrap()));
        let mut samples = [Complex32::default(); 4];
        for &dropped_samples in dropped {
            let mut t = ffi::Transfer {
                device: std::ptr::null_mut(),
                ctx: (&raw const ctx).cast_mut().cast(),
                samples: samples.as_mut_ptr().cast(),
                sample_count: 4,
                dropped_samples,
                sample_type: ffi::SAMPLE_FLOAT32_IQ,
            };
            // SAFETY: ctx and the samples live, with the count told
            assert_eq!(unsafe { on_samples(&mut t) }, 0);
        }
        rx.try_iter().collect()
    }

    /// libairspy tells what is new, libhydrasdr all since the start.
    #[test]
    fn the_sink_hears_of_lost_samples() {
        assert_eq!(lost(Lib::Airspy, &[0, 8, 0, 4]), [0, 8, 0, 4]);
        assert_eq!(lost(Lib::HydraSdr, &[0, 8, 8, 12]), [0, 8, 0, 4]);
    }

    /// The library functions by name, so that a new one is looked at.
    /// None of them writes the radio's flash, clock chip or tuner registers
    /// (`spiflash_*`, `si5351c_write`, `r820t_write`, `gpio*_write` ...).
    #[test]
    fn only_harmless_library_functions_are_loaded() {
        let src = include_str!("ffi.rs");
        let mut names: Vec<&str> = ["req!(\"", "opt!(\""]
            .iter()
            .flat_map(|m| src.split(m).skip(1).filter_map(|t| t.split('"').next()))
            .collect();
        names.sort_unstable();
        names.dedup();
        let want = [
            "close", "error_name", "get_samplerates", "is_streaming", "list_devices", "open", "open_sn",
            "set_freq", "set_lna_agc", "set_lna_gain", "set_mixer_agc", "set_mixer_gain", "set_rf_bias",
            "set_rf_port", "set_sample_type", "set_samplerate", "set_vga_gain", "start_rx", "stop_rx",
            "version_string_read",
        ];
        assert_eq!(names, want);
    }
}
