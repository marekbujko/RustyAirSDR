// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The writer thread of an IQ recording. The file must be good at each
//! moment, because the app can be ended from outside (Android does that): the
//! SigMF meta file is there from the first block, and the samples go to the
//! file at least once per second. A new capture goes into the meta file as
//! often, after its samples; with hundreds of captures, seldomer.

use super::auto::Kept;
use super::recorder::free_path;
use super::*;
use crate::storage::{LATE_ERRORS, PERIOD, Syncer, Watch};

/// After so many captures for a new centre alone, the small moves of a channel make no more ([`SMALL_MOVE`]).
const MAX_MOVES: usize = 1000;
/// A move of the recorded channel by less than this part of its width makes no capture (an automatic frequency
/// control moves it all the time).
const CHANNEL_DRIFT: f64 = 1e-3;
/// The same after [`MAX_MOVES`]: the capture of before still names a frequency inside the channel. A real retune is
/// more, and always makes a capture. So does each move of the radio.
const SMALL_MOVE: f64 = 0.1;
/// So many captures are written again in each [`PERIOD`]: a longer list goes to the disk less often.
const CAPTURES_PER_PERIOD: usize = 200;

pub(super) struct Job {
    pub w: IqWriter,
    pub rx: Receiver<Blk>,
    pub shared: Arc<Shared>,
    pub stop: Arc<AtomicBool>,
    pub path: PathBuf,
    /// The format of the file. With Auto it is fixed at the first samples.
    pub format: IqFormat,
    pub o: IqRecOptions,
    /// The start, for the meta file of a recording without samples.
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

    /// The recording ends by itself: the user sees why at once.
    fn fail(&self, error: &mut String, why: String) {
        self.set(|s| s.error.clone_from(&why));
        *error = why;
        self.end();
    }

    /// All samples are in the file.
    fn save(&mut self, sync: &mut Syncer) -> rusty_air_sdr_core::Result<()> {
        if !LATE_ERRORS {
            return self.w.flush();
        }
        sync.wait()?;
        self.w.sync()
    }

    /// The first samples came: fixes the format of Auto. A raw file gets the extension of that format; when it cannot,
    /// no samples may go into it.
    fn fix_format(&mut self, b: &Blk) -> std::io::Result<()> {
        if self.o.format.is_some() {
            return Ok(());
        }
        let format = auto_format(b.bits, b.rate, self.o.point);
        let ext = extension(format);
        if !self.o.sigmf && self.path.extension().is_none_or(|e| e != ext) {
            let path = free_path(&self.path.with_extension(ext), false);
            std::fs::rename(&self.path, &path)?;
            self.path = path;
            self.set(|s| s.path.clone_from(&self.path));
        }
        self.format = format;
        self.w.set_format(format);
        Ok(())
    }

    /// Auto took 8 bits, and the samples have finer steps now: another radio at the same rate. (16 bits are enough for
    /// each radio.)
    fn too_coarse(&self, b: &Blk) -> bool {
        self.o.format.is_none()
            && self.format == IqFormat::Cs8
            && auto_format(b.bits, b.rate, self.o.point) != IqFormat::Cs8
    }

    pub fn run(mut self) {
        let mut bps = self.format.bytes_per_sample() as u64;
        let mut kept = Kept::default();
        let mut info = SigmfInfo {
            format: Some(self.format),
            datetime: self.when.clone(),
            description: self.o.description.clone(),
            hw: self.o.hw.clone(),
            position: self.o.position,
            ..Default::default()
        };
        let mut error = String::new();
        let mut sync = Syncer::new(if LATE_ERRORS { self.w.file() } else { None });
        let mut watch = Watch::new(&self.path);
        let mut cap = false;
        let mut closed = false;
        // the first block goes to the file at once
        let mut flushed: Option<Instant> = None;
        let mut paused = 0.0;
        // a pause since the last block
        let mut resumed = false;
        // the centre of the last capture
        let mut center = 0.0;
        let mut moves = 0;
        // the meta file on the disk does not have all captures
        let mut late = false;
        let mut meta_at = Instant::now();
        loop {
            let stopping = self.stop.load(Ordering::Relaxed);
            let (got, pause) = crate::pause::recv(&self.rx, Duration::from_millis(20), self.clock);
            let over = closed;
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
                    if let Err(e) = self.fix_format(&b) {
                        self.fail(&mut error, format!("cannot rename {}: {e}", self.path.display()));
                        self.close(&mut info, &mut error, &mut sync, &watch);
                        closed = true;
                        continue;
                    }
                    watch = Watch::new(&self.path);
                    bps = self.format.bytes_per_sample() as u64;
                    info.format = Some(self.format);
                    info.rate = b.rate;
                    info.center = b.center;
                    info.datetime = iso_ms(b.at);
                    center = b.center;
                } else if (b.rate - info.rate).abs() > 1e-6 * info.rate {
                    self.fail(&mut error, "the sample rate changed: the recording ends here".into());
                    self.close(&mut info, &mut error, &mut sync, &watch);
                    closed = true;
                    continue;
                } else if self.too_coarse(&b) {
                    self.fail(&mut error, "the radio gives finer samples now: the recording ends here".into());
                    self.close(&mut info, &mut error, &mut sync, &watch);
                    closed = true;
                    continue;
                }
                let broken = std::mem::take(&mut resumed) | b.cut;
                let drift = match self.o.point {
                    IqTapPoint::Radio => 0.0,
                    IqTapPoint::Channel if moves < MAX_MOVES => CHANNEL_DRIFT,
                    IqTapPoint::Channel => SMALL_MOVE,
                };
                let moved = (b.center - center).abs() > drift * info.rate;
                if (broken || moved) && !first {
                    moves += usize::from(!broken);
                    center = b.center;
                    info.resumed.push(Resumed { sample_start: self.w.samples_written(), datetime: iso_ms(b.at), center });
                    late = true;
                }
                if self.o.sigmf && first {
                    self.write_meta(&info);
                }
                let room = self.o.max_bytes.saturating_sub(self.w.samples_written() * bps) / bps;
                let n = (b.samples.len() as u64).min(room) as usize;
                if let Err(e) = self.w.write(&b.samples[..n]) {
                    self.fail(&mut error, format!("cannot write (disk full?): {e}"));
                }
                if n < b.samples.len() {
                    cap = true;
                    self.end();
                }
                kept.add(&b.samples[..n], self.format);
                let written = self.w.samples_written();
                let empty = kept.empty(written, self.format, auto_format(b.bits, b.rate, self.o.point), self.o.point);
                let q = self.shared.queued.load(Ordering::Relaxed) as u64;
                self.set(|s| {
                    s.seconds = if info.rate > 0.0 { written as f64 / info.rate } else { 0.0 };
                    s.bytes = written * bps + q / 8 * bps;
                    s.rate = info.rate;
                    s.center = info.center;
                    s.cap_reached = cap;
                    s.empty = empty;
                });
                if stopping && self.rx.is_empty() {
                    break;
                }
            } else if stopping {
                break;
            }
            if error.is_empty() && info.rate > 0.0 && !closed {
                let mut r = sync.poll().map_err(Into::into);
                if r.is_ok() && flushed.is_none_or(|t| t.elapsed() >= PERIOD) {
                    flushed = Some(Instant::now());
                    r = watch.check().map_err(Into::into).and_then(|()| self.w.flush());
                    let wait = PERIOD * (info.resumed.len() / CAPTURES_PER_PERIOD) as u32;
                    if r.is_ok() && late && meta_at.elapsed() >= wait && self.o.sigmf && watch.sees() {
                        self.write_meta(&info);
                        late = false;
                        meta_at = Instant::now();
                    }
                    if LATE_ERRORS {
                        sync.start();
                    }
                }
                if let Err(e) = r {
                    let why = if watch.sees() { "cannot write (disk full?)" } else { "the recording ended" };
                    self.fail(&mut error, format!("{why}: {e}"));
                }
            }
            if !closed && (cap || !error.is_empty()) {
                self.close(&mut info, &mut error, &mut sync, &watch);
                closed = true;
            }
        }
        if !closed {
            self.close(&mut info, &mut error, &mut sync, &watch);
        }
    }

    fn write_meta(&self, info: &SigmfInfo) {
        // not an error yet: the end of the recording tries again and tells
        if let Err(e) = write_sigmf_beside(&self.path, info.clone()) {
            log::warn!("the SigMF file of a running recording: {e}");
        }
    }

    /// The recording is over: the file is complete, and nothing touches it later.
    fn close(&mut self, info: &mut SigmfInfo, error: &mut String, sync: &mut Syncer, watch: &Watch) {
        info.samples = self.w.samples_written();
        // the size limit or an error can leave a capture without samples
        info.resumed.retain(|r| r.sample_start < info.samples);
        if let Err(e) = self.save(sync)
            && error.is_empty()
        {
            *error = format!("cannot write: {e}");
        }
        // no meta file without its samples
        let there = watch.check_end();
        if let Err(e) = &there
            && error.is_empty()
        {
            *error = format!("the recording ended: {e}");
        }
        if self.o.sigmf
            && there.is_ok()
            && let Err(e) = write_sigmf_beside(&self.path, info.clone())
            && error.is_empty()
        {
            *error = format!("cannot write the SigMF file: {e}");
        }
        self.end();
        let bytes = info.samples * self.format.bytes_per_sample() as u64;
        self.set(|s| {
            s.bytes = bytes;
            s.error.clone_from(error);
            s.active = false;
        });
    }
}
