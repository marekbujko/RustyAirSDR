// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Satellite passes with Doppler: the settings and the state of the window.
//! The layout (OnAir's Passes window) is in `pass_window.rs`, the world map
//! in `pass_map.rs`, the next-pass panel in `pass_sky.rs`, the pass table in
//! `pass_sched_ui.rs` and the schedule in `pass_sched.rs`.

use super::pass_sched::{SRow, Status};
use super::*;
use rusty_air_sdr_geo::pass_run::same_pass;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub(super) struct PassSettings {
    /// The elements the user loaded (TLE text), kept with the settings.
    tle_text: String,
    pub(super) min_peak_deg: f64,
    pub(super) hours: f64,
    /// Downlink frequency per NORAD number, Hz.
    pub(super) downlinks: Vec<(u64, f64)>,
    pub(super) on_map: Vec<u64>,
    pub(super) selected: Option<u64>,
    /// The last download from Celestrak (replaced by the next one).
    pub(super) tle_dl: String,
    /// Download the elements by itself once a day.
    pub(super) auto_tle: bool,
    /// Unix seconds of the last good download and of the last try (0: never).
    pub(super) tle_ok: f64,
    pub(super) tle_try: f64,
    pub(super) sched: SchedSettings,
    /// The groups shown (chips), and their priority in the schedule.
    pub(super) show: [bool; 7],
    pub(super) prio: [i32; 7],
    /// Only the satellites that the antenna below can hear.
    pub(super) only_hearable: bool,
    pub(super) antenna: usize,
    /// Show the satellites that are off the air for good.
    pub(super) show_retired: bool,
    /// The world map is shown (Hide map).
    pub(super) big_map: bool,
}

impl Default for PassSettings {
    fn default() -> Self {
        PassSettings {
            tle_text: String::new(),
            min_peak_deg: 10.0,
            hours: 24.0,
            // the catalogue (pass_catalog.rs) knows the downlinks: only the typed ones are kept
            downlinks: Vec::new(),
            on_map: Vec::new(),
            selected: None,
            tle_dl: String::new(),
            auto_tle: true,
            tle_ok: 0.0,
            tle_try: 0.0,
            sched: SchedSettings::default(),
            show: [true, true, false, true, false, false, false],
            prio: [3, 2, 0, 1, 0, 1, 0],
            only_hearable: true,
            antenna: 0,
            show_retired: false,
            big_map: true,
        }
    }
}

pub(super) struct PassesPanel {
    pub(super) sh: SharedRc,
    pub(super) s: PassSettings,
    pub(super) paste: String,
    pub(super) list: Vec<passes::Pass>,
    pub(super) list_for: Option<(u64, f64, f64, f64)>,
    /// The pass the next-pass panel shows (a click in the table or the timeline).
    pub(super) focus: Option<pass_sched::SRow>,
    /// The Advanced page is shown in place of the passes.
    pub(super) advanced: bool,
    pub(super) map_view: MapView,
    /// The map fits the world until the user moves it.
    pub(super) map_fit: bool,
    /// The position typed in the header.
    pub(super) pos_edit: Option<(f64, f64)>,
    /// A Tune button was pressed for this satellite (done with the frame's context).
    pub(super) tune_req: Option<u64>,
    pub(super) follower: Option<DopplerFollower>,
    /// Where the follower last tuned the receiver (None: not yet). Another
    /// frequency there means the user tuned by hand: following ends.
    pub(super) follow_hz: Option<f64>,
    pub(super) message: String,
    /// The schedule and the pass under way.
    pub(super) run: SchedRun,
    pub(super) dl: TleDownload,
    /// The sky track of the pass shown, and the pass it is for.
    pub(super) sky: Vec<(f64, f64)>,
    pub(super) sky_for: Option<(u64, f64)>,
    /// Only the satellites whose name has this text are listed.
    pub(super) find: String,
    /// When the window was last drawn (the daily download waits for it).
    pub(super) shown_at: f64,
}

impl PassesPanel {
    pub(super) fn new(sh: SharedRc) -> Self {
        PassesPanel {
            sh,
            s: PassSettings::default(),
            paste: String::new(),
            list: Vec::new(),
            list_for: None,
            focus: None,
            advanced: false,
            map_view: MapView::default(),
            map_fit: true,
            pos_edit: None,
            tune_req: None,
            follower: None,
            follow_hz: None,
            message: String::new(),
            run: SchedRun::default(),
            dl: TleDownload::default(),
            sky: Vec::new(),
            sky_for: None,
            find: String::new(),
            shown_at: f64::NEG_INFINITY,
        }
    }

    pub(super) fn load_text(&mut self, text: &str) {
        let n = passes::parse_tle_text(text).len();
        self.message = format!("{n} satellites read.");
        if n > 0 {
            self.s.tle_text = text.chars().take(4_000_000).collect();
            self.reload();
        }
    }

    /// The satellites of the elements the user loaded and of the last download.
    pub(super) fn reload(&mut self) {
        let v = passes::parse_tle_text(&format!("{}\n{}", self.s.tle_text, self.s.tle_dl));
        let mut sh = self.sh.borrow_mut();
        sh.sats = v;
        sh.sats_on_map = self.s.on_map.iter().copied().collect();
        self.list_for = None;
        self.run.plan_dirty = true;
    }

    /// The downlink of a satellite: the one the user typed, else the first of
    /// the catalogue (`pass_catalog.rs`).
    pub(super) fn downlink(&self, norad: u64) -> Option<f64> {
        let sh = self.sh.borrow();
        let name = sh.sats.iter().find(|s| s.norad == norad).map_or("", |s| s.name.as_str());
        self.downlink_of(norad, name)
    }

    pub(super) fn downlink_of(&self, norad: u64, name: &str) -> Option<f64> {
        if let Some(d) = self.s.downlinks.iter().find(|d| d.0 == norad) {
            return (d.1 > 0.0).then_some(d.1);
        }
        pass_catalog::info(norad, name).and_then(|i| i.links.first().map(|l| l.hz))
    }

    /// The catalogue's link of the downlink in use (its label and what it gives).
    pub(super) fn link_of(&self, norad: u64, name: &str) -> Option<pass_catalog::Link> {
        let hz = self.downlink_of(norad, name)?;
        pass_catalog::info(norad, name)?.links.into_iter().find(|l| (l.hz - hz).abs() < 1.0)
    }

    /// The group of a satellite: the catalogue's, else CubeSat by its name, else Amateur.
    pub(super) fn group_of(norad: u64, name: &str) -> usize {
        pass_catalog::info(norad, name).map_or_else(|| if name.to_ascii_uppercase().contains("CUBE") { pass_catalog::CUBESAT } else { pass_catalog::AMATEUR }, |i| i.group)
    }

    /// Shown by the chips, the retired switch and the antenna filter.
    pub(super) fn shown(&self, norad: u64, name: &str) -> bool {
        let info = pass_catalog::info(norad, name);
        if info.as_ref().is_some_and(|i| i.retired) && !self.s.show_retired {
            return false;
        }
        if !self.s.show[Self::group_of(norad, name)] {
            return false;
        }
        !self.s.only_hearable || self.downlink_of(norad, name).is_none_or(|hz| pass_catalog::antenna_hears(self.s.antenna, hz))
    }

    /// The priority of a satellite: its own, else its group's.
    pub(super) fn priority_of(&self, norad: u64) -> i32 {
        if let Some(p) = self.s.sched.priorities.iter().find(|p| p.0 == norad) {
            return p.1;
        }
        let sh = self.sh.borrow();
        let name = sh.sats.iter().find(|s| s.norad == norad).map_or("", |s| s.name.as_str());
        self.s.prio[Self::group_of(norad, name)]
    }

    /// The mode set at the rise: the user's, else the catalogue's.
    pub(super) fn mode_of(&self, norad: u64) -> String {
        if let Some(m) = self.s.sched.modes.iter().find(|m| m.0 == norad) {
            return m.1.clone();
        }
        let sh = self.sh.borrow();
        let name = sh.sats.iter().find(|s| s.norad == norad).map_or("", |s| s.name.as_str());
        self.link_of(norad, name).map_or_else(|| self.s.sched.mode(norad), |l| l.mode.to_owned())
    }

    /// Show this pass in the next-pass panel (a click in the table or the timeline).
    pub(super) fn focus_row(&mut self, r: pass_sched::SRow) {
        if self.s.selected != Some(r.norad) {
            self.follower = None;
            self.list_for = None;
        }
        self.s.selected = Some(r.norad);
        self.focus = Some(r);
    }

    /// Select a satellite (the list on the left, Overhead now).
    pub(super) fn select(&mut self, norad: u64) {
        self.s.selected = Some(norad);
        self.focus = None;
        self.follower = None;
        self.list_for = None;
    }
}

impl PassesPanel {
    /// Doppler following by hand (the Tune buttons, "Follow the Doppler
    /// shift now"). It ends when a scheduled pass takes the receiver and
    /// when the user tunes somewhere else, so it never pulls the receiver
    /// back to a satellite the user has left.
    pub(super) fn follow_tick(&mut self, cx: &mut PanelCtx<'_>, now: f64) {
        if self.follower.is_none() {
            return;
        }
        let tuned = cx.center + cx.offset;
        if self.run.runner.active() || self.follow_hz.is_some_and(|f| (f - tuned).abs() > 2.0) {
            self.follower = None;
            if !self.run.runner.active() {
                self.message = "The receiver was tuned by hand: no longer following the Doppler shift.".into();
            }
            return;
        }
        let (Some(f), Some(o), Some(sel)) = (self.follower.as_mut(), observer(cx), self.s.selected) else {
            return;
        };
        let sh = self.sh.borrow();
        let Some(s) = sh.sats.iter().find(|s| s.norad == sel) else {
            return;
        };
        if passes::look_at(s, &o, now).is_some_and(|l| l.el_deg > -1.0)
            && let Some(hz) = f.step(s, &o, now)
        {
            cx.tune(Some(hz - cx.offset), None);
            self.follow_hz = Some(hz);
        }
    }
}

/// Which passes the schedule takes, and which the user cancelled.
impl PassesPanel {
    pub(super) fn dismissed(&self, norad: u64, p: &passes::Pass) -> bool {
        self.run.dismissed.iter().any(|d| d.0 == norad && same_pass(&d.1, p, 300.0))
    }

    /// True when the schedule takes this pass: armed, or followed or listed and not cancelled.
    pub(super) fn wanted(&self, norad: u64, p: &passes::Pass) -> bool {
        let st = &self.s.sched;
        if st.armed_index(norad, p).is_some() {
            return true;
        }
        let followed = st.auto_sats.contains(&norad);
        let listed = st.take_all && p.max_el_deg >= self.s.min_peak_deg && self.name_matches(norad);
        (followed || listed) && !self.dismissed(norad, p)
    }

    /// True while the pass under way goes on: until it is cancelled, or the
    /// switch that took it ("every listed pass", "Record every pass") is turned off. The
    /// filters of the list (the name typed in the search box, the peak
    /// elevation) choose the passes to come; they do not stop this one.
    pub(super) fn kept(&self, norad: u64, p: &passes::Pass) -> bool {
        let st = &self.s.sched;
        st.armed_index(norad, p).is_some() || (st.take_all || st.auto_sats.contains(&norad)) && !self.dismissed(norad, p)
    }

    /// The schedule takes this pass (armed, planned or under way): its button cancels it.
    pub(super) fn taken(&self, norad: u64, p: &passes::Pass) -> bool {
        let status = self.status(&SRow { norad, pass: *p });
        status == Some(Status::Running)
            || self.wanted(norad, p) && status.is_some_and(|s| !matches!(s, Status::Skipped(_)))
            || self.s.sched.armed_index(norad, p).is_some()
    }
}

pub(super) fn observer(cx: &PanelCtx<'_>) -> Option<Observer> {
    cx.station.position.map(|(la, lo)| Observer {
        lat_deg: la,
        lon_deg: lo,
        alt_km: cx.station.altitude_m / 1000.0,
    })
}

impl Panel for PassesPanel {
    fn id(&self) -> &'static str {
        "geo_passes"
    }
    fn title(&self) -> &str {
        "Satellite passes"
    }
    fn group(&self) -> PanelGroup {
        PanelGroup::Map
    }
    fn tick(&mut self, cx: &mut PanelCtx<'_>) {
        // the schedule, the pass under way and Doppler following run also while the window is closed
        let now = now_unix();
        let st = &self.s.sched;
        let wanted = now - self.shown_at < 3.0 || !st.armed.is_empty() || st.take_all || !st.auto_sats.is_empty();
        self.tle_tick(wanted, now);
        let picked = {
            let mut sh = self.sh.borrow_mut();
            sh.selected_sat = self.s.selected;
            sh.pick_sat.take()
        };
        if let Some(n) = picked {
            self.select(n);
        }
        self.sched_tick(cx, now);
        self.follow_tick(cx, now);
    }
    fn ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>) {
        self.window_ui(ui, cx);
    }
    fn window_size(&self) -> [f32; 2] {
        [1180.0, 760.0]
    }
    fn window_min_size(&self) -> [f32; 2] {
        [720.0, 520.0]
    }
    fn save(&self) -> Option<String> {
        serde_json::to_string(&self.s).ok()
    }
    fn load(&mut self, saved: &str) {
        if let Ok(mut s) = serde_json::from_str::<PassSettings>(saved) {
            // older settings held the built-in downlinks as if typed: the catalogue has them
            s.sched.upgrade();
            s.downlinks.retain(|d| !passes::DOWNLINKS.iter().any(|k| k.1 == d.0 && k.2 == d.1));
            self.s = s;
            self.reload();
        }
    }
}
