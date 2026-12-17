// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The identifier's capture (port of the C++ `sigid::Capture`): an engine
//! tap that, when armed, copies source IQ until it has enough, then runs
//! [`sigid::identify`] (one region) or identifies every signal of the span
//! on a thread of its own. While not armed the tap copies nothing.
//!
//! Who owns the result: every request (start, cancel, a result given
//! directly) takes a new generation, and a worker publishes its result only
//! while its generation is still the current one. An older job that ends
//! late cannot show its answer for a newer click.
//!
//! The samples are consecutive: every block is taken whole, from the first
//! after the request to the last that is needed. A request for one signal
//! keeps a slice of the span around it, brought to baseband while
//! collecting, so its seconds are not cut by the memory budget of a wide
//! radio. A request ends: with a result, or as a [`Failure`] when the input
//! stops, the file ends too early, no samples come, or the radio moves so
//! that the signal asked for leaves the span. A retune that keeps the
//! signal in the span starts the collection again at the same frequency.

use crate::sigid::{self, IdResult, Region, Slice};
use rusty_air_sdr_core::{Complex32, Hz};
use rusty_air_sdr_dsp::Channelizer;
use rusty_air_sdr_engine::{Tap, TapCtx, TapEvent, TapMask, Tuning};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Most samples one capture keeps (32 MB): the memory budget.
pub const MAX_SAMPLES: usize = 4 << 20;

/// Fewest samples the identifier works on.
const MIN_SAMPLES: usize = 4096;

/// Most identifications that run at the same time. A newer request that
/// is ready while they run waits for one of them (only the newest waits).
pub const MAX_WORKERS: usize = 2;

/// Without a sample from the input for this long, a request ends.
const NO_INPUT: Duration = Duration::from_secs(5);

/// What to capture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Job {
    /// One signal: the region (Hz from the span centre); lo == hi: the strongest.
    One { lo_hz: f64, hi_hz: f64 },
    /// The signal at `hz` (from the span centre), however wide it is; a
    /// channel of `width_hz` around `hz` when there is none.
    At { hz: f64, width_hz: f64 },
    /// Every signal of the span (at most `max_n`).
    All { max_n: usize },
}

impl Job {
    /// The job names one frequency (and not "the strongest" or "all").
    fn has_place(&self) -> bool {
        match *self {
            Job::One { lo_hz, hi_hz } => hi_hz > lo_hz,
            Job::At { .. } => true,
            Job::All { .. } => false,
        }
    }

    /// The same frequencies, from a centre `by` Hz lower.
    fn moved(self, by: f64) -> Job {
        match self {
            Job::One { lo_hz, hi_hz } if hi_hz > lo_hz => Job::One {
                lo_hz: lo_hz + by,
                hi_hz: hi_hz + by,
            },
            Job::At { hz, width_hz } => Job::At {
                hz: hz + by,
                width_hz,
            },
            j => j,
        }
    }

    /// The frequency asked for, Hz from the centre (the middle of a region).
    fn place(&self) -> Option<f64> {
        match *self {
            Job::One { lo_hz, hi_hz } if hi_hz > lo_hz => Some(0.5 * (lo_hz + hi_hz)),
            Job::At { hz, .. } => Some(hz),
            _ => None,
        }
    }
}

/// Why a request ended without a result.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// The receiver stopped while collecting.
    Stopped,
    /// The file ended before enough samples came.
    EndOfInput { got_s: f64, want_s: f64 },
    /// Too few samples came in time (none: `got_s` 0).
    TimedOut { got_s: f64, want_s: f64 },
    /// The radio moved and the signal asked for is no longer in its span
    /// (or "the strongest" / "all signals" of a span that moved).
    Retuned,
    /// The frequency asked for is outside the part of the span with signal.
    OutsideSpan,
    /// The identifier thread could not start.
    NoThread(String),
    /// The identifier failed on these samples (a bug).
    Crashed,
}

impl Failure {
    /// For the user.
    pub fn text(&self) -> String {
        match self {
            Failure::Stopped => {
                "Stopped: the receiver stopped before the capture was complete.".into()
            }
            Failure::EndOfInput { got_s, want_s } => format!(
                "Too little data: the file ended after {got_s:.2} s of the {want_s:.2} s needed."
            ),
            Failure::TimedOut { got_s, want_s } if *got_s <= 0.0 => format!(
                "Timed out: no samples came from the input in {} s (wanted {want_s:.2} s).",
                NO_INPUT.as_secs()
            ),
            Failure::TimedOut { got_s, want_s } => format!(
                "Timed out: only {got_s:.2} s of the {want_s:.2} s came in time (the input is slow or drops samples)."
            ),
            Failure::Retuned => {
                "Interrupted: the radio was retuned and the signal is no longer in its span.".into()
            }
            Failure::OutsideSpan => {
                "That frequency is outside the part of the span with signal.".into()
            }
            Failure::NoThread(e) => format!("Could not start the identifier: {e}"),
            Failure::Crashed => "The identifier failed on these samples.".into(),
        }
    }
}

/// Why a capture is shorter than asked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cut {
    /// The memory budget ([`MAX_SAMPLES`]) of a whole-span capture.
    Memory,
    /// The file ended (more than half was there).
    EndOfInput,
    /// The input was slow (more than half came in time).
    TimedOut,
}

/// The state of the capture.
#[derive(Debug, Clone, Default)]
pub enum CaptureState {
    #[default]
    Idle,
    /// Collecting: the share collected (0 ..= 1).
    Collecting(f32),
    Working,
    /// The result of the last job.
    Done(Arc<CaptureResult>),
    /// The last job ended without a result.
    Failed(Failure),
}

/// The result of a job.
#[derive(Debug, Clone)]
pub struct CaptureResult {
    /// The span the samples came from: centre and rate.
    pub center: Hz,
    pub rate: f64,
    /// One result per signal (one for [`Job::One`]).
    pub found: Vec<(Region, IdResult)>,
    pub seq: u64,
    /// The job, from the centre of the span captured.
    pub job: Job,
    /// The frequency asked for (Hz, RF), for one signal.
    pub requested_rf: Option<Hz>,
    /// Seconds of signal captured, and asked for.
    pub secs: f64,
    pub want_secs: f64,
    /// Why it is shorter than asked.
    pub cut: Option<Cut>,
    /// The rate of the slice kept around one signal (none: the whole span).
    pub slice_rate: Option<f64>,
    /// When the last sample came.
    pub at: SystemTime,
}

impl Default for CaptureResult {
    fn default() -> Self {
        CaptureResult {
            center: 0.0,
            rate: 0.0,
            found: Vec::new(),
            seq: 0,
            job: Job::All { max_n: 0 },
            requested_rf: None,
            secs: 0.0,
            want_secs: 0.0,
            cut: None,
            slice_rate: None,
            at: SystemTime::UNIX_EPOCH,
        }
    }
}

/// How long a job will capture at a rate: (seconds asked, seconds it
/// gets, the rate it keeps). One signal is cut out of the span while
/// collecting; the whole span is held to [`MAX_SAMPLES`].
pub fn plan_seconds(job: &Job, seconds: f64, rate: f64) -> (f64, f64, f64) {
    let want = if seconds > 0.0 && seconds.is_finite() {
        seconds
    } else {
        sigid::capture_seconds(rate)
    };
    let keep = slice_of(job, rate).map_or(rate, |(_, out)| out);
    if !(keep > 0.0) {
        return (want, 0.0, keep);
    }
    let n = ((want * keep) as usize).clamp(MIN_SAMPLES, MAX_SAMPLES);
    (want, n as f64 / keep, keep)
}

/// The slice that a job keeps (its centre from the span's centre, its
/// rate), when it is much narrower than the span.
fn slice_of(job: &Job, rate: f64) -> Option<(f64, f64)> {
    let (c, out) = match *job {
        Job::At { hz, width_hz } => (hz, sigid::slice_rate_at(width_hz.abs().max(1e3))),
        Job::One { lo_hz, hi_hz } if hi_hz > lo_hz => {
            (0.5 * (lo_hz + hi_hz), sigid::narrow_rate(hi_hz - lo_hz))
        }
        _ => return None,
    };
    (out <= 0.5 * rate).then_some((c, out))
}

/// A request as the user made it.
#[derive(Debug, Clone, Copy)]
struct Request {
    job: Job,
    secs: f64,
    /// The RF centre the job's frequencies are from (none: the first block's).
    rf_ref: Option<Hz>,
    /// When it was made, or when the last block came.
    last: Instant,
    /// When it was made.
    asked: Instant,
}

/// How the current span is collected.
struct Plan {
    center: Hz,
    rate: f64,
    span: (Hz, Hz),
    /// The job, from this centre.
    job: Job,
    slice: Option<(Channelizer, f64)>,
    keep_rate: f64,
    want: usize,
    want_secs: f64,
    capped: bool,
    scratch: Vec<Complex32>,
}

/// An identification to run.
struct Work {
    generation: u64,
    job: Job,
    buf: Vec<Complex32>,
    center: Hz,
    rate: f64,
    span: (Hz, Hz),
    slice: Option<(f64, f64)>,
    want_secs: f64,
    cut: Option<Cut>,
    requested_rf: Option<Hz>,
}

#[derive(Default)]
struct Inner {
    req: Option<Request>,
    plan: Option<Plan>,
    buf: Vec<Complex32>,
    state: CaptureState,
    /// The generation of the current request: a result of another is not published.
    generation: u64,
    seq: u64,
    /// Identifications running.
    busy: usize,
    /// The newest one waiting for a free worker.
    pending: Option<Work>,
}

/// The handle (cheap to clone): start a job, read the state.
#[derive(Clone, Default)]
pub struct Capture {
    inner: Arc<Mutex<Inner>>,
}

impl Capture {
    pub fn new() -> Capture {
        Capture::default()
    }

    /// A tap for an engine that feeds this capture.
    pub fn tap(&self) -> IdentifierTap {
        IdentifierTap {
            inner: self.inner.clone(),
        }
    }

    /// Start a job of `seconds` of signal (0: the C++ rule,
    /// [`sigid::capture_seconds`]). `rf_ref`: the RF centre that the job's
    /// frequencies are from (none: the centre of the first block); a job
    /// for one frequency follows that frequency when the radio moves. A
    /// running job is dropped: its result is never shown.
    pub fn start(&self, job: Job, seconds: f64, rf_ref: Option<Hz>) {
        let mut g = self.lock();
        g.generation += 1;
        let now = Instant::now();
        g.req = Some(Request {
            job,
            secs: if seconds > 0.0 && seconds.is_finite() {
                seconds
            } else {
                0.0
            },
            rf_ref: rf_ref.filter(|r| r.is_finite() && *r > 0.0),
            last: now,
            asked: now,
        });
        g.plan = None;
        g.buf = Vec::new();
        g.pending = None;
        g.state = CaptureState::Collecting(0.0);
    }

    /// Do a job on samples that are already there (a recording, a test),
    /// on this thread; the state is `Done` after it.
    pub fn run_now(&self, job: Job, x: &[Complex32], center: Hz, rate: f64) {
        let generation = {
            let mut g = self.lock();
            g.generation += 1;
            g.req = None;
            g.plan = None;
            g.buf = Vec::new();
            g.pending = None;
            g.generation
        };
        let secs = if rate > 0.0 {
            x.len() as f64 / rate
        } else {
            0.0
        };
        let mut res = run(
            &Work {
                generation,
                job,
                buf: Vec::new(),
                center,
                rate,
                span: (-rate, rate),
                slice: None,
                want_secs: secs,
                cut: None,
                requested_rf: job.place().map(|p| center + p),
            },
            x,
        );
        let mut g = self.lock();
        if g.generation == generation {
            g.seq += 1;
            res.seq = g.seq;
            g.state = CaptureState::Done(Arc::new(res));
        }
    }

    pub fn cancel(&self) {
        let mut g = self.lock();
        g.generation += 1;
        g.req = None;
        g.plan = None;
        g.buf = Vec::new();
        g.pending = None;
        g.state = CaptureState::Idle;
    }

    /// The state (a request that got no samples for too long ends here).
    pub fn state(&self) -> CaptureState {
        let mut g = self.lock();
        if let Some(r) = g.req
            && (r.last.elapsed() > NO_INPUT || r.asked.elapsed() > deadline(&g))
        {
            end_early(&self.inner, &mut g, Cut::TimedOut);
        }
        g.state.clone()
    }

    /// Identifications running now (tests).
    pub fn busy(&self) -> usize {
        self.lock().busy
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn feed(inner: &Arc<Mutex<Inner>>, x: &[Complex32], t: &Tuning) {
        // the lock is short on the panel's side; a block skipped here
        // would break the samples' continuity
        let mut g = inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.req.is_none() || !(t.source_rate > 0.0) || x.is_empty() {
            return;
        }
        if !follow(&mut g, t) {
            return;
        }
        if let Some(r) = g.req.as_mut() {
            r.last = Instant::now();
        }
        let Inner { plan, buf, .. } = &mut *g;
        let Some(p) = plan.as_mut() else { return };
        let room = p.want.saturating_sub(buf.len());
        match &mut p.slice {
            Some((ch, _)) => {
                ch.process(x, &mut p.scratch);
                let take = room.min(p.scratch.len());
                buf.extend_from_slice(&p.scratch[..take]);
            }
            None => {
                let take = room.min(x.len());
                buf.extend_from_slice(&x[..take]);
            }
        }
        let (have, want) = (buf.len(), p.want);
        if have < want {
            g.state = CaptureState::Collecting(have as f32 / want.max(1) as f32);
            return;
        }
        let cut = p.capped.then_some(Cut::Memory);
        finish(inner, &mut g, cut);
    }

    /// A state event of the engine.
    fn on_event(inner: &Arc<Mutex<Inner>>, ev: &TapEvent<'_>) {
        let mut g = inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.req.is_none() {
            return;
        }
        match ev {
            TapEvent::Tuned(t) if t.source_rate > 0.0 => {
                follow(&mut g, t);
            }
            TapEvent::Started => {
                // another run of the source: its samples do not follow the
                // ones kept; collect again (at the same frequency)
                g.plan = None;
                g.buf.clear();
            }
            TapEvent::Stopped => fail(&mut g, Failure::Stopped),
            TapEvent::EndOfInput => end_early(inner, &mut g, Cut::EndOfInput),
            _ => {}
        }
    }
}

/// How long a request may take in all (three times its seconds and the
/// wait for the first samples; a radio that keeps moving restarts it).
fn deadline(g: &Inner) -> Duration {
    let secs = g.plan.as_ref().map_or(0.0, |p| 3.0 * p.want_secs);
    NO_INPUT + Duration::from_secs_f64(secs.clamp(0.0, 60.0))
}

/// Follow the span of block `t`: plan the first one, start again at the
/// same frequency when the radio moved, or end the request. False: the
/// request ended.
fn follow(g: &mut Inner, t: &Tuning) -> bool {
    let (center, rate, span) = (t.center, t.source_rate, t.valid_span());
    let Some(req) = g.req.as_mut() else {
        return false;
    };
    if let Some(p) = &g.plan
        && p.center == center
        && p.rate == rate
        && p.span == span
    {
        return true;
    }
    let moved = g.plan.is_some();
    if moved && !req.job.has_place() {
        // "the strongest" or "all": of the span that was asked about
        fail(g, Failure::Retuned);
        return false;
    }
    let rf_ref = *req.rf_ref.get_or_insert(center);
    let job = req.job.moved(rf_ref - center);
    let secs = req.secs;
    match plan(job, secs, center, rate, span) {
        Ok(p) => {
            g.plan = Some(p);
            g.buf.clear();
            g.state = CaptureState::Collecting(0.0);
            true
        }
        Err(f) => {
            fail(g, if moved { Failure::Retuned } else { f });
            false
        }
    }
}

/// How to collect `job` (from `center`) in this span.
fn plan(job: Job, secs: f64, center: Hz, rate: f64, span: (Hz, Hz)) -> Result<Plan, Failure> {
    let (lo_ok, hi_ok) = span;
    let job = match job {
        Job::At { hz, .. } if hz < lo_ok || hz > hi_ok => return Err(Failure::OutsideSpan),
        Job::One { lo_hz, hi_hz } if hi_hz > lo_hz => {
            let (lo, hi) = (lo_hz.max(lo_ok), hi_hz.min(hi_ok));
            if lo >= hi {
                return Err(Failure::OutsideSpan);
            }
            Job::One {
                lo_hz: lo,
                hi_hz: hi,
            }
        }
        j => j,
    };
    let (want_secs, _, _) = plan_seconds(&job, secs, rate);
    let slice = slice_of(&job, rate).map(|(c, out)| (Channelizer::new(rate, out, -c), c));
    let keep_rate = slice.as_ref().map_or(rate, |(ch, _)| ch.out_rate());
    let exact = want_secs * keep_rate;
    let want = (exact as usize).clamp(MIN_SAMPLES, MAX_SAMPLES);
    Ok(Plan {
        center,
        rate,
        span,
        job,
        slice,
        keep_rate,
        want,
        want_secs,
        capped: exact > MAX_SAMPLES as f64,
        scratch: Vec::new(),
    })
}

fn fail(g: &mut Inner, f: Failure) {
    g.generation += 1;
    g.req = None;
    g.plan = None;
    g.buf = Vec::new();
    g.pending = None;
    g.state = CaptureState::Failed(f);
}

/// The input ended early (`cut`): identify what came when it is more than
/// half, or end the request with a failure.
fn end_early(inner: &Arc<Mutex<Inner>>, g: &mut Inner, cut: Cut) {
    let (got, want, keep, want_secs) = match &g.plan {
        Some(p) => (g.buf.len(), p.want, p.keep_rate, p.want_secs),
        None => {
            let want_s = g.req.map_or(0.0, |r| r.secs);
            fail(
                g,
                match cut {
                    Cut::EndOfInput => Failure::EndOfInput { got_s: 0.0, want_s },
                    _ => Failure::TimedOut { got_s: 0.0, want_s },
                },
            );
            return;
        }
    };
    if got >= MIN_SAMPLES && 2 * got >= want {
        finish(inner, g, Some(cut));
        return;
    }
    let got_s = got as f64 / keep.max(1.0);
    let f = match cut {
        Cut::EndOfInput => Failure::EndOfInput {
            got_s,
            want_s: want_secs,
        },
        _ => Failure::TimedOut {
            got_s,
            want_s: want_secs,
        },
    };
    fail(g, f);
}

/// The samples are there: identify them on a worker.
fn finish(inner: &Arc<Mutex<Inner>>, g: &mut Inner, cut: Option<Cut>) {
    let (Some(req), Some(p)) = (g.req.take(), g.plan.take()) else {
        return;
    };
    let work = Work {
        generation: g.generation,
        job: p.job,
        buf: std::mem::take(&mut g.buf),
        center: p.center,
        rate: p.rate,
        span: p.span,
        slice: p.slice.as_ref().map(|(ch, c)| (*c, ch.out_rate())),
        want_secs: p.want_secs,
        cut,
        requested_rf: req.job.place().map(|h| req.rf_ref.unwrap_or(p.center) + h),
    };
    g.state = CaptureState::Working;
    if g.busy >= MAX_WORKERS {
        g.pending = Some(work);
        return;
    }
    g.busy += 1;
    let inner2 = inner.clone();
    let spawned = std::thread::Builder::new()
        .name("rusty-air-sdr-sigid".into())
        .spawn(move || worker(inner2, work));
    if let Err(e) = spawned {
        log::warn!("wide: cannot start the identifier thread: {e}");
        g.busy -= 1;
        g.state = CaptureState::Failed(Failure::NoThread(e.to_string()));
    }
}

/// Identify, publish while the request is still the current one, then take
/// the request that waits.
fn worker(inner: Arc<Mutex<Inner>>, mut work: Work) {
    loop {
        let buf = std::mem::take(&mut work.buf);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&work, &buf)));
        drop(buf);
        let mut g = inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.generation == work.generation {
            g.state = match res {
                Ok(mut r) => {
                    g.seq += 1;
                    r.seq = g.seq;
                    CaptureState::Done(Arc::new(r))
                }
                Err(_) => CaptureState::Failed(Failure::Crashed),
            };
        }
        match g.pending.take() {
            Some(next) if next.generation == g.generation => work = next,
            _ => {
                g.busy -= 1;
                return;
            }
        }
    }
}

/// Identify. `w.span`: the part of the span with real signal; a region
/// outside it (the wrapped edge of tune beside) is not identified.
fn run(w: &Work, x: &[Complex32]) -> CaptureResult {
    let (center, rate) = (w.center, w.rate);
    let mut res = CaptureResult {
        center,
        rate,
        job: w.job,
        requested_rf: w.requested_rf,
        secs: x.len() as f64 / w.slice.map_or(rate, |s| s.1).max(1.0),
        want_secs: w.want_secs,
        cut: w.cut,
        slice_rate: w.slice.map(|s| s.1),
        at: SystemTime::now(),
        ..CaptureResult::default()
    };
    if let Some((shift_hz, out)) = w.slice {
        // a slice around one signal
        let s = Slice {
            rf_hz: center,
            shift_hz,
            span_rate: rate,
        };
        match w.job {
            Job::At { hz, width_hz } => {
                res.found
                    .push(sigid::identify_at_in(x, out, &s, hz - shift_hz, width_hz));
            }
            Job::One { lo_hz, hi_hz } => {
                let r = sigid::identify_region_in(x, out, &s, lo_hz - shift_hz, hi_hz - shift_hz);
                res.found.push((region_of(lo_hz, hi_hz, &r), r));
            }
            Job::All { .. } => {}
        }
        return res;
    }
    res.found = identify_span(w.job, x, center, rate, w.span);
    res
}

fn region_of(lo_hz: f64, hi_hz: f64, r: &IdResult) -> Region {
    Region {
        lo_hz,
        hi_hz,
        centre_hz: r.f.centre_hz,
        bw_hz: r.f.obw_hz,
        snr_db: r.f.snr_db,
        power_db: r.f.power_db,
    }
}

/// Identify on samples of the whole span.
fn identify_span(
    job: Job,
    x: &[Complex32],
    center: Hz,
    rate: f64,
    span: (Hz, Hz),
) -> Vec<(Region, IdResult)> {
    let (lo_ok, hi_ok) = span;
    let whole = lo_ok <= -rate / 2.0 && hi_ok >= rate / 2.0;
    match job {
        Job::At { hz, width_hz } => {
            // the same path as every other caller (`sigid::identify_at`)
            if hz < lo_ok || hz > hi_ok {
                return Vec::new();
            }
            vec![sigid::identify_at(x, rate, center, hz, width_hz)]
        }
        Job::One { lo_hz, hi_hz } if !whole => {
            // the strongest (lo == hi): only in the valid part
            let (lo, hi) = if lo_hz == hi_hz {
                (lo_ok, hi_ok)
            } else {
                (lo_hz.max(lo_ok), hi_hz.min(hi_ok))
            };
            if lo < hi {
                return identify_span(
                    Job::One {
                        lo_hz: lo,
                        hi_hz: hi,
                    },
                    x,
                    center,
                    rate,
                    (-rate, rate),
                );
            }
            Vec::new()
        }
        Job::One { lo_hz, hi_hz } => {
            let r = sigid::identify_region(x, rate, center, lo_hz, hi_hz);
            vec![(region_of(lo_hz, hi_hz, &r), r)]
        }
        Job::All { max_n } => {
            let inside = |r: &Region| r.lo_hz >= lo_ok && r.hi_hz <= hi_ok;
            // each signal as "Tuned channel" names it (`sigid::identify_all`)
            sigid::identify_all(x, rate, center, max_n, inside)
        }
    }
}

/// The engine tap of a [`Capture`]. (Not `rusty_air_sdr_tools::CaptureTap`: that tap sends blocks to a buffer; this one
/// collects a fixed length for the identifier and copies nothing while it is not armed.)
pub struct IdentifierTap {
    inner: Arc<Mutex<Inner>>,
}

impl Tap for IdentifierTap {
    fn name(&self) -> &str {
        "wide identifier"
    }
    fn wants(&self) -> TapMask {
        TapMask::IQ | TapMask::STATE
    }
    fn event(&mut self, ev: &TapEvent<'_>, _ctx: &mut TapCtx) {
        match ev {
            TapEvent::Iq { samples, tuning } => Capture::feed(&self.inner, samples, tuning),
            _ => Capture::on_event(&self.inner, ev),
        }
    }
}

#[cfg(test)]
#[path = "capture_tests.rs"]
mod ownership_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_air_sdr_core::ModeId;
    use rusty_air_sdr_engine::Tuning;
    use std::time::{Duration, Instant};

    #[test]
    fn capture_a_tone_and_identify_it() {
        let cap = Capture::new();
        assert!(matches!(cap.state(), CaptureState::Idle));
        let mut tap = cap.tap();
        let fs = 250e3;
        let t = Tuning {
            mode: ModeId("fm"),
            center: 100e6,
            offset: 0.0,
            source_rate: fs,
            channel_rate: 48e3,
            dc_shift: 0.0,
        };
        let mut seed = 12345u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        };
        let blk: Vec<Complex32> = (0..250_000)
            .map(|i| {
                let a = std::f64::consts::TAU * 40e3 * i as f64 / fs;
                Complex32::new(a.cos() as f32, a.sin() as f32) * 0.3
                    + Complex32::new(rnd(), rnd()) * 0.003
            })
            .collect();
        let mut ctx = TapCtx::default();
        // not armed: nothing kept
        tap.event(
            &TapEvent::Iq {
                samples: &blk,
                tuning: &t,
            },
            &mut ctx,
        );
        assert!(matches!(cap.state(), CaptureState::Idle));
        // 1 s: a carrier goes down to 4 kHz, and 2048 samples at that rate are needed
        cap.start(Job::All { max_n: 4 }, 1.0, None);
        for ch in blk.chunks(16_384) {
            tap.event(
                &TapEvent::Iq {
                    samples: ch,
                    tuning: &t,
                },
                &mut ctx,
            );
        }
        let end = Instant::now() + Duration::from_secs(30);
        let res = loop {
            if let CaptureState::Done(r) = cap.state() {
                break r;
            }
            assert!(Instant::now() < end, "{:?}", cap.state());
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(res.found.len(), 1);
        assert!((res.found[0].0.centre_hz - 40e3).abs() < 1e3);
        assert_eq!(
            res.found[0].1.f.module,
            sigid::Mod::Carrier,
            "{}",
            sigid::to_text(&res.found[0].1)
        );
        cap.cancel();
        assert!(matches!(cap.state(), CaptureState::Idle));
    }
}
