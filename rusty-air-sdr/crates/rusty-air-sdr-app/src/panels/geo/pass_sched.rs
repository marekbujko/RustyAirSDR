// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The pass schedule of the Satellite passes window (OnAir's Follow and
//! schedule): every pass of the satellites with a downlink, the passes the
//! user armed, "take every listed pass by itself", a followed satellite,
//! priorities, a daily window that keeps the radio free, and the runner that
//! starts the receiver at the rise (`rusty_air_sdr_geo::pass_run`). It runs
//! whether the window is open or not. The UI is in `pass_sched_ui.rs`.

use super::*;
use rusty_air_sdr_geo::pass_run::{PassHost, PassResult, PassRunner, RunJob, queue_priority, same_pass};
use rusty_air_sdr_geo::sched::{self, BusyWindow, SchedPass, SchedPlan, SchedSlot};

/// The receiver is claimed this long before a slot (tune, start the decoder).
pub(super) const LEAD_SEC: f64 = 20.0;
/// The schedule looks this far ahead.
pub(super) const AHEAD_SEC: f64 = 2.0 * 86400.0;
/// Most satellites in the schedule.
const MAX_SCHED_SATS: usize = 100;
/// Most lines kept in Finished passes.
const MAX_HISTORY: usize = 50;

/// A pass the user armed (kept with the settings, so it survives a restart).
#[derive(Serialize, Deserialize, Clone, Copy, Default, PartialEq, Debug)]
#[serde(default)]
pub(super) struct ArmedPass {
    pub norad: u64,
    pub aos: f64,
    pub los: f64,
    pub tca: f64,
    pub max_el: f64,
}

impl ArmedPass {
    pub(super) fn of(norad: u64, p: &passes::Pass) -> Self {
        ArmedPass { norad, aos: p.aos, los: p.los, tca: p.tca, max_el: p.max_el_deg }
    }
    pub(super) fn pass(&self) -> passes::Pass {
        passes::Pass { aos: self.aos, los: self.los, tca: self.tca, max_el_deg: self.max_el, ..passes::Pass::default() }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub(super) struct SchedSettings {
    pub armed: Vec<ArmedPass>,
    /// Take every listed pass by itself.
    pub take_all: bool,
    /// A pass taken by itself may switch a receiver running another mode
    /// (an armed pass always may).
    pub take_over: bool,
    /// Record IQ during armed and self-taken passes.
    pub record: bool,
    /// Per satellite: higher wins an overlap (0 to 9; 0 when not listed).
    pub priorities: Vec<(u64, i32)>,
    /// Per satellite: the mode set at the rise ("" keeps the mode).
    pub modes: Vec<(u64, String)>,
    /// AOS and LOS are worked out for this elevation (hills, buildings).
    pub horizon_deg: f64,
    /// Minutes before the next planned pass when the window says so (0: never).
    pub notify_min: f64,
    /// Keep the radio free every day from `free_from` to `free_to` (local hours).
    pub keep_free: bool,
    pub free_from: u32,
    pub free_to: u32,
    /// Every pass of this satellite is followed.
    pub follow: Option<u64>,
    pub follow_start: bool,
    pub follow_record: bool,
    /// Finished passes, newest last.
    pub history: Vec<String>,
}

impl Default for SchedSettings {
    fn default() -> Self {
        SchedSettings {
            armed: Vec::new(),
            take_all: false,
            take_over: false,
            record: true,
            priorities: Vec::new(),
            modes: Vec::new(),
            horizon_deg: 0.0,
            notify_min: 5.0,
            keep_free: false,
            free_from: 2,
            free_to: 6,
            follow: None,
            follow_start: false,
            follow_record: false,
            history: Vec::new(),
        }
    }
}

/// The mode a satellite gets when the user has not chosen one.
pub(super) fn default_mode(norad: u64) -> &'static str {
    match norad {
        25544 => "nfm",
        25338 | 28654 | 33591 => "noaa_apt",
        57166 | 59051 => "meteor_m_lrpt",
        _ => "",
    }
}

/// One pass of the schedule list.
#[derive(Clone, Copy, Debug)]
pub(super) struct SRow {
    pub norad: u64,
    pub pass: passes::Pass,
}

/// What the schedule does with a pass.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Status {
    Running,
    Planned,
    Trimmed,
    Skipped(sched::DropReason),
}

impl Status {
    pub(super) fn text(self) -> &'static str {
        match self {
            Status::Running => "receiving",
            Status::Planned => "planned",
            Status::Trimmed => "trimmed",
            Status::Skipped(sched::DropReason::Busy) => "skipped: SDR kept free",
            Status::Skipped(sched::DropReason::TooShort) => "skipped: too short",
            Status::Skipped(_) => "skipped: higher priority",
        }
    }
}

/// Runtime state of the schedule (not saved).
#[derive(Default)]
pub(super) struct SchedRun {
    pub rows: Vec<SRow>,
    rows_key: Option<(i64, i64, i64, u64, usize, i64)>,
    pub plan: SchedPlan,
    plan_at: f64,
    pub plan_dirty: bool,
    pub runner: PassRunner,
    /// The slot the reminder was given for.
    notified: f64,
    pub banner: Option<String>,
    /// Passes the user cancelled: not taken again by "every listed pass" or
    /// a followed satellite, and stopped if under way.
    pub dismissed: Vec<(u64, passes::Pass)>,
}

impl SchedRun {
    /// Work out the passes again at the next tick (the satellites listed changed).
    pub(super) fn rows_changed(&mut self) {
        self.rows_key = None;
    }
}

impl SchedSettings {
    pub(super) fn priority(&self, norad: u64) -> i32 {
        self.priorities.iter().find(|p| p.0 == norad).map_or(0, |p| p.1)
    }
    pub(super) fn mode(&self, norad: u64) -> String {
        self.modes.iter().find(|m| m.0 == norad).map_or_else(|| default_mode(norad).to_owned(), |m| m.1.clone())
    }
    pub(super) fn armed_index(&self, norad: u64, p: &passes::Pass) -> Option<usize> {
        self.armed.iter().position(|a| a.norad == norad && same_pass(&a.pass(), p, 300.0))
    }
}

/// Local time minus UTC, seconds.
pub(super) fn utc_offset() -> f64 {
    f64::from(chrono::Local::now().offset().local_minus_utc())
}

/// A time as local "HH:MM:SS" (with the weekday when it is not today).
pub(super) fn local_time(t: f64, now: f64) -> String {
    let off = utc_offset();
    let day = |x: f64| ((x + off) / 86400.0).floor();
    let hms = utc_hms(t + off);
    if day(t) == day(now) {
        return hms;
    }
    const WD: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    format!("{} {hms}", WD[(day(t) as i64).rem_euclid(7) as usize])
}

pub(super) fn compass(az: f64) -> &'static str {
    const N: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    N[(((az + 22.5) / 45.0).floor() as i64).rem_euclid(8) as usize]
}

/// The program as the runner sees it.
struct CxHost<'a, 'b> {
    cx: &'a mut PanelCtx<'b>,
    sat: Option<Satellite>,
    obs: Observer,
    log: &'a mut String,
}

impl PassHost for CxHost<'_, '_> {
    fn running(&self) -> bool {
        self.cx.snapshot.running
    }
    fn transmitting(&self) -> bool {
        crate::panels::busy::transmitting()
    }
    fn mode(&self) -> String {
        self.cx.mode.0.to_owned()
    }
    fn tuned(&self) -> (f64, f64) {
        (self.cx.center, self.cx.offset)
    }
    fn set_mode(&mut self, mode: &str) {
        if let Some(d) = rusty_air_sdr_modes::registry::lookup(mode) {
            self.cx.set_mode(d.info.id);
        }
    }
    fn tune(&mut self, center: f64, offset: f64) {
        self.cx.tune(Some(center), Some(offset));
    }
    fn start(&mut self) {
        self.cx.start_receiver();
    }
    fn stop(&mut self) {
        self.cx.send(rusty_air_sdr_engine::Command::Stop);
    }
    fn recording(&self) -> bool {
        crate::panels::busy::iq_recording()
    }
    fn record(&mut self, on: bool) {
        self.cx.requests.record_iq = Some(on);
    }
    fn doppler_hz(&self, job: &RunJob, t: f64) -> f64 {
        self.sat.as_ref().and_then(|s| passes::look_at(s, &self.obs, t)).map_or(0.0, |l| passes::doppler_hz(job.hz, l.range_rate_kms))
    }
    fn log(&mut self, line: String) {
        log::info!("{line}");
        *self.log = line;
    }
}

impl PassesPanel {
    /// The satellites of the schedule: loaded ones with a downlink, of the
    /// shown groups (and an armed, followed or selected one in any case).
    fn sched_sats(&self) -> Vec<Satellite> {
        let sh = self.sh.borrow();
        let st = &self.s.sched;
        let kept = |n: u64| st.armed.iter().any(|a| a.norad == n) || st.follow == Some(n) || self.s.selected == Some(n);
        sh.sats
            .iter()
            .filter(|s| self.downlink_of(s.norad, &s.name).is_some_and(|f| f > 0.0) && (kept(s.norad) || self.shown(s.norad, &s.name)))
            .take(MAX_SCHED_SATS)
            .cloned()
            .collect()
    }

    /// Work out the passes again when the position, the elements, the
    /// horizon or the satellites changed, and every ten minutes.
    fn refresh_rows(&mut self, o: &Observer, now: f64) {
        let sats = self.sched_sats();
        let tag = sats.iter().fold(0u64, |h, s| h.wrapping_mul(31).wrapping_add(s.norad ^ s.epoch_unix.to_bits()));
        let key = ((o.lat_deg * 1e4) as i64, (o.lon_deg * 1e4) as i64, (self.s.sched.horizon_deg * 10.0) as i64, tag, sats.len(), (now / 600.0) as i64);
        if self.run.rows_key == Some(key) {
            return;
        }
        self.run.rows_key = Some(key);
        let h = self.s.sched.horizon_deg;
        let mut rows: Vec<SRow> = sats
            .iter()
            .flat_map(|s| passes::find_passes(s, o, now - 1800.0, now + AHEAD_SEC, h).into_iter().filter(|p| p.los > now).map(|pass| SRow { norad: s.norad, pass }))
            .collect();
        rows.sort_by(|a, b| a.pass.aos.total_cmp(&b.pass.aos));
        self.run.rows = rows;
        // new elements move a pass by seconds: find each armed pass again by its culmination
        let rows = &self.run.rows;
        self.s.sched.armed.retain_mut(|a| {
            let c: Vec<passes::Pass> = rows.iter().filter(|r| r.norad == a.norad).map(|r| r.pass).collect();
            if let Some(i) = passes::match_pass(&a.pass(), &c, 300.0) {
                *a = ArmedPass::of(a.norad, &c[i]);
            }
            a.los > now
        });
        self.run.plan_dirty = true;
    }

    fn rebuild_plan(&mut self, now: f64) {
        let st = &self.s.sched;
        let running = self.run.runner.active().then(|| self.run.runner.job().clone());
        let mut ps = Vec::new();
        for (i, r) in self.run.rows.iter().enumerate() {
            if running.as_ref().is_some_and(|j| j.norad == r.norad && same_pass(&j.pass, &r.pass, 300.0)) {
                continue; // the pass under way is kept to its end
            }
            let armed = st.armed_index(r.norad, &r.pass).is_some();
            if self.wanted(r.norad, &r.pass) {
                ps.push(SchedPass { sat: i, priority: queue_priority(self.priority_of(r.norad), armed), pass: r.pass });
            }
        }
        let mut busy = Vec::new();
        if let Some(j) = &running {
            busy.push(BusyWindow { start: j.start - LEAD_SEC, end: j.end });
        }
        if st.keep_free {
            busy.extend(sched::daily_busy(st.free_from as i32 * 60, st.free_to as i32 * 60, now - 86400.0, now + AHEAD_SEC + 86400.0, utc_offset()));
        }
        let prm = sched::SchedParams { lead_sec: LEAD_SEC, ..Default::default() };
        self.run.plan = sched::plan_passes(&ps, &busy, now, &prm);
        self.run.plan_at = now;
        self.run.plan_dirty = false;
    }

    /// The name filter of the window applies to "take every listed pass".
    fn name_matches(&self, norad: u64) -> bool {
        let f = self.find.trim().to_lowercase();
        f.is_empty() || self.sh.borrow().sats.iter().any(|s| s.norad == norad && s.name.to_lowercase().contains(&f))
    }

    fn job_of(&self, sl: &SchedSlot) -> Option<RunJob> {
        let r = self.run.rows.get(sl.sp.sat)?;
        let st = &self.s.sched;
        let armed = st.armed_index(r.norad, &r.pass).is_some();
        let by_hand = !armed && !st.take_all; // only followed: its own switches
        Some(RunJob {
            norad: r.norad,
            name: self.sat_name(r.norad),
            mode: self.mode_of(r.norad),
            hz: self.downlink(r.norad)?,
            pass: r.pass,
            start: sl.start,
            end: sl.end,
            start_receiver: if by_hand { st.follow_start } else { true },
            record: if by_hand { st.follow_record } else { st.record },
            take_over: armed || (st.take_all && st.take_over),
            // as OnAir: the Iridium and LoRa satellite receivers follow the shift themselves, a retune breaks a frame
            follow_doppler: !matches!(self.mode_of(r.norad).as_str(), "iridium" | "lora_satellites"),
            retune_tol_hz: 150.0,
        })
    }

    /// What the plan does with a pass of the list.
    pub(super) fn status(&self, r: &SRow) -> Option<Status> {
        let rn = &self.run.runner;
        if rn.active() && rn.job().norad == r.norad && same_pass(&rn.job().pass, &r.pass, 300.0) {
            return Some(Status::Running);
        }
        let row_of = |i: usize| self.run.rows.get(i).is_some_and(|x| x.norad == r.norad && same_pass(&x.pass, &r.pass, 1.0));
        if let Some(sl) = self.run.plan.slots.iter().find(|s| row_of(s.sp.sat)) {
            return Some(if sl.trimmed { Status::Trimmed } else { Status::Planned });
        }
        self.run.plan.dropped.iter().find(|d| row_of(d.sp.sat)).map(|d| Status::Skipped(d.why))
    }

    /// Once a frame, window open or not.
    pub(super) fn sched_tick(&mut self, cx: &mut PanelCtx<'_>, now: f64) {
        let Some(o) = observer(cx) else {
            // the position was taken away: a pass under way cannot be followed, and must not record for ever
            if self.run.runner.active() {
                self.stop_pass(cx, now);
            }
            return;
        };
        self.refresh_rows(&o, now);
        if self.run.plan_dirty || now - self.run.plan_at > 20.0 {
            self.rebuild_plan(now);
        }
        self.run.dismissed.retain(|d| d.1.los > now);
        let job = if self.run.runner.active() {
            let cur = self.run.runner.job().clone();
            // the same pass in the new plan (new elements), else the one under way while it is
            // still wanted (a cancelled pass ends here: the runner puts the receiver back)
            let wanted = self.kept(cur.norad, &cur.pass);
            self.run.plan.slots.iter().filter_map(|s| self.job_of(s)).find(|j| j.norad == cur.norad && same_pass(&j.pass, &cur.pass, 300.0)).or(wanted.then_some(cur))
        } else {
            self.run.plan.slots.iter().find(|s| s.end > now && now >= s.start - LEAD_SEC).and_then(|s| self.job_of(s))
        };
        let sat = job.as_ref().and_then(|j| self.sh.borrow().sats.iter().find(|s| s.norad == j.norad).cloned());
        let mut done = Vec::new();
        let mut log = String::new();
        let mut host = CxHost { cx, sat, obs: o, log: &mut log };
        self.run.runner.tick(now, job.as_ref(), &mut host, &mut done);
        if !log.is_empty() {
            self.message = log;
        }
        self.note_results(done);
        self.reminder(now);
    }

    /// Stop the pass under way (the Stop button).
    pub(super) fn stop_pass(&mut self, cx: &mut PanelCtx<'_>, now: f64) {
        let mut done = Vec::new();
        let mut log = String::new();
        if self.run.runner.active() {
            let j = self.run.runner.job();
            let (n, p) = (j.norad, j.pass);
            if !self.dismissed(n, &p) {
                self.run.dismissed.push((n, p));
            }
            if let Some(i) = self.s.sched.armed_index(n, &p) {
                self.s.sched.armed.remove(i);
            }
        }
        let o = observer(cx).unwrap_or_default();
        let mut host = CxHost { cx, sat: None, obs: o, log: &mut log };
        self.run.runner.cancel(now, &mut host, &mut done);
        self.message = log;
        self.note_results(done);
    }

    fn note_results(&mut self, done: Vec<PassResult>) {
        for r in done {
            if let Some(i) = self.s.sched.armed_index(r.job.norad, &r.job.pass) {
                self.s.sched.armed.remove(i);
            }
            let when = local_time(r.started_at, r.started_at);
            let rec = if r.recorded { ", IQ recorded" } else { "" };
            let mode = if r.job.mode.is_empty() { "mode kept" } else { r.job.mode.as_str() };
            self.s.sched.history.push(format!("{when}  {}  {mode}  {:.3} MHz  max {:.0}°  {}{rec}", r.job.name, r.job.hz / 1e6, r.job.pass.max_el_deg, r.outcome.text()));
            let n = self.s.sched.history.len();
            if n > MAX_HISTORY {
                self.s.sched.history.drain(..n - MAX_HISTORY);
            }
            self.run.plan_dirty = true;
        }
    }

    /// A line in the last `notify_min` minutes before the next planned pass.
    fn reminder(&mut self, now: f64) {
        self.run.banner = None;
        if self.run.runner.active() {
            let j = self.run.runner.job();
            self.run.banner = Some(format!("Pass of {} under way: {} left.", j.name, mm_ss(j.end - now)));
            return;
        }
        let Some(sl) = self.run.plan.slots.iter().find(|s| s.end > now) else { return };
        let left = sl.start - now;
        if self.s.sched.notify_min <= 0.0 || left <= 0.0 || left > self.s.sched.notify_min * 60.0 {
            return;
        }
        let name = self.run.rows.get(sl.sp.sat).map(|r| self.sat_name(r.norad)).unwrap_or_default();
        if self.run.notified != sl.start {
            self.run.notified = sl.start;
            log::info!("pass of {name} begins in {} min", (left / 60.0) as i64);
        }
        self.run.banner = Some(format!("Pass of {name} in {} (max {:.0}°): the receiver starts by itself.", mm_ss(left), sl.sp.pass.max_el_deg));
    }

    pub(super) fn arm(&mut self, norad: u64, p: &passes::Pass) {
        if self.downlink(norad).is_none_or(|f| f <= 0.0) {
            self.message = "Type the downlink frequency first.".into();
            return;
        }
        self.run.dismissed.retain(|d| !(d.0 == norad && same_pass(&d.1, p, 300.0)));
        if self.s.sched.armed_index(norad, p).is_none() {
            self.s.sched.armed.push(ArmedPass::of(norad, p));
            self.run.plan_dirty = true;
        }
    }

    /// Cancel a pass: off the armed list, and not taken by itself either
    /// ("every listed pass", a followed satellite). Under way, it stops at
    /// the next tick and the receiver is put back.
    pub(super) fn disarm(&mut self, norad: u64, p: &passes::Pass) {
        if let Some(i) = self.s.sched.armed_index(norad, p) {
            self.s.sched.armed.remove(i);
        }
        if !self.dismissed(norad, p) {
            self.run.dismissed.push((norad, *p));
        }
        self.run.plan_dirty = true;
    }

    pub(super) fn dismissed(&self, norad: u64, p: &passes::Pass) -> bool {
        self.run.dismissed.iter().any(|d| d.0 == norad && same_pass(&d.1, p, 300.0))
    }

    /// True when the schedule takes this pass: armed, or followed or listed and not cancelled.
    pub(super) fn wanted(&self, norad: u64, p: &passes::Pass) -> bool {
        let st = &self.s.sched;
        if st.armed_index(norad, p).is_some() {
            return true;
        }
        let followed = st.follow == Some(norad);
        let listed = st.take_all && p.max_el_deg >= self.s.min_peak_deg && self.name_matches(norad);
        (followed || listed) && !self.dismissed(norad, p)
    }

    /// True while the pass under way goes on: until it is cancelled, or the
    /// switch that took it ("every listed pass", Follow) is turned off. The
    /// filters of the list (the name typed in the search box, the peak
    /// elevation) choose the passes to come; they do not stop this one.
    pub(super) fn kept(&self, norad: u64, p: &passes::Pass) -> bool {
        let st = &self.s.sched;
        st.armed_index(norad, p).is_some() || (st.take_all || st.follow == Some(norad)) && !self.dismissed(norad, p)
    }

    /// The schedule takes this pass (armed, planned or under way): its button cancels it.
    pub(super) fn taken(&self, norad: u64, p: &passes::Pass) -> bool {
        let status = self.status(&SRow { norad, pass: *p });
        status == Some(Status::Running)
            || self.wanted(norad, p) && status.is_some_and(|s| !matches!(s, Status::Skipped(_)))
            || self.s.sched.armed_index(norad, p).is_some()
    }
}

/// "m:ss", or "h:mm:ss" from an hour.
pub(super) fn mm_ss(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}
