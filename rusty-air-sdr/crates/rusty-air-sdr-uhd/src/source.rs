// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! One USRP as a source: `uhd_usrp_make`, set it up, a receive streamer read
//! by a thread of ours into a [`Feed`]. Port of `UsrpSource` in
//! `legacy/core/src/source/source_usrp.cpp`.

use super::api::{Api, api, cstr};
use super::feed::Feed;
use super::{Radio, ffi};
use rusty_air_sdr_core::{Complex32, Error, GainStage, Hz, Result, Source, SourceControls};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// What the driver arguments ask for.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// UHD's own device arguments, passed through ("serial", "addr" ...).
    pub device: Vec<(String, String)>,
    /// The receive channel (a B210: 0 = RF A, 1 = RF B).
    pub channel: usize,
    /// The receive input ("RX2", "TX/RX"); empty: UHD's default.
    pub antenna: String,
    pub rate: Option<f64>,
    pub gain_db: Option<f64>,
    pub center: Option<f64>,
    /// The analog filter in Hz; None: 95 % of the rate.
    pub bandwidth: Option<f64>,
    pub ppm: f64,
    /// "sc16" (default) or "sc8" (half the USB / Ethernet load).
    pub wire: String,
    /// Reference clock and time source; empty or "default": UHD's choice.
    pub clock: String,
    pub time: String,
}

/// A gain element of the channel ("PGA", "LNA" ...) and its range.
#[derive(Debug, Clone)]
pub(crate) struct Element {
    pub(crate) name: String,
    pub(crate) lo: f64,
    pub(crate) hi: f64,
}

/// A raw UHD handle used by the receive thread.
pub(crate) struct Raw(pub(crate) *mut c_void);
// SAFETY: UHD's streamer and metadata objects are used by one thread at a time
unsafe impl Send for Raw {}

/// A USRP as a source.
pub struct UsrpSource {
    pub(crate) api: &'static Api,
    pub(crate) dev: ffi::Usrp,
    pub(crate) ch: usize,
    pub(crate) feed: Arc<Feed>,
    pub(crate) radio: Radio,
    pub(crate) stop: Arc<AtomicBool>,
    pub(crate) done: Option<std::sync::mpsc::Receiver<()>>,
    pub(crate) rate: f64,
    pub(crate) center: Hz,
    pub(crate) ppm: f64,
    pub(crate) freq_range: Option<(f64, f64)>,
    pub(crate) gain_range: (f64, f64),
    pub(crate) elements: Vec<Element>,
    pub(crate) agc: bool,
    /// The samples come as "sc8".
    pub(crate) coarse: bool,
    pub(crate) notes: Vec<String>,
}

// SAFETY: the USRP handle is UHD's multi_usrp object, which takes settings
// from any thread; only the thread that owns the source calls it.
unsafe impl Send for UsrpSource {}

/// The words for a failed `uhd_usrp_make`.
pub fn open_failure(uhd_text: &str) -> String {
    let t = uhd_text.to_ascii_lowercase();
    if [
        "images_downloader",
        "could not find path for image",
        "could not find the image",
        "uhd_images_dir",
        "image not found",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return super::images::missing_note();
    }
    if t.contains("compatibility number") {
        return format!(
            "USRP: the firmware or FPGA image does not match this UHD version: use the images of the same UHD \
             (uhd_images_downloader), not ones from another program or version ({uhd_text})"
        );
    }
    let mut s = if uhd_text.is_empty() {
        "USRP: cannot open the radio (unplugged, or in use by another program?)".to_owned()
    } else {
        format!("USRP: cannot open the radio: {uhd_text}")
    };
    if cfg!(windows) && (t.contains("libusb") || t.contains("no devices found")) {
        s.push_str(". On Windows a USB USRP needs the WinUSB driver that comes with UHD (see Ettus' Windows install notes)");
    }
    s
}

impl UsrpSource {
    pub fn open(o: &Options, rate: f64) -> Result<UsrpSource> {
        let Some(api) = api() else {
            return Err(Error::Unsupported(super::install_note("A USRP")));
        };
        let mut pairs = o.device.clone();
        let has = |p: &[(String, String)], k: &str| p.iter().any(|(x, _)| x == k);
        let get = |p: &[(String, String)], k: &str| {
            p.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone())
        };
        let ty = get(&pairs, "type").unwrap_or_default();
        if !has(&pairs, "addr") && !has(&pairs, "resource") && (ty.is_empty() || ty == "b200") {
            // a USB B2xx: its firmware and FPGA images from the folders UHD
            // does not look in by itself (see images.rs)
            super::images::add(&mut pairs, None);
            let mut hint = vec!["type=b200".to_owned()];
            for k in ["serial", "fw"] {
                if let Some(v) = get(&pairs, k) {
                    hint.push(format!("{k}={v}"));
                }
            }
            let found = api.find(&hint.join(","));
            // found by serial: say so, so UHD does not search the networks too
            if ty.is_empty() && has(&pairs, "serial") && !found.is_empty() {
                pairs.push(("type".into(), "b200".into()));
            }
            if let [one] = found.as_slice() {
                super::images::add(&mut pairs, Some(super::field(one, "product")));
            }
        }
        let dargs = super::device_args(&pairs);
        let radio = {
            let mut r = super::radio_of(&dargs);
            if r.args.is_empty() {
                r.args = dargs.clone();
            }
            r
        };
        log::info!("USRP: opening \"{dargs}\"");
        let mut dev: ffi::Usrp = std::ptr::null_mut();
        let c = cstr(&dargs);
        // SAFETY: UHD writes its handle into dev
        let e = unsafe { (api.make)(&mut dev, c.as_ptr()) };
        if e != ffi::ERROR_NONE || dev.is_null() {
            let t = api.text(std::ptr::null_mut());
            if !dev.is_null() {
                // SAFETY: the handle UHD made
                unsafe { (api.free)(&mut dev) };
            }
            return Err(Error::Device(open_failure(&t)));
        }
        let mut s = UsrpSource {
            api,
            dev,
            ch: o.channel,
            feed: Arc::new(Feed::new(radio.name.clone(), 1 << 22)),
            radio,
            stop: Arc::new(AtomicBool::new(false)),
            done: None,
            rate: 0.0,
            center: o.center.unwrap_or(100e6),
            ppm: o.ppm,
            freq_range: None,
            gain_range: (0.0, 76.0),
            elements: Vec::new(),
            agc: false,
            coarse: o.wire == "sc8",
            notes: Vec::new(),
        };
        // from here on Drop frees the handle
        s.setup(o, o.rate.unwrap_or(rate))?;
        s.start(if s.coarse { "sc8" } else { "sc16" })?;
        super::mark_in_use(&s.radio, true);
        Ok(s)
    }

    pub(crate) fn fail(&self, what: &str) -> Error {
        Error::Device(format!("USRP: {what}: {}", self.api.text(self.dev)))
    }
}

impl Drop for UsrpSource {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // the thread leaves within one receive wait; a UHD that hangs leaves
        // the radio open rather than this program stuck
        if let Some(done) = self.done.take()
            && done.recv_timeout(Duration::from_secs(4)).is_err()
        {
            log::warn!("USRP: the receive stream did not stop within 4 s; the radio is left open");
            super::mark_in_use(&self.radio, false);
            return;
        }
        self.agc_off();
        // SAFETY: the handle made in open; the stream is already freed
        unsafe { (self.api.free)(&mut self.dev) };
        super::mark_in_use(&self.radio, false);
    }
}

impl Source for UsrpSource {
    fn sample_rate(&self) -> f64 {
        self.rate
    }

    fn center_frequency(&self) -> Hz {
        self.center
    }

    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        self.tune(f)
    }

    /// dB in the radio's range; None = the radio's AGC (B2xx) or two thirds.
    fn set_gain(&mut self, db: Option<f32>) -> Result<()> {
        self.apply_gain(db)
    }

    /// The gain elements one by one, where the channel has more than one
    /// (a single one is the overall gain).
    fn gain_stages(&self) -> Vec<GainStage> {
        if self.elements.len() < 2 {
            return Vec::new();
        }
        self.elements
            .iter()
            .map(|e| {
                let c = cstr(&e.name);
                let mut v = e.lo;
                // SAFETY: a plain call on the open handle
                unsafe { (self.api.get_rx_gain)(self.dev, self.ch, c.as_ptr(), &mut v) };
                GainStage::new(
                    &stage_key(&e.name),
                    &e.name,
                    (e.lo as f32, e.hi as f32),
                    1.0,
                    "dB",
                    v as f32,
                )
            })
            .collect()
    }

    fn set_gain_stage(&mut self, key: &str, value: f32) -> Result<()> {
        let Some(e) = self
            .elements
            .iter()
            .find(|e| stage_key(&e.name) == key)
            .cloned()
        else {
            return Err(Error::Unsupported(format!("USRP: gain stage {key}")));
        };
        self.agc_off();
        let c = cstr(&e.name);
        let v = f64::from(value).clamp(e.lo, e.hi);
        // SAFETY: a plain call on the open handle
        if unsafe { (self.api.set_rx_gain)(self.dev, v, self.ch, c.as_ptr()) } != ffi::ERROR_NONE {
            return Err(self.fail(&format!("the gain of {} was refused", e.name)));
        }
        Ok(())
    }

    fn controls(&self) -> SourceControls {
        SourceControls {
            ppm: true,
            bits: if self.coarse { 8 } else { 0 },
            ..Default::default()
        }
    }

    fn set_ppm(&mut self, ppm: f64) -> Result<()> {
        self.ppm = ppm;
        self.tune(self.center).map(|_| ())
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

    fn notes(&self) -> Vec<String> {
        self.notes.clone()
    }
}

/// The key of a gain element's stage ("usrp.pga0").
pub fn stage_key(element: &str) -> String {
    format!("usrp.{}", element.to_ascii_lowercase())
}
