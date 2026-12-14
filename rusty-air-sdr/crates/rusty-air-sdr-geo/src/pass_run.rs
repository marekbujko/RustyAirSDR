// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The run of one satellite pass, from the warm-up before the rise to the
//! restore after the set. Port of `PassRunner` in `core/src/geo/sat_plan.cpp`.
//!
//! Differences from the C++ runner, because the app applies a panel's
//! requests after the frame: a start or a mode change shows a frame or more
//! later, so the runner waits up to [`START_WAIT_SEC`] for the receiver to
//! run in the pass's mode before it holds a change against the user; a
//! receiver running another mode is switched by changing the mode (no stop
//! and start in one frame); the mode is a mode id and may be empty (keep the
//! mode); a receiver that already ran in the pass's mode goes back to the
//! frequency it was on, not to the satellite's nominal downlink (a cancelled
//! pass must not leave the receiver on its satellite). The runner never
//! transmits and never touches the gain or the amp.

use crate::passes::Pass;

/// Seconds the runner waits for a started receiver to run in the pass's mode.
pub const START_WAIT_SEC: f64 = 20.0;

/// One pass to run.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunJob {
    pub norad: u64,
    pub name: String,
    /// Mode id to set at the rise; empty keeps the mode.
    pub mode: String,
    /// Downlink, Hz.
    pub hz: f64,
    /// The whole pass.
    pub pass: Pass,
    /// The part taken (a trimmed slot starts late or ends early).
    pub start: f64,
    pub end: f64,
    /// Start a stopped receiver (and set the mode).
    pub start_receiver: bool,
    /// Record IQ during the pass.
    pub record: bool,
    /// A receiver running another mode is switched for the pass and put
    /// back afterwards (else the pass is skipped).
    pub take_over: bool,
    /// Retune for the Doppler shift.
    pub follow_doppler: bool,
    /// Retune when the wanted frequency moved this far, Hz.
    pub retune_tol_hz: f64,
}

/// What the runner needs from the program.
pub trait PassHost {
    fn running(&self) -> bool;
    /// A transmission under way is never interrupted.
    fn transmitting(&self) -> bool;
    fn mode(&self) -> String;
    /// Centre and offset, Hz.
    fn tuned(&self) -> (f64, f64);
    fn set_mode(&mut self, mode: &str);
    fn tune(&mut self, center: f64, offset: f64);
    fn start(&mut self);
    fn stop(&mut self);
    /// An IQ recording runs (whoever started it).
    fn recording(&self) -> bool;
    fn record(&mut self, on: bool);
    /// Doppler shift of the downlink at a time, Hz.
    fn doppler_hz(&self, job: &RunJob, t: f64) -> f64;
    fn log(&mut self, line: String);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Idle,
    Warmup,
    Receiving,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PassOutcome {
    Completed,
    Cancelled,
    SkippedBusy,
    SkippedTx,
    Failed,
}

impl PassOutcome {
    pub fn text(self) -> &'static str {
        match self {
            PassOutcome::Completed => "received",
            PassOutcome::Cancelled => "cancelled",
            PassOutcome::SkippedBusy => "skipped: receiver in use",
            PassOutcome::SkippedTx => "skipped: transmitting",
            PassOutcome::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PassResult {
    pub job: RunJob,
    pub outcome: PassOutcome,
    /// The runner recorded IQ during the pass.
    pub recorded: bool,
    pub detail: String,
    pub started_at: f64,
    pub ended_at: f64,
}

/// Two predictions of the same pass: the culminations within `tol_sec`.
pub fn same_pass(a: &Pass, b: &Pass, tol_sec: f64) -> bool {
    (a.tca - b.tca).abs() < tol_sec
}

/// A pass the user armed beats one planned by itself; within each, the
/// satellite's priority.
pub const ARMED_PRIORITY_BOOST: i32 = 100;

pub fn queue_priority(priority: i32, armed: bool) -> i32 {
    priority + if armed { ARMED_PRIORITY_BOOST } else { 0 }
}

#[derive(Debug, Default)]
pub struct PassRunner {
    phase: Phase,
    cur: RunJob,
    following: bool,
    /// The receiver was asked to start or switch and has not shown it yet.
    pending_since: Option<f64>,
    owned: bool,
    restore_mode: bool,
    we_record: bool,
    rec_tried: bool,
    aos_done: bool,
    prev_mode: String,
    prev_tuned: (f64, f64),
    last_hz: f64,
    last_tune: f64,
    started_at: f64,
    retunes: u32,
    done: Option<(u64, Pass)>,
}

impl PassRunner {
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn active(&self) -> bool {
        self.phase != Phase::Idle
    }
    /// The receiver is on the pass (false: the user took it over).
    pub fn following(&self) -> bool {
        self.following
    }
    pub fn recording_iq(&self) -> bool {
        self.we_record
    }
    pub fn job(&self) -> &RunJob {
        &self.cur
    }
    pub fn retunes(&self) -> u32 {
        self.retunes
    }

    /// Once a frame. `job`: the slot due now (its warm-up included), or None.
    /// A pass that ended goes to `finished`.
    pub fn tick(&mut self, now: f64, job: Option<&RunJob>, h: &mut dyn PassHost, finished: &mut Vec<PassResult>) {
        if self.active() && now >= self.cur.end {
            self.finish(now, PassOutcome::Completed, h, finished, "");
            return;
        }
        if self.active() {
            match job {
                Some(j) if j.norad == self.cur.norad && same_pass(&j.pass, &self.cur.pass, 300.0) => {
                    // new elements: the same pass with a little different times
                    (self.cur.pass, self.cur.start, self.cur.end) = (j.pass, j.start, j.end);
                }
                _ => {
                    self.finish(now, PassOutcome::Cancelled, h, finished, "");
                    return;
                }
            }
        } else {
            let Some(j) = job else { return };
            if now >= j.end || self.done.is_some_and(|(n, p)| n == j.norad && same_pass(&j.pass, &p, 300.0)) {
                return;
            }
            self.begin(now, j, h, finished);
            if !self.active() {
                return;
            }
        }
        let in_mode = h.running() && (self.cur.mode.is_empty() || h.mode() == self.cur.mode);
        if let Some(t0) = self.pending_since {
            if in_mode {
                self.pending_since = None;
                self.following = true;
            } else if now - t0 > START_WAIT_SEC {
                self.finish(now, PassOutcome::Failed, h, finished, "the receiver did not start");
                return;
            }
        } else if self.following && !in_mode {
            // the user changed the mode or stopped the receiver: it is theirs now
            self.following = false;
            self.owned = false;
            self.restore_mode = false;
            if self.we_record {
                h.record(false);
                self.we_record = false;
            }
            h.log(format!("pass of {}: the receiver was changed by hand, no longer following it", self.cur.name));
        }
        if self.phase == Phase::Warmup && now >= self.cur.start {
            self.phase = Phase::Receiving;
            if !self.aos_done {
                self.aos_done = true;
                h.log(format!("pass of {} begins (AOS)", self.cur.name));
            }
        }
        if self.phase == Phase::Receiving && self.following && self.cur.record && !self.rec_tried {
            self.rec_tried = true;
            if h.recording() {
                h.log(format!("pass of {}: an IQ recording already runs, it is left as it is", self.cur.name));
            } else {
                h.record(true);
                self.we_record = true;
                h.log(format!("pass of {}: recording IQ", self.cur.name));
            }
        }
        if self.following {
            self.doppler(now, h);
        }
    }

    /// Stop the pass under way (the user's Stop).
    pub fn cancel(&mut self, now: f64, h: &mut dyn PassHost, finished: &mut Vec<PassResult>) {
        if self.active() {
            self.finish(now, PassOutcome::Cancelled, h, finished, "");
        }
    }

    fn target(&self, h: &dyn PassHost, now: f64) -> f64 {
        self.cur.hz + if self.cur.follow_doppler { h.doppler_hz(&self.cur, now) } else { 0.0 }
    }

    fn begin(&mut self, now: f64, j: &RunJob, h: &mut dyn PassHost, finished: &mut Vec<PassResult>) {
        *self = PassRunner { done: self.done, cur: j.clone(), started_at: now, last_tune: f64::NEG_INFINITY, ..PassRunner::default() };
        self.phase = Phase::Warmup;
        let running = h.running();
        self.prev_mode = h.mode();
        self.prev_tuned = h.tuned();
        if h.transmitting() {
            self.finish(now, PassOutcome::SkippedTx, h, finished, "transmitting");
            return;
        }
        let same_mode = j.mode.is_empty() || self.prev_mode == j.mode;
        if running && same_mode {
            // already in this mode: tune and record, leave it running afterwards
            self.following = true;
        } else if running {
            if !j.take_over {
                h.log(format!("pass of {} skipped: the receiver is in use in another mode", j.name));
                self.finish(now, PassOutcome::SkippedBusy, h, finished, "receiver in use");
                return;
            }
            h.set_mode(&j.mode);
            self.restore_mode = true;
            self.pending_since = Some(now);
        } else if j.start_receiver {
            if !same_mode {
                h.set_mode(&j.mode);
                self.restore_mode = true;
            }
            h.start();
            self.owned = true;
            self.pending_since = Some(now);
        } else {
            // only tracked: the receiver stays stopped, nothing to follow
            return;
        }
        let f = self.target(h, now);
        h.tune(f, 0.0);
        (self.last_hz, self.last_tune) = (f, now);
    }

    fn doppler(&mut self, now: f64, h: &mut dyn PassHost) {
        if !self.cur.follow_doppler || now - self.last_tune < 1.0 {
            return;
        }
        self.last_tune = now;
        let f = self.target(h, now);
        if self.last_hz == 0.0 || (f - self.last_hz).abs() >= self.cur.retune_tol_hz {
            h.tune(f, 0.0);
            self.last_hz = f;
            self.retunes += 1;
        }
    }

    fn finish(&mut self, now: f64, why: PassOutcome, h: &mut dyn PassHost, finished: &mut Vec<PassResult>, detail: &str) {
        let reached = why == PassOutcome::Completed;
        let recorded = self.we_record;
        if self.we_record {
            h.record(false);
            self.we_record = false;
        }
        if self.owned && h.running() {
            h.stop();
        }
        if self.restore_mode {
            h.set_mode(&self.prev_mode);
            h.tune(self.prev_tuned.0, self.prev_tuned.1);
        } else if self.following || self.owned {
            // the receiver stays in this mode, back where it was before the pass
            h.tune(self.prev_tuned.0, self.prev_tuned.1);
        }
        if reached || why == PassOutcome::Cancelled {
            h.log(format!("pass of {}{}", self.cur.name, if reached { " ends (LOS)" } else { ": cancelled" }));
        }
        finished.push(PassResult {
            job: self.cur.clone(),
            outcome: why,
            recorded,
            detail: detail.to_owned(),
            started_at: self.started_at,
            ended_at: now,
        });
        self.phase = Phase::Idle;
        self.following = false;
        self.pending_since = None;
        self.done = Some((self.cur.norad, self.cur.pass));
    }
}

#[cfg(test)]
#[path = "pass_run_tests.rs"]
mod tests;
