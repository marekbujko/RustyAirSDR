// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Signal Hound USB real-time spectrum analysers as receivers: BB60A /
//! BB60C / BB60D (`bb_api`), SP145 (`sp_api`), SM200A / SM200B / SM435B on
//! USB (`sm_api`), loaded at run time (Spike or Signal Hound's SDK installs
//! them). Port of the receive part of
//! `legacy/core/src/source/source_signalhound.cpp`; the function list is
//! written out from the SDK's API manuals, as in `signalhound_api_min.h`.
//! The VSG signal generators are not driven: receive only.
//!
//! Rates: the base rate (BB60 40 MS/s, SP145 61.44 MS/s, SM200 50 MS/s)
//! divided by a power of two. The gain sets the reference level (0 dB =
//! +20 dBm, each dB more is 1 dB lower), on the device's 5 dB grid; a
//! signal at the reference level is 1.0. A retune aborts the stream, sets
//! the values and starts it again.
//!
//! Arguments: `serial=`, `clock=external` (10 MHz in), `presel=off`,
//! `ppm=`, `rate=`, `freq=`, `gain=`.

mod api;

use crate::feed::Feed;
use api::*;
pub use api::{Family, INSTALL_HINT, Options, device_ref, list};
use rusty_air_sdr_core::{Complex32, Error, Hz, Result, Source, SourceControls};
use std::ffi::c_int;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

struct Shared {
    feed: Feed,
    stop: AtomicBool,
    streaming: AtomicBool,
    /// sqrt(mW) to 1.0 at the reference level (f32 bits).
    scale: AtomicU32,
}

pub struct SignalHoundSource {
    api: &'static Api,
    handle: c_int,
    model: &'static str,
    o: Options,
    step: u32,
    rate: f64,
    center: Hz,
    gain_db: f64,
    sh: Arc<Shared>,
    reader: Option<(JoinHandle<()>, std::sync::mpsc::Receiver<()>)>,
}

impl SignalHoundSource {
    pub fn open(fam: Family, o: &Options, rate: f64) -> Result<SignalHoundSource> {
        let Some(a) = api(fam) else {
            return Err(Error::Unsupported(crate::load::problem(fam.stem(), api::env(fam), &lib_names(fam.stem()), INSTALL_HINT)));
        };
        let devs = a.devices();
        let Some(&(serial, model)) = devs.iter().find(|d| o.serial.is_none_or(|s| s == d.0)) else {
            return Err(Error::Device("Signal Hound: the device is not connected (or in use by Spike)".into()));
        };
        let mut h: c_int = -1;
        let s = {
            let _g = a.lock();
            // SAFETY: plain call; h receives the handle
            unsafe { (a.open)(&mut h, serial) }
        };
        if s < 0 {
            return Err(Error::Device(format!(
                "Signal Hound {model} {serial}: the device did not open: {}. Is it in use by Spike or another program?",
                a.text(s)
            )));
        }
        let want = o.rate.unwrap_or(if rate > 0.0 { rate } else { 2.5e6 });
        let mut step = 0;
        while step + 1 < fam.steps() && fam.base_rate() / f64::from(1u32 << (step + 1)) >= want * 0.999 {
            step += 1;
        }
        let mut src = SignalHoundSource {
            api: a,
            handle: h,
            model,
            o: o.clone(),
            step,
            rate: fam.base_rate() / f64::from(1u32 << step),
            center: o.center.unwrap_or(100e6),
            gain_db: o.gain_db.unwrap_or(30.0).clamp(0.0, fam.gain_max()),
            sh: Arc::new(Shared {
                feed: Feed::new(format!("Signal Hound {model}")),
                stop: AtomicBool::new(false),
                streaming: AtomicBool::new(false),
                scale: AtomicU32::new(1.0f32.to_bits()),
            }),
            reader: None,
        };
        // from here on, drop closes the device whatever fails
        src.apply()?;
        src.start_reader();
        Ok(src)
    }

    /// Abort, set everything, start again.
    fn apply(&mut self) -> Result<()> {
        let (a, h) = (self.api, self.handle);
        let _g = a.lock();
        self.sh.streaming.store(false, Ordering::Relaxed);
        let fail = |what: &str, s: c_int| Error::Device(format!("Signal Hound {}: {what}: {}", self.model, a.text(s)));
        let wanted = REF_TOP_DBM - self.gain_db;
        let r = device_ref(wanted);
        let f = self.center.max(0.0) / (1.0 + self.o.ppm * 1e-6);
        let bw = a.fam.bandwidth(self.step);
        let dec = 1 << self.step;
        // SAFETY: plain calls on the open device, under the library's turn
        unsafe {
            (a.abort)(h);
            let s = match a.fam {
                Family::Bb => a.bb_gain_atten.map_or(0, |g| g(h, AUTO, AUTO)),
                _ => a.attenuator.map_or(0, |g| g(h, AUTO)),
            };
            let ref_ok = s >= 0 && (a.ref_level)(h, r) >= 0;
            let s = (a.centre)(h, f);
            if s < 0 {
                return Err(fail(&format!("the device refused {:.6} MHz", f / 1e6), s));
            }
            let s = match a.fam {
                Family::Bb => a.bb_configure_iq.map_or(-1, |g| g(h, dec, bw)),
                _ => a.decimation.map_or(-1, |g| g(h, dec)),
            };
            if s < 0 {
                return Err(fail("the rate was refused", s));
            }
            let s = (a.data_type)(h, DATA_32FC);
            if s < 0 {
                return Err(fail("the sample type was refused", s));
            }
            match a.fam {
                Family::Bb => {
                    // port 1 takes the 10 MHz in: only touched when asked for
                    if self.o.ext_ref
                        && let Some(io) = a.bb_io
                    {
                        io(h, if self.model == "BB60D" { 1 } else { 0x8 }, 0);
                    }
                }
                _ => {
                    if let Some(g) = a.reference {
                        g(h, c_int::from(self.o.ext_ref));
                    }
                    if let Some(g) = a.preselector {
                        g(h, c_int::from(self.o.presel));
                    }
                    if let Some(g) = a.sp_filter {
                        g(h, 1);
                    }
                    if let Some(g) = a.sp_bandwidth {
                        g(h, bw);
                    }
                    if let Some(g) = a.sm_bandwidth {
                        g(h, 1, bw);
                    }
                }
            }
            let s = match a.fam {
                Family::Bb => a.bb_initiate.map_or(-1, |g| g(h, 4, 0)),
                _ => a.configure.map_or(-1, |g| g(h, IQ_STREAMING)),
            };
            if s < 0 {
                return Err(fail("the IQ stream did not start", s));
            }
            let (mut sr, mut b) = (0.0, 0.0);
            if (a.params)(h, &mut sr, &mut b) >= 0 && sr > 0.0 {
                self.rate = sr;
            }
            if ref_ok {
                self.sh.scale.store((10f64.powf(-wanted / 20.0) as f32).to_bits(), Ordering::Relaxed);
            }
        }
        self.sh.streaming.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn start_reader(&mut self) {
        let (a, h, rate, sh) = (self.api, self.handle, self.rate, Arc::clone(&self.sh));
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("Signal Hound reader".into()).spawn(move || {
            read_loop(a, h, rate, &sh);
            let _ = tx.send(());
        });
        match spawned {
            Ok(j) => self.reader = Some((j, rx)),
            Err(e) => self.sh.feed.fail(format!("cannot start the reader thread: {e}")),
        }
    }
}

fn read_loop(a: &Api, h: c_int, rate: f64, sh: &Shared) {
    // one block is 20 ms at the starting rate (a later rate keeps it)
    let block = ((rate / 50.0) as c_int).clamp(256, 1 << 17);
    let mut buf = vec![0f32; 2 * block as usize];
    let mut out = Vec::new();
    let mut said = false;
    while !sh.stop.load(Ordering::Relaxed) {
        if !sh.streaming.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        let (s, lost) = {
            let _g = a.lock();
            let (mut lost, mut rem) = (0 as c_int, 0 as c_int);
            // SAFETY: buf holds `block` pairs; the device is open until
            // this thread has ended
            let s = unsafe {
                match a.fam {
                    Family::Bb => a.bb_get_iq.map_or(-1, |f| {
                        let (mut sec, mut ns) = (0, 0);
                        f(h, buf.as_mut_ptr(), block, std::ptr::null_mut(), 0, 0, &mut rem, &mut lost, &mut sec, &mut ns)
                    }),
                    _ => a.get_iq.map_or(-1, |f| {
                        let mut t: i64 = 0;
                        f(h, buf.as_mut_ptr(), block, std::ptr::null_mut(), 0, &mut t, 0, &mut lost, &mut rem)
                    }),
                }
            };
            (s, lost)
        };
        if s < 0 {
            sh.feed.fail(format!("the stream ended: {}", a.text(s)));
            return;
        }
        let k = f32::from_bits(sh.scale.load(Ordering::Relaxed));
        out.clear();
        out.extend(buf.chunks_exact(2).map(|p| {
            let c = Complex32::new(p[0] * k, p[1] * k);
            if c.re.is_finite() && c.im.is_finite() { c } else { Complex32::default() }
        }));
        sh.feed.push(&out);
        if lost != 0 && !said {
            said = true;
            log::warn!("Signal Hound: samples were lost: at this rate the USB port or the computer does not keep up");
        }
    }
}

impl Drop for SignalHoundSource {
    fn drop(&mut self) {
        self.sh.stop.store(true, Ordering::Relaxed);
        if let Some((j, done)) = self.reader.take() {
            if done.recv_timeout(Duration::from_secs(3)).is_err() {
                log::error!("Signal Hound: the device does not answer; replug it");
                return;
            }
            let _ = j.join();
        }
        let _g = self.api.lock();
        // SAFETY: the device is open and no other thread uses it now
        unsafe {
            (self.api.abort)(self.handle);
            (self.api.close)(self.handle);
        }
    }
}

impl Source for SignalHoundSource {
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
        self.apply()?;
        Ok(self.center)
    }

    /// The reference level. Automatic gain keeps it: these analysers are
    /// set by hand.
    fn set_gain(&mut self, db: Option<f32>) -> Result<()> {
        let Some(db) = db else {
            return Ok(());
        };
        let g = f64::from(db).clamp(0.0, self.api.fam.gain_max());
        if device_ref(REF_TOP_DBM - g) == device_ref(REF_TOP_DBM - self.gain_db) {
            // the same device setting: only the scale moves
            self.gain_db = g;
            self.sh.scale.store((10f64.powf(-(REF_TOP_DBM - g) / 20.0) as f32).to_bits(), Ordering::Relaxed);
            return Ok(());
        }
        self.gain_db = g;
        self.apply()
    }

    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        self.sh.feed.read(out)
    }

    fn is_realtime(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        self.sh
            .feed
            .describe(&format!("{:.6} MS/s, reference {:.0} dBm", self.rate / 1e6, device_ref(REF_TOP_DBM - self.gain_db)))
    }

    fn controls(&self) -> SourceControls {
        SourceControls { ppm: true, ..Default::default() }
    }

    fn set_ppm(&mut self, ppm: f64) -> Result<()> {
        self.o.ppm = ppm;
        self.apply()
    }

    fn sample_rates(&self) -> Vec<f64> {
        let f = self.api.fam;
        (0..f.steps()).map(|k| f.base_rate() / f64::from(1u32 << k)).collect()
    }

    fn notes(&self) -> Vec<String> {
        let (lo, hi) = self.api.fam.range(self.model);
        if self.center < lo || self.center > hi {
            vec![format!(
                "the {} is specified for {:.3} MHz to {:.1} GHz; the signal may be weak or absent",
                self.model,
                lo / 1e6,
                hi / 1e9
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
    fn reference_grid() {
        assert_eq!(device_ref(20.0), 20.0);
        assert_eq!(device_ref(-12.0), -10.0);
        assert_eq!(device_ref(-10.0), -10.0);
        assert_eq!(device_ref(40.0), 20.0);
    }

    #[test]
    fn bandwidths() {
        assert_eq!(Family::Bb.bandwidth(0), 27e6);
        assert_eq!(Family::Bb.bandwidth(99), 4e3);
        assert_eq!(Family::Sm.bandwidth(0), 41.5e6);
        assert_eq!(Family::Sp.bandwidth(2), 10e6);
    }
}
