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

mod api;

use crate::feed::Feed;
use api::*;
pub use api::{INSTALL_HINT, Options, list, max_hz, step_for};
use rusty_air_sdr_core::{Complex32, Error, Hz, Result, Source, SourceControls};
use std::ffi::c_int;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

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
            return Err(Error::Unsupported(crate::load::problem("RSA_API", api::ENV, &api::lib_names(), INSTALL_HINT)));
        };
        let mut c = conn();
        if c.streaming {
            return Err(Error::Device("Tektronix RSA: a device is already in use in this program (the RSA API has one at a time)".into()));
        }
        a.connect_to(&mut c, &o.serial)?;
        let serial = c.connected.clone();
        let model = c.known.iter().find(|k| k.1 == serial).map(|k| k.0.clone()).unwrap_or_default();
        let want = o.rate.unwrap_or(if rate > 0.0 { rate } else { 3.5e6 });
        let k = step_for(want);
        // SAFETY: plain calls on the connected device, under CONN
        let s = unsafe { (a.set_bw)(TOP_BW / f64::from(1u32 << k)) };
        if s != NO_ERROR && s != ERR_BW_RANGE {
            return Err(Error::Device(format!("Tektronix RSA: the bandwidth was refused: {}", a.text(s))));
        }
        let (mut bw, mut sr) = (0.0, 0.0);
        // SAFETY: as above
        if unsafe { (a.acq_params)(&mut bw, &mut sr) } != NO_ERROR || sr <= 0.0 {
            sr = TOP_RATE / f64::from(1u32 << k);
        }
        // SAFETY: as above; client output, float32 pairs
        let s = unsafe { (a.out_config)(0, 0) };
        if s != NO_ERROR {
            return Err(Error::Device(format!("Tektronix RSA: the output format was refused: {}", a.text(s))));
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
            return Err(Error::Device(format!("Tektronix RSA: the device refused {:.6} MHz: {}", f / 1e6, a.text(s))));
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
        let s = if s == NO_ERROR { unsafe { (a.stream_start)() } } else { s };
        if s != NO_ERROR {
            // SAFETY: as above; the connection is given up so the next open searches again
            unsafe {
                (a.stop)();
                (a.disconnect)();
            }
            c.connected.clear();
            return Err(Error::Device(format!("Tektronix RSA: the device did not start: {}", a.text(s))));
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
        let spawned = std::thread::Builder::new().name("RSA reader".into()).spawn(move || {
            read_loop(a, &sh);
            let _ = tx.send(());
        });
        match spawned {
            Ok(h) => self.reader = Some((h, rx)),
            Err(e) => self.sh.feed.fail(format!("cannot start the reader thread: {e}")),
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
        let mut info = IqInfo { timestamp: 0, trigger_count: 0, trigger_indices: std::ptr::null_mut(), scale_factor: 0.0, acq_status: 0 };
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
            if c.re.is_finite() && c.im.is_finite() { c } else { Complex32::default() }
        }));
        sh.feed.push(&out);
        let lost = info.acq_status & STATUS_LOST;
        if lost & !said != 0 {
            said |= lost;
            log::warn!("Tektronix RSA: samples were lost: at this rate the USB port or the computer does not keep up");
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
        self.sh
            .feed
            .describe(&format!("{}, {:.6} MS/s, reference {:.0} dBm", self.serial, self.rate / 1e6, REF_TOP_DBM - self.gain_db))
    }

    fn controls(&self) -> SourceControls {
        SourceControls { ppm: true, amp: self.api.set_preamp.is_some(), ..Default::default() }
    }

    /// The preamp of the RSA500A / RSA600A: only the user's switch.
    fn set_amp(&mut self, on: bool) -> Result<()> {
        let Some(f) = self.api.set_preamp else {
            return Err(Error::Unsupported("this RSA API has no preamp switch".into()));
        };
        let _c = conn();
        // SAFETY: plain call
        let s = unsafe { f(on) };
        if s != NO_ERROR {
            return Err(Error::Device(format!("Tektronix RSA: preamp refused: {}", self.api.text(s))));
        }
        self.preamp = on;
        Ok(())
    }

    fn set_ppm(&mut self, ppm: f64) -> Result<()> {
        self.ppm = ppm;
        self.retune()
    }

    fn sample_rates(&self) -> Vec<f64> {
        (0..RATE_STEPS).map(|k| TOP_RATE / f64::from(1u32 << k)).collect()
    }

    fn notes(&self) -> Vec<String> {
        if self.center < 9e3 || self.center > self.model_max {
            vec![format!("this analyser is specified for 9 kHz to {:.1} GHz; the signal may be weak or absent", self.model_max / 1e9)]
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
