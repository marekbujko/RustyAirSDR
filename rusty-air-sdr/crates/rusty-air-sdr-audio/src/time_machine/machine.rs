// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::save::save;
use super::*;
use crate::wav::nth_path;

impl Data {
    fn new(format: IqFormat, cap: usize) -> Data {
        match format {
            IqFormat::Cs8 => Data::Bits8((0..cap).map(|_| AtomicU16::new(0)).collect()),
            _ => Data::Bits16((0..cap).map(|_| AtomicU32::new(0)).collect()),
        }
    }
}

impl Ring {
    fn cap(&self) -> u64 {
        match &self.data {
            Data::Bits8(d) => d.len() as u64,
            Data::Bits16(d) => d.len() as u64,
        }
    }
    pub(super) fn format(&self) -> IqFormat {
        match &self.data {
            Data::Bits8(_) => IqFormat::Cs8,
            Data::Bits16(_) => IqFormat::CI16,
        }
    }
    /// The entry of [`Ring::lost`] for the sample at `pos`.
    pub(super) fn part(&self, pos: u64) -> &AtomicU32 {
        &self.lost[(pos / PART % self.lost.len() as u64) as usize]
    }
    fn put(&self, pos: u64, i: f32, q: f32) {
        let zero = match &self.data {
            Data::Bits8(d) => {
                let v = u16::from(q8(i) as u8) | (u16::from(q8(q) as u8) << 8);
                d[(pos % d.len() as u64) as usize].store(v, Ordering::Relaxed);
                v == 0
            }
            Data::Bits16(d) => {
                let v = u32::from(q16(i) as u16) | (u32::from(q16(q) as u16) << 16);
                d[(pos % d.len() as u64) as usize].store(v, Ordering::Relaxed);
                v == 0
            }
        };
        if pos.is_multiple_of(PART) {
            self.part(pos).store(0, Ordering::Relaxed);
        }
        if zero && i.abs().max(q.abs()) > 0.0 {
            // only the tap writes here
            let p = self.part(pos);
            p.store(p.load(Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
    }
    /// Appends the bytes of the sample at `pos`, as they go to the file.
    pub(super) fn get(&self, pos: u64, out: &mut Vec<u8>) {
        match &self.data {
            Data::Bits8(d) => out.extend_from_slice(&d[(pos % d.len() as u64) as usize].load(Ordering::Relaxed).to_le_bytes()),
            Data::Bits16(d) => out.extend_from_slice(&d[(pos % d.len() as u64) as usize].load(Ordering::Relaxed).to_le_bytes()),
        }
    }
    /// Samples before this position are overwritten, or can be at this moment.
    /// Call it after the samples are read, to know which of them are good.
    pub(super) fn oldest(&self) -> u64 {
        fence(Ordering::Acquire);
        self.filling.load(Ordering::Relaxed).saturating_sub(self.cap())
    }
    /// What comes from now on does not belong to a clip that is being saved.
    pub(super) fn end_clip(&self, why: Reason) {
        self.cut.fetch_min(why.at(self.head.load(Ordering::Acquire)), Ordering::AcqRel);
    }
    /// The time at which the sample at `pos` came.
    pub(super) fn time_of(&self, pos: u64) -> SystemTime {
        let head = self.head.load(Ordering::Acquire);
        let at = UNIX_EPOCH + Duration::from_millis(self.head_ms.load(Ordering::Relaxed));
        at - Duration::from_secs_f64(head.saturating_sub(pos) as f64 / self.rate)
    }
}

pub(super) fn q8(v: f32) -> i8 {
    if v.is_finite() {
        (v * 128.0).round().clamp(-128.0, 127.0) as i8
    } else {
        0
    }
}

pub(super) fn q16(v: f32) -> i16 {
    if v.is_finite() {
        (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16
    } else {
        0
    }
}

impl TimeMachineTap {
    fn refresh(&mut self) {
        let g = self.shared.generation.load(Ordering::Acquire);
        if g != self.generation {
            self.generation = g;
            self.ring = self
                .shared
                .ring
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            self.acc = Complex32::default();
            self.acc_n = 0;
        }
    }

    /// Adds a block of the radio's samples.
    pub fn push(&mut self, x: &[Complex32]) {
        self.refresh();
        let Some(r) = &self.ring else { return };
        let mut h = r.head.load(Ordering::Relaxed);
        r.filling.store(h + (x.len() as u64 + u64::from(self.acc_n)) / u64::from(r.decim), Ordering::Relaxed);
        fence(Ordering::Release);
        if r.decim == 1 {
            for s in x {
                r.put(h, s.re, s.im);
                h += 1;
            }
        } else {
            let inv = 1.0 / r.decim as f32;
            for s in x {
                let v = if s.re.is_finite() && s.im.is_finite() {
                    *s
                } else {
                    Complex32::default()
                };
                self.acc += v;
                self.acc_n += 1;
                if self.acc_n == r.decim {
                    r.put(h, self.acc.re * inv, self.acc.im * inv);
                    self.acc = Complex32::default();
                    self.acc_n = 0;
                    h += 1;
                }
            }
        }
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        r.head_ms.store(ms, Ordering::Relaxed);
        r.head.store(h, Ordering::Release);
    }

    /// What comes next does not follow the history: it goes, and a clip that is being saved ends here.
    pub(super) fn discard(&mut self, why: Reason) {
        self.acc = Complex32::default();
        self.acc_n = 0;
        if let Some(r) = &self.ring {
            r.base
                .store(r.head.load(Ordering::Acquire), Ordering::Release);
            r.end_clip(why);
        }
    }
}

impl Drop for TimeMachineTap {
    /// The engine ended: a clip does not wait for more samples.
    fn drop(&mut self) {
        if let Some(r) = &self.ring {
            r.end_clip(Reason::Stopped);
        }
    }
}

impl Tap for TimeMachineTap {
    fn name(&self) -> &str {
        "time machine"
    }
    fn wants(&self) -> TapMask {
        TapMask::IQ | TapMask::STATE
    }
    fn event(&mut self, ev: &TapEvent<'_>, _ctx: &mut TapCtx) {
        match ev {
            TapEvent::Iq { samples, tuning } => {
                if tuning.center != self.center || tuning.source_rate != self.rate {
                    self.refresh();
                    self.discard(Reason::Retuned);
                    self.center = tuning.center;
                    self.rate = tuning.source_rate;
                }
                self.push(samples);
            }
            TapEvent::Tuned(t) if t.center != self.center || t.source_rate != self.rate => {
                self.refresh();
                self.discard(Reason::Retuned);
                self.center = t.center;
                self.rate = t.source_rate;
            }
            // another run of the source: time is missing before it
            TapEvent::Started => {
                self.refresh();
                self.discard(Reason::Stopped);
            }
            // the history stays: a clip of it can still be saved
            TapEvent::Stopped => {
                self.refresh();
                if let Some(r) = &self.ring {
                    r.end_clip(Reason::Stopped);
                }
            }
            _ => {}
        }
    }
}

impl Default for TimeMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeMachine {
    pub fn new() -> TimeMachine {
        TimeMachine {
            shared: Arc::default(),
            worker: None,
            saving: Weak::new(),
        }
    }

    /// A tap for the engine.
    pub fn tap(&self) -> Box<dyn Tap> {
        Box::new(TimeMachineTap {
            shared: self.shared.clone(),
            generation: u64::MAX,
            ring: None,
            acc: Complex32::default(),
            acc_n: 0,
            center: f64::NAN,
            rate: f64::NAN,
        })
    }

    /// Makes the ring. `want_seconds` <= 0 (or no rate) switches it off and
    /// frees the ring. `decimate`: 1, 2, 4, 8 or 16. The window is cut to
    /// fit `budget_mb` (16..65536 MB). `bits`: [`rusty_air_sdr_core::SourceControls::bits`] of the radio; with 8 and
    /// no decimation (its mean has finer steps) the ring keeps 8 bits, else 16. Returns the window in seconds (0 when
    /// off). A clip that is being saved ends here and is kept: its thread
    /// writes what the old ring holds, and nothing waits for it.
    pub fn configure(
        &mut self,
        want_seconds: f64,
        radio_rate: f64,
        decimate: u32,
        budget_mb: u32,
        bits: u8,
    ) -> f64 {
        {
            let mut g = self.shared.ring.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(r) = g.take() {
                r.end_clip(Reason::Setting);
            }
            self.shared.generation.fetch_add(1, Ordering::AcqRel);
        }
        if !(want_seconds > 0.0 && radio_rate > 0.0 && radio_rate.is_finite()) {
            return 0.0;
        }
        let d = match decimate {
            0..=1 => 1,
            2..=3 => 2,
            4..=7 => 4,
            8..=15 => 8,
            _ => 16,
        };
        let rate = radio_rate / f64::from(d);
        let budget = f64::from(budget_mb.clamp(16, 64 * 1024)) * 1_048_576.0;
        let format = if bits == 8 && d == 1 { IqFormat::Cs8 } else { IqFormat::CI16 };
        let bps = format.bytes_per_sample() as f64;
        let want = want_seconds.min(24.0 * 3600.0) * rate * bps;
        let cap = (want.min(budget) / bps) as usize;
        if cap < 1024 {
            return 0.0;
        }
        let r = Arc::new(Ring {
            data: Data::new(format, cap),
            decim: d,
            rate,
            head: AtomicU64::new(0),
            filling: AtomicU64::new(0),
            head_ms: AtomicU64::new(0),
            base: AtomicU64::new(0),
            // one more than the ring can touch: the oldest part stays while a new one begins
            lost: (0..cap as u64 / PART + 2).map(|_| AtomicU32::new(0)).collect(),
            cut: AtomicU64::new(u64::MAX),
            cancel: AtomicBool::new(false),
            enough: AtomicBool::new(false),
        });
        self.shared
            .radio_rate
            .store(radio_rate.to_bits(), Ordering::Relaxed);
        *self.shared.ring.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        cap as f64 / rate
    }

    pub fn off(&mut self) {
        self.configure(0.0, 0.0, 1, 0, 0);
    }

    pub(super) fn ring(&self) -> Option<Arc<Ring>> {
        self.shared
            .ring
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn enabled(&self) -> bool {
        self.ring().is_some()
    }

    /// Forget the history (any thread). A clip that is being saved goes on.
    pub fn discard(&self) {
        if let Some(r) = self.ring() {
            r.base
                .store(r.head.load(Ordering::Acquire), Ordering::Release);
        }
    }

    /// Saves the last `pre` seconds and the next `post` seconds around now
    /// to `path` (a file of the format [`TimeMachineStats::format`]; a `.sigmf-meta` beside it when `sigmf`), or
    /// to `path` with a number when a clip has that name already (see
    /// [`TimeMachineStats::last_path`]). Returns at once.
    pub fn trigger(
        &mut self,
        path: &Path,
        pre: f64,
        post: f64,
        center: Hz,
        sigmf: bool,
    ) -> Result<(), String> {
        let r = self.ring().ok_or("the time machine is off")?;
        if self.shared.busy.load(Ordering::Acquire) {
            return Err("a rewind save is already running".into());
        }
        let pre = if pre.is_finite() { pre.max(0.0) } else { 0.0 };
        let post = if post.is_finite() { post.max(0.0) } else { 0.0 };
        // first: a retune from now on ends this clip. A swap, not a store: the tap moves `base` and then `cut`, so
        // either this sees the new `base`, or the cut comes after the swap and stays
        r.cut.swap(u64::MAX, Ordering::AcqRel);
        let head = r.head.load(Ordering::Acquire);
        let base = r.base.load(Ordering::Acquire);
        let oldest = base.max(head.saturating_sub(r.cap()));
        let start = oldest.max(head.saturating_sub((pre * r.rate) as u64));
        let end = head + (post * r.rate) as u64;
        if end <= start {
            return Err("nothing to save yet".into());
        }
        if (end - start) * r.format().bytes_per_sample() as u64 > MAX_FILE_BYTES {
            return Err("the file would be bigger than 4 GB: choose a shorter time".into());
        }
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("cannot create the folder: {e}"))?;
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        r.enough.store(false, Ordering::Relaxed);
        let sh = self.shared.clone();
        sh.busy.store(true, Ordering::Release);
        sh.save_pos.store(0, Ordering::Relaxed);
        sh.save_span.store(end - start, Ordering::Relaxed);
        sh.results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .error
            .clear();
        self.saving = Arc::downgrade(&r);
        // two clips in one second have the same name: both stay
        let taken = |p: &PathBuf| p.exists() || p.with_extension("sigmf-meta").exists();
        let path = (1..).map(|n| nth_path(path, n)).find(|p| !taken(p)).unwrap_or_else(|| path.to_path_buf());
        let th = std::thread::Builder::new()
            .name("rusty-air-sdr-tmsave".into())
            .spawn(move || save(sh, r, path, start, end, center, sigmf))
            .map_err(|e| {
                self.shared.busy.store(false, Ordering::Release);
                format!("cannot start the save thread: {e}")
            })?;
        self.worker = Some(th);
        Ok(())
    }

    /// A running save does not wait for the seconds after the trigger: it
    /// writes what is in memory and ends. Returns at once.
    pub fn finish(&self) {
        if let Some(r) = self.saving.upgrade() {
            r.enough.store(true, Ordering::Relaxed);
        }
    }

    /// [`Self::finish`], and waits at most until `end` for the file. False: it is not closed yet.
    pub fn finish_by(&mut self, end: Instant) -> bool {
        self.finish();
        crate::pause::join_by(&mut self.worker, end)
    }

    /// Waits for a running save to end (tests, shutdown).
    pub fn wait(&mut self) {
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }

    pub fn stats(&self) -> TimeMachineStats {
        let res = self
            .shared
            .results
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut s = TimeMachineStats {
            saves: res.saves,
            last_path: res.last_path.clone(),
            last_seconds: res.last_seconds,
            last_missing: res.last_missing,
            error: res.error.clone(),
            early: res.early,
            empty: res.empty,
            ..Default::default()
        };
        drop(res);
        // also after the ring of the clip is gone
        s.saving = self.shared.busy.load(Ordering::Acquire);
        let span = self.shared.save_span.load(Ordering::Relaxed);
        if s.saving && span > 0 {
            s.save_pct =
                100.0 * self.shared.save_pos.load(Ordering::Relaxed).min(span) as f64 / span as f64;
        }
        let Some(r) = self.ring() else { return s };
        let (head, base) = (
            r.head.load(Ordering::Acquire),
            r.base.load(Ordering::Acquire),
        );
        s.enabled = true;
        s.stored_rate = r.rate;
        s.radio_rate = f64::from_bits(self.shared.radio_rate.load(Ordering::Relaxed));
        s.window_seconds = r.cap() as f64 / r.rate;
        s.filled_seconds = head.saturating_sub(base).min(r.cap()) as f64 / r.rate;
        s.format = Some(r.format());
        s.bytes = r.cap() * r.format().bytes_per_sample() as u64;
        s
    }
}

impl Drop for TimeMachine {
    /// The clip that is being saved keeps what is in memory. A slow storage does not hold the app for long.
    fn drop(&mut self) {
        self.finish();
        self.off();
        let end = Instant::now() + LAST_CLIP;
        while self.shared.busy.load(Ordering::Acquire) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(r) = self.saving.upgrade() {
            r.cancel.store(true, Ordering::Relaxed);
        }
        self.wait();
    }
}
