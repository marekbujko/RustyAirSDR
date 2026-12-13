// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! One LimeSDR as a source (port of `LimeSource` in
//! `legacy/core/src/source/source_limesdr.cpp`): open, init, receive channel
//! 0 only, calibrate, stream. The transmitter is never enabled.

use crate::api::{self, Api};
use crate::board::{self, Board};
use crate::stream::{Feed, Reader};
use crate::{ffi, gain};
use rusty_air_sdr_core::{Complex32, Error, GainStage, Hz, Result, Source, SourceControls};
use std::ffi::{CString, c_char};

/// What the driver arguments ask for.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Empty: the first radio found.
    pub serial: String,
    /// "LNAL", "LNAH", "LNAW"; empty: by frequency.
    pub port: String,
    /// "limesuiteng" or "limesuite": which library, when both see the radio.
    pub lib: String,
    pub rate: Option<f64>,
    pub gain_db: Option<f64>,
    pub center: Option<f64>,
    pub ppm: f64,
    /// External reference clock in Hz (LimeSDR-USB only).
    pub ext_ref: Option<f64>,
    /// false: skip the DC / IQ calibration (it fails on some boards).
    pub calibrate: bool,
    /// Opened by a scanner: recalibrate only across the input crossover.
    pub scan: bool,
}

/// A LimeSDR as a source.
pub struct LimeSource {
    api: &'static Api,
    dev: *mut ffi::Dev,
    board: Board,
    port: String,
    stream: Box<ffi::Stream>,
    streaming: bool,
    reader: Option<Reader>,
    feed: std::sync::Arc<Feed>,
    rate: f64,
    center: Hz,
    lo_range: (f64, f64),
    nco_on: bool,
    cal_lo: f64,
    calibrate: bool,
    scan: bool,
    gain_db: f64,
    /// G_LNA_RFE, G_TIA_RFE, G_PGA_RBB codes as last read or set.
    stages: Option<(u16, u16, u16)>,
    ppm: f64,
    notes: Vec<String>,
}

// SAFETY: the device handle is used by the thread that owns the source; the
// reader thread gets only the stream (see stream.rs).
unsafe impl Send for LimeSource {}

/// The radio list entry to open: (library, entry text).
fn find(o: &Options) -> Result<(&'static Api, String)> {
    let apis = api::apis();
    if apis.is_empty() {
        return Err(Error::Unsupported(crate::install_note("A LimeSDR")));
    }
    let mut problems = Vec::new();
    for a in apis {
        if !o.lib.is_empty() && a.ng != o.lib.eq_ignore_ascii_case("limesuiteng") {
            continue;
        }
        match a.devices() {
            Ok(list) => {
                if let Some(info) =
                    list.into_iter().find(|i| o.serial.is_empty() || board::field(i, "serial").as_deref() == Some(o.serial.as_str()))
                {
                    return Ok((a, info));
                }
            }
            Err(e) => problems.push(e),
        }
    }
    let what = if o.serial.is_empty() {
        "no LimeSDR found".to_owned()
    } else {
        format!("the LimeSDR {} is not connected (or in use by another program)", o.serial)
    };
    let extra = if problems.is_empty() { String::new() } else { format!(" ({})", problems.join("; ")) };
    Err(Error::Device(format!("LimeSDR: {what}{extra}")))
}

impl LimeSource {
    pub fn open(o: &Options, rate: f64) -> Result<LimeSource> {
        let (api, info) = find(o)?;
        let board = board::board(&info);
        let c_info = CString::new(info.clone()).map_err(|_| Error::Device("LimeSDR: bad device text".into()))?;
        let mut s = LimeSource {
            api,
            dev: std::ptr::null_mut(),
            port: o.port.to_ascii_uppercase(),
            stream: Box::default(),
            streaming: false,
            reader: None,
            feed: Feed::new(board.model.clone(), 1 << 23),
            rate: 0.0,
            center: o.center.unwrap_or(100e6),
            lo_range: (0.0, 0.0),
            nco_on: false,
            cal_lo: 0.0,
            calibrate: o.calibrate,
            scan: o.scan,
            gain_db: o.gain_db.unwrap_or(gain::DEFAULT_DB),
            stages: None,
            ppm: o.ppm,
            notes: Vec::new(),
            board,
        };
        s.open_dev(&c_info)?;
        s.setup(o, rate)?;
        Ok(s)
    }

    fn fail(&self, what: &str) -> Error {
        Error::Device(format!("{}: {what}{}", self.board.model, self.api.text()))
    }

    fn open_dev(&mut self, info: &CString) -> Result<()> {
        let hint = board::open_hint(&self.board, cfg!(windows));
        // SAFETY: dev receives the library's handle; info is the list entry
        if unsafe { (self.api.open)(&mut self.dev, info.as_ptr(), std::ptr::null_mut()) } != 0 || self.dev.is_null() {
            self.dev = std::ptr::null_mut();
            return Err(Error::Device(format!("{}: cannot open the radio{}{hint}", self.board.model, self.api.text())));
        }
        // On some USB controllers a LimeSDR-USB misdetects its reference
        // (10 MHz in place of 30.72 MHz) on every other open, and LMS_Init then
        // fails: closing and opening once more clears it.
        if let Some(gc) = self.api.get_clock_freq {
            let mut r = 0.0;
            // SAFETY: plain calls on the open radio
            if unsafe { gc(self.dev, ffi::CLOCK_REF, &mut r) } == 0 && r == 10e6 && !self.board.mini {
                unsafe { (self.api.close)(self.dev) };
                self.dev = std::ptr::null_mut();
                if unsafe { (self.api.open)(&mut self.dev, info.as_ptr(), std::ptr::null_mut()) } != 0 || self.dev.is_null() {
                    self.dev = std::ptr::null_mut();
                    return Err(self.fail("cannot open the radio again after a reference clock misdetection"));
                }
            }
        }
        // SAFETY: as above
        if unsafe { (self.api.init)(self.dev) } != 0 {
            return Err(Error::Device(format!("{}: initialisation failed{}{hint}", self.board.model, self.api.text())));
        }
        Ok(())
    }

    fn setup(&mut self, o: &Options, rate: f64) -> Result<()> {
        let (a, d) = (self.api, self.dev);
        if let Some(hz) = o.ext_ref {
            let ok = board::has_ext_ref(&self.board)
                // SAFETY: a plain call on the open radio
                && a.set_clock_freq.is_some_and(|f| unsafe { f(d, ffi::CLOCK_EXTREF, hz) } == 0);
            if !ok {
                let why = if board::has_ext_ref(&self.board) { "" } else { ". This board has no reference clock input" };
                return Err(self.fail(&format!("the external reference clock ({:.2} MHz) was refused{why}", hz / 1e6)));
            }
        }
        // receive channel 0 only; the transmitter is never enabled
        // SAFETY: plain calls on the open radio
        if unsafe { (a.enable_channel)(d, false, 0, true) } != 0 {
            return Err(self.fail("cannot enable the receiver"));
        }
        if let Some(f) = a.get_lo_range {
            let mut r = ffi::Range::default();
            // SAFETY: writes one range
            if unsafe { f(d, false, &mut r) } == 0 && r.max > r.min {
                self.lo_range = (r.min, r.max);
            }
        }
        let mut r = ffi::Range::default();
        // SAFETY: writes one range
        unsafe { (a.get_sample_rate_range)(d, false, &mut r) };
        let want = board::rate_for(&self.board, o.rate.unwrap_or(rate), (r.min, r.max));
        // SAFETY: a plain call
        if unsafe { (a.set_sample_rate)(d, want, 0) } != 0 {
            return Err(self.fail(&format!("the sample rate {:.3} Msps was refused", want / 1e6)));
        }
        self.rate = want;
        if let Some(f) = a.get_sample_rate {
            let (mut host, mut rf) = (0.0, 0.0);
            // SAFETY: writes two floats
            if unsafe { f(d, false, 0, &mut host, &mut rf) } == 0 && host > 0.0 {
                self.rate = host;
            }
        }
        if self.board.mini && !self.board.usb3 && self.rate > board::MINI_USB2_RATE {
            self.notes.push(
                "LimeSDR Mini: this is a USB 2 port, samples above about 15 Msps are lost; use a USB 3 port for 20 or 30.72 Msps".into(),
            );
        }
        self.tune(self.center)?;
        // SAFETY: a plain call
        unsafe { (a.set_lpf_bw)(d, false, 0, (self.rate * 0.95).max(1.5e6)) };
        self.apply_gain()?;
        if self.calibrate {
            self.run_calibration();
        }
        self.start_stream()
    }

    /// DC offset and I/Q balance (takes a moment); a failure keeps the old one.
    fn run_calibration(&mut self) {
        // SAFETY: a plain call on the open radio, with the stream stopped
        if unsafe { (self.api.calibrate)(self.dev, false, 0, (self.rate * 0.9).max(2.5e6), 0) } != 0 {
            log::warn!("{}: calibration failed{}", self.board.model, self.api.text());
        }
        self.cal_lo = self.center;
    }

    fn start_stream(&mut self) -> Result<()> {
        let st = &mut *self.stream;
        *st = ffi::Stream {
            channel: 0,
            is_tx: false,
            fifo_size: board::fifo_size(self.rate),
            throughput_vs_latency: 1.0,
            data_fmt: ffi::FMT_F32,
            link_fmt: if self.board.mini { ffi::LINK_I12 } else { ffi::LINK_DEFAULT },
            handle: 0,
        };
        // SAFETY: the stream struct lives in a Box until the source is dropped
        if unsafe { (self.api.setup_stream)(self.dev, st) } != 0 {
            return Err(self.fail("cannot set up the sample stream"));
        }
        // SAFETY: as above
        if unsafe { (self.api.start_stream)(st) } != 0 {
            unsafe { (self.api.destroy_stream)(self.dev, st) };
            return Err(self.fail("cannot start the sample stream"));
        }
        self.streaming = true;
        self.reader = Some(Reader::start(self.api, st, self.feed.clone(), self.rate)?);
        Ok(())
    }

    fn stop_reader(&mut self) {
        if let Some(mut r) = self.reader.take() {
            r.stop(&self.feed);
        }
    }

    /// LO (with the NCO below its range), input, recalibration.
    fn tune(&mut self, f: Hz) -> Result<()> {
        let (a, d) = (self.api, self.dev);
        let nco = a.set_nco_frequency.zip(a.set_nco_index);
        let plan = if nco.is_some() { board::hf_plan(f, self.lo_range.0, self.rate) } else { board::hf_plan(f, 0.0, self.rate) };
        if let Some((set_f, set_i)) = nco
            && (plan.nco || self.nco_on)
        {
            let mut table = [0.0f64; ffi::NCO_VALUES];
            table[0] = plan.nco_hz;
            // SAFETY: the table holds NCO_VALUES entries
            let bad = unsafe { set_f(d, false, 0, table.as_ptr(), 0.0) != 0 || set_i(d, false, 0, 0, false) != 0 };
            if bad {
                log::warn!("{}: the NCO refused {:.0} Hz{}", self.board.model, plan.nco_hz, a.text());
            }
            self.nco_on = plan.nco;
        }
        let lo = board::ppm_corrected(plan.lo_hz, self.ppm);
        // SAFETY: a plain call
        if unsafe { (a.set_lo_frequency)(d, false, 0, lo) } != 0 {
            let range = if self.lo_range.1 > 0.0 {
                format!(" (range {:.1}-{:.1} MHz)", self.lo_range.0 / 1e6, self.lo_range.1 / 1e6)
            } else {
                String::new()
            };
            return Err(self.fail(&format!("the library refused {:.6} MHz{range}", f / 1e6)));
        }
        self.center = f;
        self.notes.retain(|n| !n.contains("NCO"));
        if plan.nco {
            self.notes.push(format!(
                "{:.3} MHz is below the radio's tuner: the LO is at {:.3} MHz and the NCO shifts the signal down (HF mode, untested)",
                f / 1e6,
                plan.lo_hz / 1e6
            ));
        }
        self.select_antenna(f);
        if self.calibrate && self.streaming && board::recal_needed(f, self.cal_lo, board::crossover(&self.board), self.scan) {
            log::info!("{}: recalibrating after the retune to {:.3} MHz", self.board.model, f / 1e6);
            self.stop_reader();
            // SAFETY: plain calls; the reader is stopped
            unsafe { (a.stop_stream)(&mut *self.stream) };
            self.run_calibration();
            unsafe { (a.start_stream)(&mut *self.stream) };
            self.reader = Some(Reader::start(a, &mut *self.stream, self.feed.clone(), self.rate)?);
        }
        Ok(())
    }

    fn antennas(&self) -> Vec<String> {
        let mut raw = vec![0 as c_char; ffi::MAX_NAMES * ffi::NAME_LEN_MAX];
        // SAFETY: room for MAX_NAMES names of the larger size
        let n = unsafe { (self.api.get_antenna_list)(self.dev, false, 0, raw.as_mut_ptr()) };
        if n <= 0 {
            return Vec::new();
        }
        api::names(&raw, n as usize, self.api.ng)
    }

    fn select_antenna(&mut self, hz: f64) {
        let list = self.antennas();
        let pick = match list.iter().position(|n| !self.port.is_empty() && *n == self.port) {
            Some(i) => Some(i),
            None => {
                if !self.port.is_empty() {
                    log::warn!("{}: no input {} (has {:?}), choosing by frequency", self.board.model, self.port, list);
                }
                board::auto_antenna(&self.board, hz, &list)
            }
        };
        if let Some(i) = pick {
            // SAFETY: a plain call
            unsafe { (self.api.set_antenna)(self.dev, false, 0, i) };
        }
    }
}

mod controls;
