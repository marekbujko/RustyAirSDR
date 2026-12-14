// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! One RSP as a source: select it through the API, set it up, `Init` with
//! callbacks that push into a [`Feed`], `Update` for each change.

use super::api::{Api, api};
use super::{ffi, gain};
use crate::feed::Feed;
use rusty_air_sdr_core::{Complex32, Error, GainStage, Hz, Result, Source, SourceControls};
use std::ffi::{c_short, c_uint, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

/// What the API's threads see.
struct Ctx {
    feed: Arc<Feed>,
    removed: AtomicBool,
    overloads: AtomicU32,
    dev: *mut c_void,
}

unsafe extern "C" fn stream(
    xi: *mut c_short,
    xq: *mut c_short,
    _p: *mut ffi::StreamCbParams,
    n: c_uint,
    _reset: c_uint,
    ctx: *mut c_void,
) {
    if ctx.is_null() || xi.is_null() || xq.is_null() {
        return;
    }
    // SAFETY: ctx is the Ctx the source keeps alive until Uninit returned;
    // xi and xq hold n samples each for the length of the call
    let (c, i, q) = unsafe {
        (
            &*(ctx as *const Ctx),
            std::slice::from_raw_parts(xi, n as usize),
            std::slice::from_raw_parts(xq, n as usize),
        )
    };
    const K: f32 = 1.0 / 32768.0;
    let mut buf = [Complex32::default(); 1024];
    for (ci, cq) in i.chunks(1024).zip(q.chunks(1024)) {
        for (k, (a, b)) in ci.iter().zip(cq).enumerate() {
            buf[k] = Complex32::new(f32::from(*a) * K, f32::from(*b) * K);
        }
        c.feed.push(&buf[..ci.len()]);
    }
}

unsafe extern "C" fn event(id: i32, tuner: i32, p: *mut ffi::EventParams, ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    // SAFETY: as in `stream`
    let c = unsafe { &*(ctx as *const Ctx) };
    match id {
        ffi::EVENT_POWER_OVERLOAD => {
            // SAFETY: p points at the event's parameters when not null
            if !p.is_null() && unsafe { (*p).first } == 0 {
                let n = c.overloads.fetch_add(1, Ordering::Relaxed) + 1;
                if n <= 5 || n % 100 == 0 {
                    log::warn!("SDRplay: power overload ({n} so far): lower the gain");
                }
            }
            // the API reports the next change only after this
            if let Some(a) = api() {
                // SAFETY: a plain API call on the open radio
                unsafe { (a.update)(c.dev, tuner, ffi::UPDATE_CTRL_OVERLOAD_ACK, ffi::EXT1_NONE) };
            }
        }
        ffi::EVENT_DEVICE_REMOVED | ffi::EVENT_DEVICE_FAILURE => {
            c.removed.store(true, Ordering::Relaxed);
            c.feed.fail("the radio was unplugged or stopped working");
        }
        _ => {}
    }
}

/// What the driver arguments ask for (`serial=`, `port=`, `gain=` ...).
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Empty: the first radio the API offers.
    pub serial: String,
    pub port: usize,
    pub rate: Option<f64>,
    pub gain_db: Option<f64>,
    pub center: Option<f64>,
    pub bias: bool,
    pub fm_notch: bool,
    pub dab_notch: bool,
    pub ppm: f64,
}

/// An RSP as a source.
pub struct SdrplaySource {
    api: &'static Api,
    dev: ffi::Device,
    ch: *mut ffi::RxChannelParams,
    pub(crate) devp: *mut ffi::DevParams,
    ctx: Option<Box<Ctx>>,
    feed: Arc<Feed>,
    pub(crate) hw: u8,
    pub(crate) port: usize,
    pub(crate) rate: f64,
    pub(crate) center: Hz,
    pub(crate) gain_db: f64,
    /// Stages set one by one: (LNA state, IF gain reduction).
    pub(crate) stages: Option<(u8, i32)>,
    pub(crate) bias: bool,
    /// The notches the arguments ask for (`fmnotch=on`, `dabnotch=on`).
    pub(crate) arg_notch: (bool, bool),
    /// The notches the radio has on now: (FM, DAB).
    pub(crate) notch: (bool, bool),
}

// SAFETY: the raw pointers are the API's parameter blocks of the selected
// radio, used only by the thread that owns the source (the API's own
// threads get only the Ctx).
unsafe impl Send for SdrplaySource {}

impl SdrplaySource {
    pub fn open(a: &Options, rate: f64) -> Result<SdrplaySource> {
        let Some(api) = api() else {
            return Err(Error::Unsupported(super::install_note("An SDRplay radio")));
        };
        api.ensure_open()
            .map_err(|e| Error::Device(format!("SDRplay: {e}")))?;
        let want = a.serial.clone();
        let port = a.port.min(2);
        let mut dev = None;
        // a radio just released comes back in the service's list after a moment
        for _ in 0..30 {
            let mut devs = [ffi::Device::default(); ffi::MAX_DEVICES];
            let mut n = 0u32;
            // SAFETY: the array holds MAX_DEVICES; the lock is held until the
            // radio is selected, so no other program takes it in between
            unsafe {
                (api.lock)();
                if (api.get_devices)(devs.as_mut_ptr(), &mut n, ffi::MAX_DEVICES as u32)
                    == ffi::SUCCESS
                {
                    dev = devs[..(n as usize).min(ffi::MAX_DEVICES)]
                        .iter()
                        .find(|d| want.is_empty() || d.serial() == want)
                        .copied();
                }
            }
            if dev.is_some() {
                break;
            }
            // SAFETY: releases the lock taken above
            unsafe { (api.unlock)() };
            std::thread::sleep(Duration::from_millis(100));
        }
        let Some(mut dev) = dev else {
            return Err(Error::Device(format!(
                "SDRplay: the radio {want} is not available (unplugged, or in use by another program such as SDRconnect)"
            )));
        };
        if dev.hwVer == ffi::RSPDUO {
            dev.tuner = if port == 1 {
                ffi::TUNER_B
            } else {
                ffi::TUNER_A
            };
            dev.rspDuoMode = ffi::RSPDUO_SINGLE_TUNER;
            dev.rspDuoSampleFreq = 0.0;
        }
        // SAFETY: dev is the API's own entry; the lock is released after
        let e = unsafe {
            let e = (api.select)(&mut dev);
            (api.unlock)();
            e
        };
        if e != ffi::SUCCESS {
            return Err(Error::Device(format!(
                "SDRplay: cannot open the radio: {}",
                api.err(e)
            )));
        }
        if dev.tuner != ffi::TUNER_A && dev.tuner != ffi::TUNER_B {
            dev.tuner = ffi::TUNER_A;
        }
        let mut params: *mut ffi::DeviceParams = std::ptr::null_mut();
        // SAFETY: the API fills the pointer with its own parameter block
        let e = unsafe { (api.params)(dev.dev, &mut params) };
        // SAFETY: params is the API's block when the call succeeded
        let (devp, ch) = if e == ffi::SUCCESS && !params.is_null() {
            unsafe {
                (
                    (*params).devParams,
                    if dev.tuner == ffi::TUNER_B {
                        (*params).rxChannelB
                    } else {
                        (*params).rxChannelA
                    },
                )
            }
        } else {
            (std::ptr::null_mut(), std::ptr::null_mut())
        };
        if ch.is_null() {
            // SAFETY: the radio was selected above
            unsafe { (api.release)(&mut dev) };
            return Err(Error::Device(format!(
                "SDRplay: cannot read the radio's settings: {}",
                api.err(e)
            )));
        }
        let name = format!("SDRplay {}", super::api::model(dev.hwVer));
        let mut s = SdrplaySource {
            api,
            hw: dev.hwVer,
            dev,
            ch,
            devp,
            ctx: None,
            feed: Arc::new(Feed::new(name, 1 << 22)),
            port,
            rate: 0.0,
            center: a.center.unwrap_or(100e6),
            gain_db: a.gain_db.unwrap_or(60.0),
            stages: None,
            bias: a.bias,
            arg_notch: (a.fm_notch, a.dab_notch),
            notch: (false, false),
        };
        // from here Drop releases the radio, and takes it off the open list
        super::opened(s.hw, &s.dev.serial());
        s.setup(a, rate)?;
        s.start()?;
        Ok(s)
    }

    pub(crate) fn ch(&mut self) -> &mut ffi::RxChannelParams {
        // SAFETY: the API's block of the selected radio, alive until release
        unsafe { &mut *self.ch }
    }

    pub(crate) fn hi_z(&self) -> bool {
        self.port == 2 && (self.hw == ffi::RSP2 || self.hw == ffi::RSPDUO)
    }

    fn start(&mut self) -> Result<()> {
        let ctx = Box::new(Ctx {
            feed: Arc::clone(&self.feed),
            removed: AtomicBool::new(false),
            overloads: AtomicU32::new(0),
            dev: self.dev.dev,
        });
        let mut cb = ffi::CallbackFns {
            StreamACbFn: Some(stream),
            StreamBCbFn: Some(stream),
            EventCbFn: Some(event),
        };
        let p = &*ctx as *const Ctx as *mut c_void;
        // SAFETY: ctx outlives the stream: it is dropped only after Uninit returned
        let e = unsafe { (self.api.init)(self.dev.dev, &mut cb, p) };
        if e != ffi::SUCCESS {
            let detail = self.api.detail(&mut self.dev);
            return Err(Error::Device(format!(
                "SDRplay: the radio did not start: {} {detail}",
                self.api.err(e)
            )));
        }
        self.ctx = Some(ctx);
        Ok(())
    }

    /// One `Update` for what changed; the API refuses a new one while the
    /// last is being applied, so it is tried again a few times.
    pub(crate) fn update(&mut self, why: u32, why1: u32) -> Result<()> {
        if why == ffi::UPDATE_NONE && why1 == ffi::EXT1_NONE {
            return Ok(());
        }
        let mut e = ffi::SUCCESS;
        for _ in 0..5 {
            // SAFETY: a plain API call on the open radio
            e = unsafe { (self.api.update)(self.dev.dev, self.dev.tuner, why, why1) };
            if ![
                ffi::RF_UPDATE_ERROR,
                ffi::GAIN_UPDATE_ERROR,
                ffi::FS_UPDATE_ERROR,
            ]
            .contains(&e)
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if e != ffi::SUCCESS {
            return Err(Error::Device(format!(
                "SDRplay: the radio did not take the new settings: {}",
                self.api.err(e)
            )));
        }
        Ok(())
    }

    /// The gain stages for the overall gain or the user's own.
    fn apply_gain(&mut self) -> Result<()> {
        let (lna, gr) = self
            .stages
            .unwrap_or_else(|| gain::split(self.hw, self.center, self.gain_db, self.hi_z()));
        let g = &mut self.ch().tunerParams.gain;
        if (g.LNAstate, g.gRdB) == (lna, gr) {
            return Ok(());
        }
        (g.LNAstate, g.gRdB) = (lna, gr);
        self.update(ffi::UPDATE_TUNER_GR, ffi::EXT1_NONE)
    }

    fn set_bias(&mut self, on: bool) -> Result<()> {
        let (why, why1) = match self.hw {
            ffi::RSP1A | ffi::RSP1B => {
                self.ch().rsp1aTunerParams.biasTEnable = on.into();
                (ffi::UPDATE_RSP1A_BIAS_T, ffi::EXT1_NONE)
            }
            ffi::RSP2 => {
                self.ch().rsp2TunerParams.biasTEnable = on.into();
                (ffi::UPDATE_RSP2_BIAS_T, ffi::EXT1_NONE)
            }
            ffi::RSPDUO if self.port == 1 => {
                self.ch().rspDuoTunerParams.biasTEnable = on.into();
                (ffi::UPDATE_RSPDUO_BIAS_T, ffi::EXT1_NONE)
            }
            ffi::RSPDX | ffi::RSPDX_R2 if !self.devp.is_null() => {
                // SAFETY: the API's device block
                unsafe { (*self.devp).rspDxParams.biasTEnable = on.into() };
                (ffi::UPDATE_NONE, ffi::EXT1_RSPDX_BIAS_T)
            }
            _ => return Err(Error::Unsupported("antenna power on this input".into())),
        };
        self.update(why, why1)?;
        self.bias = on;
        Ok(())
    }

    fn has_bias(&self) -> bool {
        matches!(
            self.hw,
            ffi::RSP1A | ffi::RSP1B | ffi::RSP2 | ffi::RSPDX | ffi::RSPDX_R2
        ) || (self.hw == ffi::RSPDUO && self.port == 1)
    }
}

impl Drop for SdrplaySource {
    fn drop(&mut self) {
        super::closed(&self.dev.serial());
        if self.bias {
            let _ = self.set_bias(false);
        }
        // Uninit waits for the service, and after a stalled USB stream it may
        // never return: given 4 s on a helper thread, else the radio is left
        // selected (releasing it would block too) and the Ctx is leaked
        let (tx, rx) = std::sync::mpsc::channel();
        let (uninit, dev) = (self.api.uninit, self.dev.dev as usize);
        let started = self.ctx.is_some();
        if started {
            let _ = std::thread::Builder::new()
                .name("rusty-air-sdr-sdrplay-stop".into())
                .spawn(move || {
                    // SAFETY: a plain API call on the open radio
                    unsafe { uninit(dev as *mut c_void) };
                    let _ = tx.send(());
                });
        }
        if !started || rx.recv_timeout(Duration::from_secs(4)).is_ok() {
            // SAFETY: the radio was selected in open
            unsafe { (self.api.release)(&mut self.dev) };
        } else {
            log::warn!(
                "SDRplay: the API did not stop the stream within 4 s; unplug the radio or restart the SDRplay service"
            );
            if let Some(c) = self.ctx.take() {
                Box::leak(c);
            }
        }
    }
}

impl Source for SdrplaySource {
    fn sample_rate(&self) -> f64 {
        self.rate
    }

    fn center_frequency(&self) -> Hz {
        self.center
    }

    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        if !(1e3..=2e9).contains(&f) {
            return Err(Error::Unsupported(
                "SDRplay RSPs tune 1 kHz to 2 GHz".into(),
            ));
        }
        self.center = f;
        self.ch().tunerParams.rfFreq.rfHz = f;
        self.update(ffi::UPDATE_TUNER_FRF, ffi::EXT1_NONE)?;
        // the LNA table changes with the band
        self.apply_gain()?;
        Ok(f)
    }

    /// dB, 0..the model's top; None = 60 dB.
    fn set_gain(&mut self, db: Option<f32>) -> Result<()> {
        self.gain_db = db.map_or(60.0, f64::from);
        self.stages = None;
        self.apply_gain()
    }

    fn gain_stages(&self) -> Vec<GainStage> {
        // SAFETY: as in `ch`
        let g = unsafe { (*self.ch).tunerParams.gain };
        let n = gain::band(self.hw, self.center, self.hi_z()).gr.len();
        vec![
            GainStage::new(
                "sdrplay.lna",
                "LNA state (0 = most gain)",
                (0.0, (n - 1) as f32),
                1.0,
                "",
                f32::from(g.LNAstate),
            ),
            GainStage::new(
                "sdrplay.if",
                "IF gain",
                (0.0, (gain::GR_IF_MAX - gain::GR_IF_MIN) as f32),
                1.0,
                "dB",
                (gain::GR_IF_MAX - g.gRdB) as f32,
            ),
        ]
    }

    fn set_gain_stage(&mut self, key: &str, value: f32) -> Result<()> {
        let st = self.gain_stages();
        let Some(s) = st.iter().find(|s| s.key == key) else {
            return Err(Error::Unsupported(format!("SDRplay: gain stage {key}")));
        };
        let v = s.snap(value);
        // SAFETY: as in `ch`
        let g = unsafe { (*self.ch).tunerParams.gain };
        let (mut lna, mut gr) = self.stages.unwrap_or((g.LNAstate, g.gRdB));
        if key == "sdrplay.lna" {
            lna = v as u8;
        } else {
            gr = gain::GR_IF_MAX - v as i32;
        }
        self.stages = Some((lna, gr));
        self.apply_gain()
    }

    fn controls(&self) -> SourceControls {
        SourceControls {
            bias_tee: self.has_bias(),
            ppm: !self.devp.is_null(),
            fm_notch: self.notches().0,
            dab_notch: self.notches().1,
            ..Default::default()
        }
    }

    fn set_bias_tee(&mut self, on: bool) -> Result<()> {
        self.set_bias(on)
    }

    fn apply_radio_settings(&mut self, s: &rusty_air_sdr_core::RadioSettings) -> Result<()> {
        self.set_notches(s.fm_notch, s.dab_notch)
    }

    fn set_ppm(&mut self, ppm: f64) -> Result<()> {
        if self.devp.is_null() {
            return Err(Error::Unsupported("frequency correction".into()));
        }
        // SAFETY: the API's device block
        unsafe { (*self.devp).ppm = ppm };
        self.update(ffi::UPDATE_DEV_PPM, ffi::EXT1_NONE)
    }

    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        self.feed.read(out)
    }

    fn is_realtime(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        self.feed.describe(&format!("{:.3} Msps", self.rate / 1e6))
    }
}
