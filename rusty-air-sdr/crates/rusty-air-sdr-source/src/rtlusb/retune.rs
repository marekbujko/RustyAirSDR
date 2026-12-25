// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tuning of the dongle, also on a thread of its own while `read` goes on.
//!
//! A tune is about 25 control transfers (95 ms on an RTL-SDR Blog V4), and the dongle streams all the time. An
//! R820T / R828D stays on the old frequency until the driver writes its PLL, after more than half of them: the samples
//! until then are good ones of the old frequency. The driver tells when it moves (`UsbTransfer::frequency_moves`) and the
//! [`Gate`] shuts: what comes then goes away, until the tune ends and the transfer that was filled at that time is
//! gone too. `read` thus never gives a sample that is not of `center_frequency`.

use super::*;
use std::sync::atomic::AtomicU32;

/// Holds the samples of a tune back from the queue.
#[derive(Default)]
pub(crate) struct Gate {
    /// A tune runs on its thread: the gate shuts when the frequency moves.
    armed: AtomicBool,
    shut: AtomicBool,
    /// Blocks to leave out after the tune.
    skip: AtomicU32,
}

impl Gate {
    pub fn frequency_moves(&self) {
        if self.armed.load(Ordering::SeqCst) {
            self.shut.store(true, Ordering::SeqCst);
        }
    }

    /// True when the block that came now may go to the queue (the reader thread asks once for each).
    pub fn lets_in(&self) -> bool {
        !self.shut.load(Ordering::SeqCst)
            && self.skip.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_err()
    }

    fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    fn open(&self) {
        self.armed.store(false, Ordering::SeqCst);
        self.skip.store(1, Ordering::SeqCst);
        self.shut.store(false, Ordering::SeqCst);
    }
}

/// A tune on its own thread.
pub(super) struct Tune {
    thread: Option<JoinHandle<Result<u32>>>,
    /// How it ended, until `poll_tune` tells it.
    end: Option<Result<Hz>>,
    /// What `gain_stages` and `notes` say meanwhile: the thread has the locks.
    pub stages: Vec<rusty_air_sdr_core::GainStage>,
    pub notes: Vec<String>,
}

/// Tunes to `hz` and waits; the frequency in use.
pub(super) fn set_frequency(sh: &Shared, hz: u32) -> Result<u32> {
    let mut radio = lock(&sh.radio);
    let mut dev = lock(&sh.dev);
    let Some(d) = dev.as_mut() else {
        return Err(Error::Device(format!("{}: closed", sh.name)));
    };
    apply_radio(d, &mut radio, sh.tuner, f64::from(hz))?;
    tune(d, &mut radio, hz)?;
    Ok(d.get_center_freq())
}

impl RtlUsbSource {
    /// `Source::start_tune`.
    pub(super) fn begin_tune(&mut self, f: Hz) -> Result<Option<Hz>> {
        self.end_tune();
        self.tune = None;
        let (stages, notes) = (self.gain_stages(), self.notes());
        self.shared.gate.arm();
        let (sh, hz) = (Arc::clone(&self.shared), freq_u32(f));
        match std::thread::Builder::new().name("rusty-air-sdr-rtltune".into()).spawn(move || set_frequency(&sh, hz)) {
            Ok(t) => {
                self.tune = Some(Tune { thread: Some(t), end: None, stages, notes });
                Ok(None)
            }
            Err(e) => {
                log::warn!("{}: no thread for the tune: {e}", self.shared.name);
                self.shared.gate.open();
                self.set_center_frequency(f).map(Some)
            }
        }
    }

    /// `Source::poll_tune`.
    pub(super) fn take_tune(&mut self) -> Option<Result<Hz>> {
        if self.tune.as_ref()?.thread.as_ref().is_some_and(|t| !t.is_finished()) {
            return None;
        }
        self.end_tune();
        self.tune.take()?.end
    }

    /// Waits for the tune that runs, and gives the samples from now on its frequency.
    pub(super) fn end_tune(&mut self) {
        let Some(t) = self.tune.as_mut() else { return };
        let Some(thread) = t.thread.take() else { return };
        let r = thread.join().unwrap_or_else(|_| Err(Error::Device(format!("{}: the tune stopped", self.shared.name))));
        if let Ok(used) = r {
            lock(&self.shared.settings).freq = used;
            // what waits is of the old frequency
            self.shared.queue.clear();
        }
        self.shared.gate.open();
        t.end = Some(r.map(f64::from));
    }
}

/// Direct sampling, offset tuning and the RTL AGC for frequency `f` (port
/// of the C++ `RtlSource::configure`). Only what changed is written.
pub(super) fn apply_radio(d: &mut Dev, r: &mut RtlRadio, tuner: Tuner, f: f64) -> Result<()> {
    if r.settings.treat_as_v4
        && tuner == Tuner::R828D
        && !d.check_dongle_model("RTLSDRBlog", "Blog V4")
    {
        v4_model(d, "RTL-SDR", true, None);
    }
    let m = model::effective_model(r.base, tuner, &r.settings);
    let ds = model::direct_mode(m, tuner, r.settings.direct_sampling, f);
    if ds != r.ds {
        retry_once(d, "direct sampling", |d| d.set_direct_sampling(ds))?;
        log::info!(
            "RTL-SDR: direct sampling {} at {:.3} MHz",
            ["off", "on (I input)", "on (Q input)"][ds.clamp(0, 2) as usize],
            f / 1e6
        );
        r.ds = ds;
        if ds != 0 {
            r.offset = false; // refused while direct sampling is on
        }
    }
    let want_offset = r.settings.offset_tuning && model::offset_capable(tuner) && ds == 0;
    if want_offset != r.offset {
        retry_once(d, "offset tuning", |d| d.set_offset_tuning(want_offset))?;
        r.offset = want_offset;
    }
    if r.settings.rtl_agc != r.agc {
        let on = r.settings.rtl_agc;
        retry_once(d, "RTL AGC", |d| d.set_agc_mode(on))?;
        r.agc = on;
    }
    r.notes = model::notes(tuner, m, ds, f);
    Ok(())
}

/// Tunes. A tuner whose PLL does not lock is tried once more; when it still
/// does not, the user is told (the driver reports success).
pub(super) fn tune(d: &mut Dev, r: &mut RtlRadio, hz: u32) -> Result<()> {
    retry_once(d, "tune", |d| d.set_center_freq(hz))?;
    if r.ds == 0 && !d.tuner_locked() {
        retry_once(d, "tune", |d| d.set_center_freq(hz))?;
        if !d.tuner_locked() {
            let mhz = f64::from(hz) / 1e6;
            log::warn!("RTL-SDR: the tuner does not lock at {mhz:.3} MHz");
            r.notes.push(format!("The tuner does not lock at {mhz:.3} MHz: what is shown is not this frequency."));
        }
    }
    Ok(())
}
