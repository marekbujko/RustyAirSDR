// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tektronix USB real-time spectrum analysers (RSA306, RSA306B, RSA500A,
//! RSA600A) as receivers, through Tektronix's RSA API (`RSA_API.dll`,
//! `libRSA_API.so`), loaded at run time. Port of
//! `legacy/core/src/source/source_rsa.cpp`, which was measured on an RSA306;
//! the function list is written out from the API's programmer manual
//! (077-1031), as in `legacy/core/src/source/rsa_api_min.h`.
//!
//! IQ streaming gives float I/Q in volts at 56 MS/s divided by 1 ... 4096.
//! The gain sets the reference level (0 dB = +30 dBm, each dB more is 1 dB
//! lower), and a signal at the reference level is 1.0. The device keeps
//! nothing it is told while it streams, so a retune stops it, sets the
//! values and runs it again (about 50 ms). It stays connected until the
//! program ends: connecting takes up to 3.5 s and disconnecting 4 s.
//!
//! Arguments: `serial=`, `preamp=on` (RSA500A / RSA600A; off otherwise),
//! `ppm=`, `rate=`, `freq=`, `gain=`.

use crate::Radio;
use crate::feed::Feed;
use crate::load;
use rusty_air_sdr_core::{Complex32, Error, Hz, Result, Source, SourceControls};
use std::ffi::{CStr, c_char, c_int};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

const TOP_RATE: f64 = 56e6;
const TOP_BW: f64 = 40e6;
const RATE_STEPS: u32 = 13;
const REF_TOP_DBM: f64 = 30.0;
/// Beyond 75 dB (-45 dBm) the analyser adds no sensitivity, only level.
pub const GAIN_MAX_DB: f64 = 75.0;
/// sqrt(0.05): 0 dBm into 50 ohm, as the API counts its volts.
const ZERO_DBM_AMP: f64 = 0.223_606_797_749_978_96;
const NO_ERROR: c_int = 0;
const ERR_BW_RANGE: c_int = 1303;
const MAX_DEV: usize = 20;
const SERIAL_LEN: usize = 100;
const TYPE_LEN: usize = 20;
const STATUS_LOST: u32 = (1 << 1) | (1 << 3) | (1 << 5);

/// `IQSTREAM_GetIQData`'s block information.
#[repr(C)]
struct IqInfo {
    timestamp: u64,
    trigger_count: c_int,
    trigger_indices: *mut c_int,
    scale_factor: f64,
    acq_status: u32,
}

type FnVoid = unsafe extern "C" fn() -> c_int;
type FnSetD = unsafe extern "C" fn(f64) -> c_int;
type FnGetD = unsafe extern "C" fn(*mut f64) -> c_int;

struct Api {
    _lib: libloading::Library,
    err_string: unsafe extern "C" fn(c_int) -> *const c_char,
    search: unsafe extern "C" fn(
        *mut c_int,
        *mut c_int,
        *mut [c_char; SERIAL_LEN],
        *mut [c_char; TYPE_LEN],
    ) -> c_int,
    connect: unsafe extern "C" fn(c_int) -> c_int,
    disconnect: FnVoid,
    run: FnVoid,
    stop: FnVoid,
    stream_start: FnVoid,
    stream_stop: FnVoid,
    set_center: FnSetD,
    set_ref: FnSetD,
    get_ref: Option<FnGetD>,
    set_bw: FnSetD,
    set_preamp: Option<unsafe extern "C" fn(bool) -> c_int>,
    acq_params: unsafe extern "C" fn(*mut f64, *mut f64) -> c_int,
    out_config: unsafe extern "C" fn(c_int, c_int) -> c_int,
    buf_size: unsafe extern "C" fn(*mut c_int) -> c_int,
    get_iq: unsafe extern "C" fn(*mut f32, *mut c_int, *mut IqInfo) -> c_int,
}

/// The library talks to one device at a time: its calls take turns here,
/// and the connection is kept here.
struct Conn {
    connected: String,
    streaming: bool,
    known: Vec<(String, String)>,
}

static CONN: Mutex<Conn> = Mutex::new(Conn {
    connected: String::new(),
    streaming: false,
    known: Vec::new(),
});

fn conn() -> MutexGuard<'static, Conn> {
    CONN.lock().unwrap_or_else(|e| e.into_inner())
}

fn lib_names() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(d) = std::env::var("RUSTY_AIR_SDR_RSA_DIR") {
        v.push(format!(
            "{d}/{}",
            if cfg!(windows) {
                "RSA_API.dll"
            } else {
                "libRSA_API.so"
            }
        ));
    }
    if cfg!(windows) {
        v.push("C:\\Tektronix\\RSA_API\\lib\\x64\\RSA_API.dll".into());
        v.push("RSA_API.dll".into());
    } else {
        for d in [
            "/opt/tektronix/RSA_API/lib/",
            "/usr/local/lib/",
            "/usr/lib/",
            "",
        ] {
            v.push(format!("{d}libRSA_API.so"));
        }
    }
    v
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        // (on Windows the library finds the DLLs beside it, RSA300API.dll
        // and the others, when it is loaded by its full path)
        let (lib, name) = load::open("RUSTY_AIR_SDR_RSA_LIB", &lib_names())?;
        macro_rules! req {
            ($n:literal) => {
                // SAFETY: the symbol has this signature in the RSA API (V2)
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
            err_string: req!(b"DEVICE_GetErrorString"),
            search: req!(b"DEVICE_Search"),
            connect: req!(b"DEVICE_Connect"),
            disconnect: req!(b"DEVICE_Disconnect"),
            run: req!(b"DEVICE_Run"),
            stop: req!(b"DEVICE_Stop"),
            stream_start: req!(b"IQSTREAM_Start"),
            stream_stop: req!(b"IQSTREAM_Stop"),
            set_center: req!(b"CONFIG_SetCenterFreq"),
            set_ref: req!(b"CONFIG_SetReferenceLevel"),
            set_bw: req!(b"IQSTREAM_SetAcqBandwidth"),
            acq_params: req!(b"IQSTREAM_GetAcqParameters"),
            out_config: req!(b"IQSTREAM_SetOutputConfiguration"),
            buf_size: req!(b"IQSTREAM_GetIQDataBufferSize"),
            get_iq: req!(b"IQSTREAM_GetIQData"),
            // SAFETY: as above
            get_ref: unsafe { load::sym(&lib, b"CONFIG_GetReferenceLevel") },
            // SAFETY: as above
            set_preamp: unsafe { load::sym(&lib, b"CONFIG_SetRFPreampEnable") },
            _lib: lib,
        })
    })
    .as_ref()
}

impl Api {
    fn text(&self, s: c_int) -> String {
        // SAFETY: the library returns a static string or null
        let p = unsafe { (self.err_string)(s) };
        let t = if p.is_null() {
            String::new()
        } else {
            // SAFETY: as above
            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
        };
        format!("{} ({s})", if t.is_empty() { "error" } else { &t })
    }

    /// (under CONN) the devices: (type, serial, id).
    fn search_ids(&self) -> Vec<(String, String, c_int)> {
        let mut n: c_int = 0;
        let mut ids = [0 as c_int; MAX_DEV];
        let mut serials = vec![[0 as c_char; SERIAL_LEN]; MAX_DEV];
        let mut types = vec![[0 as c_char; TYPE_LEN]; MAX_DEV];
        // SAFETY: the arrays hold MAX_DEV entries of the manual's sizes
        if unsafe {
            (self.search)(
                &mut n,
                ids.as_mut_ptr(),
                serials.as_mut_ptr(),
                types.as_mut_ptr(),
            )
        } != NO_ERROR
        {
            return Vec::new();
        }
        (0..(n.max(0) as usize).min(MAX_DEV))
            .map(|i| (text(&types[i]), text(&serials[i]), ids[i]))
            .filter(|t| !t.1.is_empty())
            .collect()
    }

    /// (under CONN) connects to `serial` unless it already is.
    fn connect_to(&self, c: &mut Conn, serial: &str) -> Result<()> {
        if c.connected == serial && !serial.is_empty() {
            return Ok(());
        }
        if !c.connected.is_empty() {
            // SAFETY: a plain call; another device is let go of first
            unsafe { (self.disconnect)() };
            c.connected.clear();
        }
        let found = self.search_ids();
        let Some(d) = found.iter().find(|d| serial.is_empty() || d.1 == serial) else {
            return Err(Error::Device(format!(
                "Tektronix RSA {serial} not found (unplugged, or in use by SignalVu-PC?)"
            )));
        };
        // SAFETY: the id came from the search just made
        let s = unsafe { (self.connect)(d.2) };
        if s != NO_ERROR {
            return Err(Error::Device(format!(
                "Tektronix RSA {}: the device did not connect: {}. Is it in use by SignalVu-PC?",
                d.1,
                self.text(s)
            )));
        }
        c.connected = d.1.clone();
        Ok(())
    }
}

fn text(f: &[c_char]) -> String {
    let b: Vec<u8> = f
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&b).trim().to_owned()
}

/// The highest frequency of a model ("RSA306B", "RSA507A" ...).
pub fn max_hz(model: &str) -> f64 {
    const M: [(&str, f64); 7] = [
        ("RSA306", 6.2e9),
        ("RSA503", 3e9),
        ("RSA507", 7.5e9),
        ("RSA513", 13.6e9),
        ("RSA518", 18e9),
        ("RSA603", 3e9),
        ("RSA607", 7.5e9),
    ];
    M.iter()
        .find(|m| model.starts_with(m.0))
        .map_or(6.2e9, |m| m.1)
}

/// The rate step for a rate: the slowest of the thirteen at or above it.
pub fn step_for(want: f64) -> u32 {
    let mut k = 0;
    while k + 1 < RATE_STEPS && TOP_RATE / f64::from(1u32 << (k + 1)) >= want * 0.999 {
        k += 1;
    }
    k
}

/// The analysers the RSA API sees. While one is connected the last list
/// stands: a search then would disturb it.
pub fn list() -> Vec<Radio> {
    let Some(a) = api() else {
        return Vec::new();
    };
    let mut c = conn();
    if c.connected.is_empty() || c.known.is_empty() {
        c.known = a.search_ids().into_iter().map(|d| (d.0, d.1)).collect();
    }
    c.known
        .iter()
        .map(|(t, s)| Radio {
            driver: "rsa",
            args: format!("serial={s}"),
            name: format!("Tektronix {} {s}", if t.is_empty() { "RSA" } else { t }),
        })
        .collect()
}

pub const INSTALL_HINT: &str = "Tektronix RSA analysers need Tektronix's RSA API (a free download from tek.com: \
     Support > Software, \"RSA API\"); install it, then look for radios again";

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub serial: String,
    pub preamp: bool,
    pub ppm: f64,
    pub rate: Option<f64>,
    pub center: Option<f64>,
    pub gain_db: Option<f64>,
}

impl Options {
    pub fn from_args(a: &crate::Args) -> Result<Options> {
        Ok(Options {
            serial: a.get("serial").unwrap_or("").to_owned(),
            preamp: a.flag_or("preamp", false)?,
            ppm: a.num_or("ppm", 0.0)?,
            rate: a.num("rate")?,
            center: a.num("freq")?,
            gain_db: a.num("gain")?,
        })
    }
}

struct Shared {
    feed: Feed,
    stop: AtomicBool,
    /// Volts to 1.0 at the reference level (f32 bits).
    scale: std::sync::atomic::AtomicU32,
}

pub struct RsaSource {
    api: &'static Api,
    serial: String,
    model_max: f64,
    rate: f64,
    center: Hz,
    gain_db: f64,
    preamp: bool,
    ppm: f64,
    sh: Arc<Shared>,
    reader: Option<(JoinHandle<()>, std::sync::mpsc::Receiver<()>)>,
}

impl RsaSource {
    pub fn open(o: &Options, rate: f64) -> Result<RsaSource> {
        let Some(a) = api() else {
            return Err(Error::Unsupported(INSTALL_HINT.into()));
        };
        let mut c = conn();
        if c.streaming {
            return Err(Error::Device(
                "Tektronix RSA: a device is already in use in this program (the RSA API has one at a time)".into(),
            ));
        }
        a.connect_to(&mut c, &o.serial)?;
        let serial = c.connected.clone();
        let model = c
            .known
            .iter()
            .find(|k| k.1 == serial)
            .map(|k| k.0.clone())
            .unwrap_or_default();
        let want = o.rate.unwrap_or(if rate > 0.0 { rate } else { 3.5e6 });
        let k = step_for(want);
        // SAFETY: plain calls on the connected device, under CONN
        let s = unsafe { (a.set_bw)(TOP_BW / f64::from(1u32 << k)) };
        if s != NO_ERROR && s != ERR_BW_RANGE {
            return Err(Error::Device(format!(
                "Tektronix RSA: the bandwidth was refused: {}",
                a.text(s)
            )));
        }
        let (mut bw, mut sr) = (0.0, 0.0);
        // SAFETY: as above
        if unsafe { (a.acq_params)(&mut bw, &mut sr) } != NO_ERROR || sr <= 0.0 {
            sr = TOP_RATE / f64::from(1u32 << k);
        }
        // SAFETY: as above; client output, float32 pairs
        let s = unsafe { (a.out_config)(0, 0) };
        if s != NO_ERROR {
            return Err(Error::Device(format!(
                "Tektronix RSA: the output format was refused: {}",
                a.text(s)
            )));
        }
        if let Some(f) = a.set_preamp {
            // SAFETY: as above. Off unless the user asked for it
            unsafe { f(o.preamp) };
        }
        let mut src = RsaSource {
            api: a,
            serial,
            model_max: max_hz(&model),
            rate: sr,
            center: o.center.unwrap_or(100e6),
            gain_db: o.gain_db.unwrap_or(40.0).clamp(0.0, GAIN_MAX_DB),
            preamp: o.preamp,
            ppm: o.ppm,
            sh: Arc::new(Shared {
                feed: Feed::new("Tektronix RSA"),
                stop: AtomicBool::new(false),
                scale: std::sync::atomic::AtomicU32::new(1.0f32.to_bits()),
            }),
            reader: None,
        };
        drop(c);
        // (CONN is let go of before `src` can drop: its drop takes CONN)
        let started = {
            let mut c = conn();
            src.tune(&mut c).and_then(|()| src.run(&mut c))
        };
        started?;
        src.start_reader();
        Ok(src)
    }

    /// (CONN, the device stopped) the frequency and the reference level.
    fn tune(&mut self, _c: &mut Conn) -> Result<()> {
        let a = self.api;
        // (the API has no frequency correction)
        let f = self.center.max(0.0) / (1.0 + self.ppm * 1e-6);
        // SAFETY: plain call on the connected device
        let s = unsafe { (a.set_center)(f) };
        if s != NO_ERROR {
            return Err(Error::Device(format!(
                "Tektronix RSA: the device refused {:.6} MHz: {}",
                f / 1e6,
                a.text(s)
            )));
        }
        let mut r = REF_TOP_DBM - self.gain_db;
        // SAFETY: as above
        if unsafe { (a.set_ref)(r) } == NO_ERROR
            && let Some(g) = a.get_ref
        {
            let mut took = r;
            // SAFETY: as above
            if unsafe { g(&mut took) } == NO_ERROR {
                r = took;
            }
        }
        let scale = (1.0 / (ZERO_DBM_AMP * 10f64.powf(r / 20.0))) as f32;
        self.sh.scale.store(scale.to_bits(), Ordering::Relaxed);
        Ok(())
    }

    fn run(&mut self, c: &mut Conn) -> Result<()> {
        let a = self.api;
        // SAFETY: plain calls on the connected device
        let s = unsafe { (a.run)() };
        let s = if s == NO_ERROR {
            unsafe { (a.stream_start)() }
        } else {
            s
        };
        if s != NO_ERROR {
            // SAFETY: as above; the connection is given up so the next open searches again
            unsafe {
                (a.stop)();
                (a.disconnect)();
            }
            c.connected.clear();
            return Err(Error::Device(format!(
                "Tektronix RSA: the device did not start: {}",
                a.text(s)
            )));
        }
        c.streaming = true;
        Ok(())
    }

    fn halt(&self, c: &mut Conn) {
        // SAFETY: plain calls on the connected device
        unsafe {
            (self.api.stream_stop)();
            (self.api.stop)();
        }
        c.streaming = false;
    }

    /// Stop, set, run again: the device takes nothing while it streams.
    fn retune(&mut self) -> Result<()> {
        let mut c = conn();
        self.halt(&mut c);
        let r = self.tune(&mut c);
        self.run(&mut c)?;
        r
    }

    fn start_reader(&mut self) {
        let (a, sh) = (self.api, Arc::clone(&self.sh));
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("RSA reader".into())
            .spawn(move || {
                read_loop(a, &sh);
                let _ = tx.send(());
            });
        match spawned {
            Ok(h) => self.reader = Some((h, rx)),
            Err(e) => self
                .sh
                .feed
                .fail(format!("cannot start the reader thread: {e}")),
        }
    }
}

fn read_loop(a: &Api, sh: &Shared) {
    let mut block: c_int = 0;
    {
        let _c = conn();
        // SAFETY: plain call
        if unsafe { (a.buf_size)(&mut block) } != NO_ERROR || block <= 0 {
            block = 131_072;
        }
    }
    let mut buf = vec![0f32; 2 * block as usize + 16];
    let mut out = Vec::new();
    let mut said = 0u32;
    while !sh.stop.load(Ordering::Relaxed) {
        let mut n: c_int = 0;
        let mut info = IqInfo {
            timestamp: 0,
            trigger_count: 0,
            trigger_indices: std::ptr::null_mut(),
            scale_factor: 0.0,
            acq_status: 0,
        };
        let s = {
            let c = conn();
            if !c.streaming {
                drop(c);
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            // SAFETY: buf holds the API's block size in pairs
            unsafe { (a.get_iq)(buf.as_mut_ptr(), &mut n, &mut info) }
        };
        if s != NO_ERROR {
            sh.feed.fail(format!("the stream ended: {}", a.text(s)));
            return;
        }
        if n <= 0 {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let k = f32::from_bits(sh.scale.load(Ordering::Relaxed));
        out.clear();
        out.extend(buf[..2 * n as usize].chunks_exact(2).map(|p| {
            let c = Complex32::new(p[0] * k, p[1] * k);
            if c.re.is_finite() && c.im.is_finite() {
                c
            } else {
                Complex32::default()
            }
        }));
        sh.feed.push(&out);
        let lost = info.acq_status & STATUS_LOST;
        if lost & !said != 0 {
            said |= lost;
            log::warn!(
                "Tektronix RSA: samples were lost: at this rate the USB port or the computer does not keep up"
            );
        }
    }
}

impl Drop for RsaSource {
    fn drop(&mut self) {
        self.sh.stop.store(true, Ordering::Relaxed);
        if let Some((h, done)) = self.reader.take() {
            if done.recv_timeout(Duration::from_secs(3)).is_err() {
                log::error!("Tektronix RSA: the device does not answer; replug it");
                return;
            }
            let _ = h.join();
        }
        let mut c = conn();
        self.halt(&mut c);
        if let Some(f) = self.api.set_preamp.filter(|_| self.preamp) {
            // SAFETY: plain call; the preamp does not stay on
            unsafe { f(false) };
        }
    }
}

impl Source for RsaSource {
    fn sample_rate(&self) -> f64 {
        self.rate
    }

    fn center_frequency(&self) -> Hz {
        self.center
    }

    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        if (f - self.center).abs() < 0.5 {
            return Ok(f);
        }
        self.center = f.max(0.0);
        self.retune()?;
        Ok(self.center)
    }

    /// The reference level; automatic gain keeps it where it is.
    fn set_gain(&mut self, db: Option<f32>) -> Result<()> {
        let Some(db) = db else {
            return Ok(());
        };
        let g = f64::from(db).clamp(0.0, GAIN_MAX_DB);
        if (g - self.gain_db).abs() < 0.01 {
            return Ok(());
        }
        self.gain_db = g;
        self.retune()
    }

    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        self.sh.feed.read(out)
    }

    fn is_realtime(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        self.sh.feed.describe(&format!(
            "{}, {:.6} MS/s, reference {:.0} dBm",
            self.serial,
            self.rate / 1e6,
            REF_TOP_DBM - self.gain_db
        ))
    }

    fn controls(&self) -> SourceControls {
        SourceControls {
            ppm: true,
            amp: self.api.set_preamp.is_some(),
            ..Default::default()
        }
    }

    /// The preamp of the RSA500A / RSA600A: only the user's switch.
    fn set_amp(&mut self, on: bool) -> Result<()> {
        let Some(f) = self.api.set_preamp else {
            return Err(Error::Unsupported(
                "this RSA API has no preamp switch".into(),
            ));
        };
        let _c = conn();
        // SAFETY: plain call
        let s = unsafe { f(on) };
        if s != NO_ERROR {
            return Err(Error::Device(format!(
                "Tektronix RSA: preamp refused: {}",
                self.api.text(s)
            )));
        }
        self.preamp = on;
        Ok(())
    }

    fn set_ppm(&mut self, ppm: f64) -> Result<()> {
        self.ppm = ppm;
        self.retune()
    }

    fn sample_rates(&self) -> Vec<f64> {
        (0..RATE_STEPS)
            .map(|k| TOP_RATE / f64::from(1u32 << k))
            .collect()
    }

    fn notes(&self) -> Vec<String> {
        if self.center < 9e3 || self.center > self.model_max {
            vec![format!(
                "this analyser is specified for 9 kHz to {:.1} GHz; the signal may be weak or absent",
                self.model_max / 1e9
            )]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_steps() {
        assert_eq!(step_for(60e6), 0);
        assert_eq!(step_for(56e6), 0);
        assert_eq!(step_for(3.5e6), 4);
        assert_eq!(step_for(1.0), 12);
    }

    #[test]
    fn models() {
        assert_eq!(max_hz("RSA306B"), 6.2e9);
        assert_eq!(max_hz("RSA513A"), 13.6e9);
    }
}
