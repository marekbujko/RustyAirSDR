// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! WiNRADiO G33DDC (Excalibur Pro, 9 kHz to 50 MHz) through WiNRADiO's
//! `G33DDCAPI.dll` (Windows only; it comes with the G33DDC application),
//! loaded at run time. Port of `legacy/core/src/source/source_g33ddc.cpp`,
//! which was written from WiNRADiO's public API specification without the
//! radio or the header file: two layouts are read as the specification
//! outlines them (the device list record, the callbacks structure). If the
//! radio does not appear or no samples arrive, those are the first place to
//! look. Not tested on a real G33DDC.
//!
//! The DDC1 stream is used: the DDC type with the smallest rate at or above
//! the one asked for. The API is not thread-safe: every call for one radio
//! runs on one thread of this driver. The gain slider is the input
//! attenuator (21 dB = none, 3 dB steps). The preamp is only switched by the
//! user (`preamp=on` or the amp switch).
//!
//! Arguments: `preamp=on`, `dither=on`, `ppm=`, `rate=`, `freq=`.

use crate::Radio;
use crate::feed::Feed;
use crate::load;
use rusty_air_sdr_core::{Complex32, Error, Hz, Result, Source, SourceControls};
use std::ffi::{c_char, c_void};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const MAX_HZ: f64 = 50e6;
const BUF_SAMPLES: u32 = 16384;
const INFO_STRIDE: usize = 1024;
/// Offset of the serial in a device record: DevicePath[260], InterfaceType.
const SERIAL_AT: usize = 261;

type Bool = i32;
type Ddc1Cb = unsafe extern "system" fn(*const c_void, u32, u32, usize);

/// G33DDC_CALLBACKS, in the order the specification describes (only DDC1
/// is set; the others stay null).
#[repr(C, packed)]
struct Callbacks {
    if_cb: usize,
    ddc1: Option<Ddc1Cb>,
    ddc1_playback: usize,
    ddc2: usize,
    ddc2_pre: usize,
    audio: usize,
    audio_playback: usize,
}

#[repr(C, packed)]
#[derive(Default, Clone, Copy)]
struct DdcInfo {
    rate: u32,
    bw: u32,
    bits: u32,
}

struct Api {
    _lib: libloading::Library,
    get_device_list: unsafe extern "system" fn(*mut c_void, u32) -> i32,
    open_device: unsafe extern "system" fn(*const c_char) -> i32,
    close_device: unsafe extern "system" fn(i32) -> Bool,
    is_connected: Option<unsafe extern "system" fn(i32) -> Bool>,
    set_power: unsafe extern "system" fn(i32, Bool) -> Bool,
    set_attenuator: unsafe extern "system" fn(i32, u32) -> Bool,
    set_preselectors: unsafe extern "system" fn(i32, u32, u32) -> Bool,
    set_preamp: unsafe extern "system" fn(i32, Bool) -> Bool,
    set_dithering: unsafe extern "system" fn(i32, Bool) -> Bool,
    get_ddc_info: unsafe extern "system" fn(i32, u32, *mut DdcInfo) -> Bool,
    get_ddc1_count: unsafe extern "system" fn(i32, *mut u32) -> Bool,
    set_ddc1: unsafe extern "system" fn(i32, u32) -> Bool,
    set_ddc1_frequency: unsafe extern "system" fn(i32, u32) -> Bool,
    start_ddc1: unsafe extern "system" fn(i32, u32) -> Bool,
    stop_ddc1: unsafe extern "system" fn(i32) -> Bool,
    set_callbacks: unsafe extern "system" fn(i32, *const Callbacks, usize) -> Bool,
}

const ENV: &str = "RUSTY_AIR_SDR_G33DDC_LIB";

fn lib_names() -> Vec<String> {
    ["G33DDCAPI.dll", "libg33ddcapi.so"].map(String::from).to_vec()
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        let (lib, name) = load::open(ENV, &lib_names()).ok()?;
        macro_rules! req {
            ($n:literal) => {
                // SAFETY: the signature of the API specification
                match unsafe { load::sym(&lib, $n) } {
                    Some(f) => f,
                    None => {
                        log::warn!("{name} lacks {}", String::from_utf8_lossy($n));
                        return None;
                    }
                }
            };
        }
        Some(Api {
            get_device_list: req!(b"GetDeviceList"),
            open_device: req!(b"OpenDevice"),
            close_device: req!(b"CloseDevice"),
            set_power: req!(b"SetPower"),
            set_attenuator: req!(b"SetAttenuator"),
            set_preselectors: req!(b"SetPreselectors"),
            set_preamp: req!(b"SetPreamp"),
            set_dithering: req!(b"SetDithering"),
            get_ddc_info: req!(b"GetDDCInfo"),
            get_ddc1_count: req!(b"GetDDC1Count"),
            set_ddc1: req!(b"SetDDC1"),
            set_ddc1_frequency: req!(b"SetDDC1Frequency"),
            start_ddc1: req!(b"StartDDC1"),
            stop_ddc1: req!(b"StopDDC1"),
            set_callbacks: req!(b"SetCallbacks"),
            // SAFETY: as above
            is_connected: unsafe { load::sym(&lib, b"IsDeviceConnected") },
            _lib: lib,
        })
    })
    .as_ref()
}

type Job = Box<dyn FnOnce() + Send>;

/// The thread that owns one radio: every call for it runs there.
struct DevThread {
    tx: Option<Sender<Job>>,
}

impl DevThread {
    fn new() -> Result<DevThread> {
        let (tx, rx) = channel::<Job>();
        std::thread::Builder::new()
            .name("G33DDC".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            })
            .map_err(|e| Error::Device(format!("G33DDC: cannot start its thread: {e}")))?;
        Ok(DevThread { tx: Some(tx) })
    }

    /// Runs `f` on the radio's thread and waits (at most 5 s) for it.
    fn call<R: Send + 'static>(&self, f: impl FnOnce() -> R + Send + 'static) -> Result<R> {
        let (rtx, rrx) = channel();
        let job: Job = Box::new(move || {
            let _ = rtx.send(f());
        });
        self.tx
            .as_ref()
            .and_then(|t| t.send(job).ok())
            .ok_or_else(|| Error::Device("G33DDC: its thread has ended".into()))?;
        rrx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| Error::Device("G33DDC: the radio does not answer".into()))
    }
}

/// The serial of the first radio, read from the device list as the
/// specification lays it out.
fn first_serial(a: &Api) -> Option<String> {
    // SAFETY: a null buffer asks for the count
    let n = unsafe { (a.get_device_list)(std::ptr::null_mut(), 0) };
    if !(1..=16).contains(&n) {
        return None;
    }
    let mut buf = vec![0u8; n as usize * INFO_STRIDE];
    // SAFETY: buf has room for n records of INFO_STRIDE bytes
    if unsafe { (a.get_device_list)(buf.as_mut_ptr().cast(), buf.len() as u32) } <= 0 {
        return None;
    }
    let s: Vec<u8> = buf[SERIAL_AT..SERIAL_AT + 64].iter().take_while(|&&b| b != 0).copied().collect();
    let s = String::from_utf8_lossy(&s).trim().to_owned();
    (!s.is_empty()).then_some(s)
}

pub fn list() -> Vec<Radio> {
    let Some(a) = api() else {
        return Vec::new();
    };
    let Ok(t) = DevThread::new() else {
        return Vec::new();
    };
    let serial = t.call(move || first_serial(a)).ok().flatten();
    serial
        .map(|s| Radio { driver: "g33ddc", args: format!("serial={s}"), name: format!("WiNRADiO G33DDC {s}") })
        .into_iter()
        .collect()
}

pub const INSTALL_HINT: &str = "the WiNRADiO G33DDC needs WiNRADiO's G33DDCAPI.dll (Windows, with the G33DDC application; or copy \
     the 64-bit DLL next to the program), then look for radios again";

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub serial: String,
    pub preamp: bool,
    pub dither: bool,
    pub ppm: f64,
    pub rate: Option<f64>,
    pub center: Option<f64>,
}

impl Options {
    pub fn from_args(a: &crate::Args) -> Result<Options> {
        Ok(Options {
            serial: a.get("serial").unwrap_or("").to_owned(),
            preamp: a.flag_or("preamp", false)?,
            dither: a.flag_or("dither", false)?,
            ppm: a.num_or("ppm", 0.0)?,
            rate: a.num("rate")?,
            center: a.num("freq")?,
        })
    }
}

/// The attenuator for a gain: 21 dB is none, 3 dB steps.
pub fn attenuator(gain_db: f64) -> u32 {
    (((21.0 - gain_db.clamp(0.0, 21.0)) / 3.0).round() as u32).min(7) * 3
}

unsafe extern "system" fn ddc1(buf: *const c_void, n: u32, bits: u32, user: usize) {
    if buf.is_null() || n == 0 || user == 0 || (bits != 16 && bits != 32) {
        return;
    }
    // SAFETY: user is the Feed kept alive until the stream has stopped (or
    // leaked); buf holds n I/Q pairs of `bits` for the call
    let feed = unsafe { &*(user as *const Feed) };
    let out: Vec<Complex32> = if bits == 16 {
        // SAFETY: as above
        let p = unsafe { std::slice::from_raw_parts(buf as *const i16, 2 * n as usize) };
        p.chunks_exact(2)
            .map(|c| Complex32::new(f32::from(c[0]) / 32768.0, f32::from(c[1]) / 32768.0))
            .collect()
    } else {
        // SAFETY: as above
        let p = unsafe { std::slice::from_raw_parts(buf as *const i32, 2 * n as usize) };
        p.chunks_exact(2)
            .map(|c| Complex32::new((f64::from(c[0]) / 2_147_483_648.0) as f32, (f64::from(c[1]) / 2_147_483_648.0) as f32))
            .collect()
    };
    feed.push(&out);
}

pub struct G33Source {
    api: &'static Api,
    t: DevThread,
    h: i32,
    feed: Arc<Feed>,
    started: bool,
    rate: f64,
    rates: Vec<f64>,
    center: Hz,
    o: Options,
    checked: std::time::Instant,
}

impl G33Source {
    pub fn open(o: &Options, rate: f64) -> Result<G33Source> {
        let Some(a) = api() else {
            return Err(Error::Unsupported(load::problem("G33DDCAPI", ENV, &lib_names(), INSTALL_HINT)));
        };
        let t = DevThread::new()?;
        let serial = if o.serial.is_empty() { t.call(move || first_serial(a))?.unwrap_or_default() } else { o.serial.clone() };
        let cs = std::ffi::CString::new(serial).map_err(|_| Error::Format("G33DDC: bad serial".into()))?;
        // SAFETY: cs is a valid string for the call
        let h = t.call(move || unsafe { (a.open_device)(cs.as_ptr()) })?;
        if h < 0 {
            return Err(Error::Device("WiNRADiO G33DDC: cannot open the radio (in use by another program, or not connected)".into()));
        }
        let mut s = G33Source {
            api: a,
            t,
            h,
            feed: Arc::new(Feed::new("WiNRADiO G33DDC")),
            started: false,
            rate: 0.0,
            rates: Vec::new(),
            center: o.center.unwrap_or(7.1e6),
            o: o.clone(),
            checked: std::time::Instant::now(),
        };
        // from here on, drop closes the radio whatever fails
        let types = s.t.call(move || {
            // SAFETY: plain calls on the radio, on its own thread
            unsafe {
                if (a.set_power)(h, 1) == 0 {
                    return Vec::new();
                }
                (a.set_preselectors)(h, 0, 50_000_000);
                let mut n = 0u32;
                if (a.get_ddc1_count)(h, &mut n) == 0 || n > 64 {
                    return Vec::new();
                }
                (0..n)
                    .map(|i| {
                        let mut d = DdcInfo::default();
                        if (a.get_ddc_info)(h, i, &mut d) == 0 { DdcInfo::default() } else { d }
                    })
                    .collect::<Vec<_>>()
            }
        })?;
        if types.iter().all(|d| d.rate == 0) {
            return Err(Error::Device("WiNRADiO G33DDC: the radio did not start (power on or its DDC types failed)".into()));
        }
        let want = o.rate.unwrap_or(if rate > 0.0 { rate } else { 0.0 });
        let rates: Vec<u32> = types.iter().map(|d| d.rate).collect();
        let pick = (0..rates.len())
            .filter(|&i| rates[i] > 0 && f64::from(rates[i]) >= want * 0.999)
            .min_by_key(|&i| rates[i])
            .or_else(|| (0..rates.len()).max_by_key(|&i| rates[i]))
            .unwrap_or(0);
        s.rates = rates.iter().filter(|&&r| r > 0).map(|&r| f64::from(r)).collect();
        s.rates.sort_by(f64::total_cmp);
        s.rate = f64::from(rates[pick]);
        let (dither, preamp, feed_ptr) = (i32::from(o.dither), i32::from(o.preamp), Arc::as_ptr(&s.feed) as usize);
        let ok = s.t.call(move || {
            let cb = Callbacks { if_cb: 0, ddc1: Some(ddc1), ddc1_playback: 0, ddc2: 0, ddc2_pre: 0, audio: 0, audio_playback: 0 };
            // SAFETY: plain calls on the radio, on its own thread; the feed
            // outlives the stream (see drop)
            unsafe {
                (a.set_dithering)(h, dither);
                (a.set_preamp)(h, preamp);
                (a.set_ddc1)(h, pick as u32) != 0 && (a.set_callbacks)(h, &cb, feed_ptr) != 0
            }
        })?;
        if !ok {
            return Err(Error::Device(format!("WiNRADiO G33DDC: the DDC type for {} S/s was refused", s.rate)));
        }
        s.set_center_frequency(s.center)?;
        // SAFETY: plain call, on the radio's thread
        if !s.t.call(move || unsafe { (a.start_ddc1)(h, BUF_SAMPLES) } != 0)? {
            return Err(Error::Device("WiNRADiO G33DDC: the I/Q stream did not start".into()));
        }
        s.started = true;
        Ok(s)
    }
}

impl Drop for G33Source {
    fn drop(&mut self) {
        let (a, h, started) = (self.api, self.h, self.started);
        let r = self.t.call(move || {
            // SAFETY: plain calls on the radio, on its own thread
            unsafe {
                if started {
                    (a.stop_ddc1)(h);
                }
                (a.set_callbacks)(h, std::ptr::null(), 0);
                (a.set_power)(h, 0);
                (a.close_device)(h);
            }
        });
        if r.is_err() {
            // the callback may still come: its feed stays
            std::mem::forget(Arc::clone(&self.feed));
            log::error!("WiNRADiO G33DDC: the radio does not answer; replug it");
        }
        self.t.tx = None;
    }
}

impl Source for G33Source {
    fn sample_rate(&self) -> f64 {
        self.rate
    }
    fn center_frequency(&self) -> Hz {
        self.center
    }
    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        let (a, h) = (self.api, self.h);
        let hz = (f.max(0.0) / (1.0 + self.o.ppm * 1e-6)).clamp(0.0, MAX_HZ).round() as u32;
        // SAFETY: plain call, on the radio's thread
        if !self.t.call(move || unsafe { (a.set_ddc1_frequency)(h, hz) } != 0)? {
            return Err(Error::Device(format!("WiNRADiO G33DDC: the radio refused {hz} Hz")));
        }
        self.center = f;
        Ok(f)
    }
    /// The input attenuator; automatic gain leaves it.
    fn set_gain(&mut self, db: Option<f32>) -> Result<()> {
        let Some(db) = db else { return Ok(()) };
        let (a, h, att) = (self.api, self.h, attenuator(f64::from(db)));
        // SAFETY: plain call, on the radio's thread
        self.t.call(move || unsafe { (a.set_attenuator)(h, att) })?;
        Ok(())
    }
    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        // once a second: is the radio still there (unplugged, or the card reset)
        if let Some(c) = self.api.is_connected.filter(|_| self.checked.elapsed() >= Duration::from_secs(1)) {
            self.checked = std::time::Instant::now();
            let h = self.h;
            // SAFETY: plain call, on the radio's thread
            if self.feed.down().is_none() && self.t.call(move || unsafe { c(h) } == 0).unwrap_or(false) {
                self.feed.fail("the radio is no longer connected");
            }
        }
        self.feed.read(out)
    }
    fn is_realtime(&self) -> bool {
        true
    }
    fn describe(&self) -> String {
        self.feed
            .describe(&format!("{:.0} kS/s, preamp {}", self.rate / 1e3, if self.o.preamp { "on" } else { "off" }))
    }
    fn controls(&self) -> SourceControls {
        SourceControls { ppm: true, amp: true, ..Default::default() }
    }
    /// The input preamp: only the user's own switch.
    fn set_amp(&mut self, on: bool) -> Result<()> {
        let (a, h) = (self.api, self.h);
        // SAFETY: plain call, on the radio's thread
        self.t.call(move || unsafe { (a.set_preamp)(h, i32::from(on)) })?;
        self.o.preamp = on;
        Ok(())
    }
    fn set_ppm(&mut self, ppm: f64) -> Result<()> {
        self.o.ppm = ppm;
        self.set_center_frequency(self.center).map(|_| ())
    }
    fn sample_rates(&self) -> Vec<f64> {
        self.rates.clone()
    }
    fn notes(&self) -> Vec<String> {
        if self.center > MAX_HZ { vec!["the G33DDC is specified up to 50 MHz; the frequency was limited".into()] } else { Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attenuator_steps() {
        assert_eq!(attenuator(21.0), 0);
        assert_eq!(attenuator(0.0), 21);
        assert_eq!(attenuator(10.0), 12);
        assert_eq!(std::mem::size_of::<Callbacks>(), 7 * std::mem::size_of::<usize>());
    }
}
