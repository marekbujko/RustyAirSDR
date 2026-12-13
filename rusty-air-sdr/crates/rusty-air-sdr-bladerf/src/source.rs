// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! One bladeRF as a source: open it through libbladeRF, load its FPGA when
//! it has none, set it up, and read samples on a thread of its own with the
//! library's synchronous interface. Receive only: no transmit channel is
//! ever enabled, and no expansion board but the XB-200 transverter is
//! attached (never the XB-300 amplifier).

use super::api::{self, Api, Dev};
use super::{Options, fpga};
use rusty_air_sdr_core::{Complex32, Error, Hz, Result, Source, SourceControls};
use rusty_air_sdr_source::SampleQueue;
use std::ffi::{CString, c_int};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Samples per synchronous read.
const BLOCK: usize = 16384;
/// How long `drop` waits for the reader before it gives up on the radio.
const JOIN_WAIT: Duration = Duration::from_secs(3);

/// The open device handle, shared by the reader thread and the controls.
#[derive(Clone, Copy)]
struct Handle(Dev);
// SAFETY: libbladeRF locks each device itself, so control calls may come
// from one thread while another reads samples.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

/// What the reader thread and `read` share.
struct Shared {
    queue: SampleQueue,
    stop: AtomicBool,
    down: Mutex<Option<String>>,
}

impl Shared {
    fn fail(&self, why: String) {
        let mut d = self.down.lock().unwrap_or_else(|e| e.into_inner());
        if d.is_none() {
            log::warn!("bladeRF: {why}");
            *d = Some(why);
        }
    }
    fn down(&self) -> Option<String> {
        self.down.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// A bladeRF as a source.
pub struct BladeRfSource {
    api: &'static Api,
    dev: Handle,
    ch: c_int,
    name: String,
    is2: bool,
    rate: f64,
    center: Hz,
    ppm: f64,
    gain: Option<f32>,
    gain_range: (f64, f64),
    freq_range: Option<(f64, f64)>,
    bias: bool,
    notes: Vec<String>,
    shared: Arc<Shared>,
    reader: Option<(JoinHandle<()>, mpsc::Receiver<()>)>,
}

impl BladeRfSource {
    pub fn open(o: &Options, rate: f64) -> Result<BladeRfSource> {
        let Some(api) = api::api() else {
            return Err(Error::Unsupported(super::install_note("A bladeRF")));
        };
        let id = if o.serial.is_empty() {
            None
        } else {
            CString::new(format!("*:serial={}", o.serial)).ok()
        };
        let mut dev: Dev = std::ptr::null_mut();
        // SAFETY: the library fills dev with an open handle on success
        let r = unsafe {
            (api.open)(
                &mut dev,
                id.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            )
        };
        if r != 0 || dev.is_null() {
            let mut e = format!("bladeRF: cannot open the radio: {}", api.err(r));
            if cfg!(windows) && matches!(r, -5 | -7 | -8 | -17) {
                e.push_str(
                    ". Install Nuand's Windows package, which sets up the bladeRF's USB driver",
                );
            } else if matches!(r, -17) {
                e.push_str(". Install the bladeRF udev rules (package libbladerf-udev or bladerf), then replug the radio");
            }
            return Err(Error::Device(e));
        }
        let board = api.board(dev);
        let mut s = BladeRfSource {
            api,
            dev: Handle(dev),
            ch: api::channel_rx(o.port),
            name: if board.contains("bladerf2") {
                format!("bladeRF 2.0 RX{}", o.port.min(1) + 1)
            } else {
                "bladeRF".into()
            },
            is2: board.contains("bladerf2"),
            rate: 0.0,
            center: 0.0,
            ppm: o.ppm,
            gain: o.gain_db.map(|g| g as f32),
            gain_range: (-15.0, 60.0),
            freq_range: None,
            bias: false,
            notes: Vec::new(),
            shared: Arc::new(Shared {
                queue: SampleQueue::new(1 << 22),
                stop: AtomicBool::new(false),
                down: Mutex::new(None),
            }),
            reader: None,
        };
        // from here on, drop closes the radio whatever fails
        fpga::ensure(api, dev, o.fpga.as_deref())?;
        if o.xb200 {
            s.attach_xb200()?;
        }
        s.setup(o, rate)?;
        s.start_reader();
        Ok(s)
    }

    fn attach_xb200(&mut self) -> Result<()> {
        if self.is2 {
            return Err(Error::Device(
                "bladeRF 2.0 has no XB-200 transverter port".into(),
            ));
        }
        let Some(f) = self.api.expansion_attach else {
            return Err(Error::Device(
                "this libbladeRF cannot attach the XB-200".into(),
            ));
        };
        // SAFETY: dev is open
        let r = unsafe { f(self.dev.0, api::XB_200) };
        if r != 0 {
            return Err(Error::Device(format!(
                "bladeRF: the XB-200 transverter did not attach: {}",
                self.api.err(r)
            )));
        }
        Ok(())
    }

    fn setup(&mut self, o: &Options, rate: f64) -> Result<()> {
        let (a, d, ch) = (self.api, self.dev.0, self.ch);
        self.freq_range = a.range(a.get_frequency_range, d, ch);
        if o.xb200 {
            self.freq_range = self.freq_range.map(|(lo, hi)| (lo.min(60e3), hi));
        }
        if let Some(g) = a.range(Some(a.get_gain_range), d, ch) {
            self.gain_range = g;
        }
        // a rate outside the board's range is refused (bladeRF 1: 80 kHz -
        // 40 MHz, 2.0: 520834 Hz - 61.44 MHz)
        let (rmin, rmax) = a
            .range(a.get_sample_rate_range, d, ch)
            .unwrap_or(if self.is2 {
                (520_834.0, 61.44e6)
            } else {
                (80e3, 40e6)
            });
        let want = o.rate.unwrap_or(if rate > 0.0 { rate } else { 2.4e6 });
        let ask = want.clamp(rmin.ceil(), rmax.floor()).round() as u32;
        let mut actual = 0u32;
        // SAFETY: dev is open
        let r = unsafe { (a.set_sample_rate)(d, ch, ask, &mut actual) };
        if r != 0 {
            return Err(Error::Device(format!(
                "bladeRF: the sample rate {ask} was refused: {}",
                a.err(r)
            )));
        }
        self.rate = f64::from(if actual > 0 { actual } else { ask });
        if (self.rate - want).abs() > 1.0 {
            self.notes.push(format!(
                "bladeRF runs at {:.3} MS/s, not the {:.3} MS/s asked for",
                self.rate / 1e6,
                want / 1e6
            ));
        }
        let mut bw = 0u32;
        // SAFETY: dev is open; a refused filter width is not fatal
        unsafe { (a.set_bandwidth)(d, ch, (self.rate * 0.95).max(0.2e6) as u32, &mut bw) };
        // 16 buffers of 16384 samples, 8 USB transfers in flight
        // SAFETY: dev is open
        let r = unsafe {
            (a.sync_config)(
                d,
                api::RX_X1,
                api::FORMAT_SC16_Q11,
                16,
                BLOCK as u32,
                8,
                3500,
            )
        };
        if r != 0 {
            return Err(Error::Device(format!(
                "bladeRF: cannot set up the sample stream: {}",
                a.err(r)
            )));
        }
        // SAFETY: dev is open; ch is a receive channel
        let r = unsafe { (a.enable_module)(d, ch, true) };
        if r != 0 {
            return Err(Error::Device(format!(
                "bladeRF: cannot enable the receiver: {}",
                a.err(r)
            )));
        }
        // the engine tunes right after; until then a frequency the board has
        // (inside its range: a frequency it refuses is the engine's tune to
        // report, not a reason to fail the start)
        let first = o.center.unwrap_or(100e6);
        let first = self
            .freq_range
            .map_or(first, |(lo, hi)| first.clamp(lo, hi));
        self.set_center_frequency(first)?;
        self.apply_gain(o.gain_mode)?;
        if o.bias {
            self.set_bias_tee(true)?;
        }
        Ok(())
    }

    /// Manual gain (the slider) or one of the board's own AGCs.
    fn apply_gain(&mut self, mode: Option<c_int>) -> Result<()> {
        let (a, d, ch) = (self.api, self.dev.0, self.ch);
        let mode = match self.gain {
            Some(_) => mode.unwrap_or(api::GAIN_MGC),
            None => mode
                .filter(|&m| m != api::GAIN_MGC)
                .unwrap_or(api::GAIN_DEFAULT),
        };
        // SAFETY: dev is open
        let r = unsafe { (a.set_gain_mode)(d, ch, mode) };
        if r != 0 && mode != api::GAIN_MGC {
            log::warn!("bladeRF: the radio's AGC is not available: {}", a.err(r));
        }
        if let (Some(g), api::GAIN_MGC) = (self.gain, mode) {
            let (lo, hi) = self.gain_range;
            let db = f64::from(g).clamp(lo, hi).round() as c_int;
            // SAFETY: dev is open
            let r = unsafe { (a.set_gain)(d, ch, db) };
            if r != 0 {
                return Err(Error::Device(format!(
                    "bladeRF: the gain {db} dB was refused: {}",
                    a.err(r)
                )));
            }
        }
        Ok(())
    }

    fn start_reader(&mut self) {
        let (a, dev, sh) = (self.api, self.dev, Arc::clone(&self.shared));
        let (tx, rx) = mpsc::channel();
        let spawn = std::thread::Builder::new()
            .name("bladeRF reader".into())
            .spawn(move || {
                read_loop(a, dev, &sh);
                let _ = tx.send(());
            });
        match spawn {
            Ok(h) => self.reader = Some((h, rx)),
            Err(e) => self
                .shared
                .fail(format!("cannot start the reader thread: {e}")),
        }
    }
}

fn read_loop(a: &Api, dev: Handle, sh: &Shared) {
    let mut raw = vec![0i16; BLOCK * 2];
    let mut out = vec![Complex32::default(); BLOCK];
    let mut failures = 0;
    while !sh.stop.load(Ordering::Relaxed) {
        // SAFETY: raw holds BLOCK SC16 samples; dev stays open until this
        // thread has ended (drop waits for it, and leaks the handle if not)
        let r = unsafe {
            (a.sync_rx)(
                dev.0,
                raw.as_mut_ptr().cast(),
                BLOCK as u32,
                std::ptr::null_mut(),
                500,
            )
        };
        if r == 0 {
            const K: f32 = 1.0 / 2048.0;
            for (o, p) in out.iter_mut().zip(raw.chunks_exact(2)) {
                *o = Complex32::new(f32::from(p[0]) * K, f32::from(p[1]) * K);
            }
            sh.queue.push(&out);
            failures = 0;
        } else {
            failures += 1;
            if failures > 20 {
                sh.fail(format!("the sample stream stopped: {}", a.err(r)));
                return;
            }
            if r != api::ERR_TIMEOUT {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

impl Drop for BladeRfSource {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some((h, done)) = self.reader.take() {
            if done.recv_timeout(JOIN_WAIT).is_err() {
                // the reader is stuck in the library on a hung radio: leave
                // the handle open rather than close it under the reader
                log::error!(
                    "bladeRF: the radio does not answer; it is left open until the program ends (replug it)"
                );
                return;
            }
            let _ = h.join();
        }
        let (a, d) = (self.api, self.dev.0);
        // SAFETY: dev is open and no other thread uses it now
        unsafe {
            if self.bias
                && let Some(f) = a.set_bias_tee
            {
                f(d, self.ch, false); // antenna power never stays on
            }
            (a.enable_module)(d, self.ch, false);
            (a.close)(d);
        }
    }
}

impl Source for BladeRfSource {
    fn sample_rate(&self) -> f64 {
        self.rate
    }

    fn center_frequency(&self) -> Hz {
        self.center
    }

    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        let f = f.max(0.0);
        // libbladeRF corrects the clock only with its trim DAC: a ppm
        // correction is taken out of the frequency asked for
        let hz = if self.ppm == 0.0 {
            f
        } else {
            f / (1.0 + self.ppm * 1e-6)
        };
        // SAFETY: dev is open
        let r = unsafe { (self.api.set_frequency)(self.dev.0, self.ch, hz.round() as u64) };
        if r != 0 {
            let range = self
                .freq_range
                .map(|(lo, hi)| format!(" (range {:.3}-{:.0} MHz)", lo / 1e6, hi / 1e6))
                .unwrap_or_default();
            return Err(Error::Device(format!(
                "bladeRF: the library refused {:.6} MHz{range}: {}",
                f / 1e6,
                self.api.err(r)
            )));
        }
        self.center = f;
        Ok(f)
    }

    fn set_gain(&mut self, db: Option<f32>) -> Result<()> {
        self.gain = db;
        self.apply_gain(None)
    }

    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        let n = self.shared.queue.pop_into(out);
        if n == 0
            && let Some(why) = self.shared.down()
        {
            return Err(Error::Device(format!("{}: {why}", self.name)));
        }
        Ok(n)
    }

    fn is_realtime(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        let g = self
            .gain
            .map_or("radio AGC".to_owned(), |g| format!("gain {g:.0} dB"));
        let base = format!("{} ({:.3} MS/s, {g})", self.name, self.rate / 1e6);
        match self.shared.down() {
            None => base,
            Some(w) => format!("{base}, stopped: {w}"),
        }
    }

    fn controls(&self) -> SourceControls {
        SourceControls {
            bias_tee: self.is2 && self.api.set_bias_tee.is_some(),
            ppm: true,
            ..Default::default()
        }
    }

    /// The bladeRF 2.0's one antenna-power switch (it powers RX1 and RX2).
    fn set_bias_tee(&mut self, on: bool) -> Result<()> {
        let Some(f) = self.api.set_bias_tee.filter(|_| self.is2) else {
            return Err(Error::Unsupported("antenna power on this bladeRF".into()));
        };
        // SAFETY: dev is open
        let r = unsafe { f(self.dev.0, self.ch, on) };
        if r != 0 {
            return Err(Error::Device(format!(
                "bladeRF: antenna power refused: {}",
                self.api.err(r)
            )));
        }
        self.bias = on;
        Ok(())
    }

    fn set_ppm(&mut self, ppm: f64) -> Result<()> {
        self.ppm = ppm;
        self.set_center_frequency(self.center).map(|_| ())
    }

    fn notes(&self) -> Vec<String> {
        let mut v = self.notes.clone();
        if let Some((lo, hi)) = self.freq_range
            && (self.center < lo || self.center > hi)
        {
            v.push(format!(
                "this bladeRF is specified for {:.3} to {:.0} MHz; the signal may be weak or absent",
                lo / 1e6,
                hi / 1e6
            ));
        }
        v
    }
}
