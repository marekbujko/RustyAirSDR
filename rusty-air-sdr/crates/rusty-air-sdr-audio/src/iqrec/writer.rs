// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The writer thread of an IQ recording. The file must be good at each
//! moment, because the app can be ended from outside (Android does that): the
//! SigMF meta file is there from the first block, and the samples go to the
//! file at least once per second.

use super::*;
use std::time::Instant;

pub(super) struct Job {
    pub w: IqWriter,
    pub rx: Receiver<Blk>,
    pub shared: Arc<Shared>,
    pub stop: Arc<AtomicBool>,
    pub path: PathBuf,
    pub o: IqRecOptions,
    /// The start, for the meta file.
    pub when: String,
    pub clock: crate::pause::Clock,
}

impl Job {
    fn set(&self, f: impl FnOnce(&mut IqRecStats)) {
        f(&mut self.shared.stats.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn end(&self) {
        self.shared.active.store(false, Ordering::Release);
    }

    /// The samples go from the memory of the app to the file.
    fn save(&mut self) -> rusty_air_sdr_core::Result<()> {
        if crate::storage::LATE_ERRORS { self.w.sync() } else { self.w.flush() }
    }

    pub fn run(mut self) {
        let bps = self.o.format.bytes_per_sample() as u64;
        let mut info = SigmfInfo {
            format: Some(self.o.format),
            datetime: self.when.clone(),
            description: self.o.description.clone(),
            hw: self.o.hw.clone(),
            position: self.o.position,
            ..Default::default()
        };
        let mut error = String::new();
        let mut cap = false;
        // the first block goes to the file at once
        let mut flushed: Option<Instant> = None;
        let mut paused = 0.0;
        // a pause since the last block
        let mut resumed = false;
        loop {
            let stopping = self.stop.load(Ordering::Relaxed);
            let (got, pause) = crate::pause::recv(&self.rx, Duration::from_millis(20), self.clock);
            let over = !error.is_empty() || cap;
            if pause > 0.0 && info.rate > 0.0 && !over {
                paused += pause;
                resumed = true;
                self.set(|s| s.paused = paused);
            }
            if let Ok(b) = got {
                self.shared.queued.fetch_sub(std::mem::size_of_val(&b.samples[..]), Ordering::Relaxed);
                if over {
                    continue; // the recording has ended: empty the queue
                }
                let first = info.rate == 0.0;
                if first {
                    info.rate = b.rate;
                    info.center = b.center;
                } else if (b.rate - info.rate).abs() > 1e-6 * info.rate {
                    error = "the sample rate changed: the recording ends here".into();
                    self.end();
                    continue;
                }
                if std::mem::take(&mut resumed) {
                    info.resumed.push(Resumed { sample_start: self.w.samples_written(), datetime: Utc::now().iso(), center: b.center });
                }
                if self.o.sigmf && (first || info.resumed.last().is_some_and(|r| r.sample_start == self.w.samples_written())) {
                    // not an error yet: the end of the recording tries again and tells
                    if let Err(e) = write_sigmf_beside(&self.path, info.clone()) {
                        log::warn!("the SigMF file of a running recording: {e}");
                    }
                }
                let room = self.o.max_bytes.saturating_sub(self.w.samples_written() * bps) / bps;
                let n = (b.samples.len() as u64).min(room) as usize;
                if let Err(e) = self.w.write(&b.samples[..n]) {
                    error = format!("cannot write (disk full?): {e}");
                    self.end();
                }
                if n < b.samples.len() {
                    cap = true;
                    self.end();
                }
                let written = self.w.samples_written();
                let q = self.shared.queued.load(Ordering::Relaxed) as u64;
                self.set(|s| {
                    s.seconds = if info.rate > 0.0 { written as f64 / info.rate } else { 0.0 };
                    s.bytes = written * bps + q / 8 * bps;
                    s.rate = info.rate;
                    s.center = info.center;
                    s.cap_reached = cap;
                });
                if stopping && self.rx.is_empty() {
                    break;
                }
            } else if stopping {
                break;
            }
            if error.is_empty() && info.rate > 0.0 && flushed.is_none_or(|t| t.elapsed() >= crate::storage::PERIOD) {
                flushed = Some(Instant::now());
                if let Err(e) = self.save() {
                    error = format!("cannot write (disk full?): {e}");
                    self.end();
                }
            }
        }
        info.samples = self.w.samples_written();
        if let Err(e) = self.save()
            && error.is_empty()
        {
            error = format!("cannot write: {e}");
        }
        if self.o.sigmf
            && let Err(e) = write_sigmf_beside(&self.path, info.clone())
            && error.is_empty()
        {
            error = format!("cannot write the SigMF file: {e}");
        }
        self.end();
        self.set(|s| {
            s.bytes = info.samples * bps;
            s.error = error;
            s.active = false;
        });
    }
}
