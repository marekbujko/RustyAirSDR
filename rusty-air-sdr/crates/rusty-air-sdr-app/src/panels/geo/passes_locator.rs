// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Satellite passes with Doppler. The sky plot and the armed pass are in
//! `pass_sky.rs`.

use super::*;

/// Most satellites in the table (each row needs the position of now).
const MAX_ROWS: usize = 200;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub(super) struct PassSettings {
    /// The elements the user loaded (TLE text), kept with the settings.
    tle_text: String,
    pub(super) min_peak_deg: f64,
    hours: f64,
    /// Downlink frequency per NORAD number, Hz.
    downlinks: Vec<(u64, f64)>,
    on_map: Vec<u64>,
    pub(super) selected: Option<u64>,
    /// The last download from Celestrak (replaced by the next one).
    pub(super) tle_dl: String,
    /// Download the elements by itself once a day.
    pub(super) auto_tle: bool,
    /// Unix seconds of the last good download and of the last try (0: never).
    pub(super) tle_ok: f64,
    pub(super) tle_try: f64,
    pub(super) sched: SchedSettings,
}

impl Default for PassSettings {
    fn default() -> Self {
        PassSettings {
            tle_text: String::new(),
            min_peak_deg: 10.0,
            hours: 24.0,
            downlinks: passes::DOWNLINKS.iter().map(|d| (d.1, d.2)).collect(),
            on_map: Vec::new(),
            selected: None,
            tle_dl: String::new(),
            auto_tle: true,
            tle_ok: 0.0,
            tle_try: 0.0,
            sched: SchedSettings::default(),
        }
    }
}

pub(super) struct PassesPanel {
    pub(super) sh: SharedRc,
    pub(super) s: PassSettings,
    paste: String,
    pub(super) list: Vec<passes::Pass>,
    pub(super) list_for: Option<(u64, f64, f64, f64)>,
    pub(super) follower: Option<DopplerFollower>,
    pub(super) message: String,
    /// The schedule and the pass under way.
    pub(super) run: SchedRun,
    pub(super) dl: TleDownload,
    /// The pass of the list that the sky plot shows.
    pub(super) pick: usize,
    /// The sky track of that pass, and the pass it is for.
    pub(super) sky: Vec<(f64, f64)>,
    pub(super) sky_for: Option<(u64, f64)>,
    /// Only the satellites whose name has this text are listed.
    pub(super) find: String,
    /// When the window was last drawn (the daily download waits for it).
    shown_at: f64,
}

impl PassesPanel {
    pub(super) fn new(sh: SharedRc) -> Self {
        PassesPanel {
            sh,
            s: PassSettings::default(),
            paste: String::new(),
            list: Vec::new(),
            list_for: None,
            follower: None,
            message: String::new(),
            run: SchedRun::default(),
            dl: TleDownload::default(),
            pick: 0,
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

    /// The satellites that the table lists: the name has the text of the
    /// search box. At most [`MAX_ROWS`], and the selected one always.
    pub(super) fn listed(&self, sats: Vec<(u64, String, f64, f64)>) -> Vec<(u64, String, f64, f64)> {
        let find = self.find.trim().to_lowercase();
        let mut n = 0;
        sats.into_iter()
            .filter(|s| {
                let hit = find.is_empty() || s.1.to_lowercase().contains(&find);
                n += usize::from(hit);
                (hit && n <= MAX_ROWS) || self.s.selected == Some(s.0)
            })
            .collect()
    }

    pub(super) fn downlink(&self, norad: u64) -> Option<f64> {
        self.s.downlinks.iter().find(|d| d.0 == norad).map(|d| d.1)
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
        let wanted = now - self.shown_at < 3.0 || !st.armed.is_empty() || st.take_all || st.follow.is_some();
        self.tle_tick(wanted, now);
        self.sched_tick(cx, now);
        if self.run.runner.active() {
            return;
        }
        let (Some(f), Some(o), Some(sel)) = (self.follower.as_mut(), observer(cx), self.s.selected)
        else {
            return;
        };
        let sh = self.sh.borrow();
        let Some(s) = sh.sats.iter().find(|s| s.norad == sel) else {
            return;
        };
        let now = now_unix();
        if passes::look_at(s, &o, now).is_some_and(|l| l.el_deg > -1.0)
            && let Some(hz) = f.step(s, &o, now)
        {
            cx.tune(Some(hz - cx.offset), None);
        }
    }
    fn ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>) {
        let now = now_unix();
        self.shown_at = now;
        if let Some(area) = crate::widgets::sheet::area(ui.ctx()) {
            // a finger needs taller buttons and boxes; the text wraps at the screen's width
            ui.spacing_mut().interact_size.y = crate::widgets::phone_bar::TOUCH_H;
            ui.set_max_width(crate::widgets::sheet::content_size(area).x - 24.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        }
        self.banner_ui(ui, cx, now);
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!self.dl.busy(), egui::Button::new("Download from Celestrak")).on_hover_text(pass_tle::SOURCES.join("\n")).clicked() {
                self.start_download(now);
            }
            ui.checkbox(&mut self.s.auto_tle, "Automatic update").on_hover_text("Downloads the elements again once a day, only while this window is open or the schedule has a pass to take.");
            if self.s.tle_ok > 0.0 {
                ui.weak(format!("downloaded {} ago", age_text(now - self.s.tle_ok)));
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open TLE file…").clicked()
                && let Some(p) = crate::filedlg::FileDialog::new()
                    .add_filter("Elements", &["txt", "tle", "3le"])
                    .pick_file()
            {
                match std::fs::read(&p) {
                    Ok(b) if b.len() <= 8_000_000 => self.load_text(&String::from_utf8_lossy(&b)),
                    Ok(_) => self.message = "The file is too large.".into(),
                    Err(e) => self.message = e.to_string(),
                }
            }
            ui.label(&self.message);
        });
        ui.collapsing("Paste elements", |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut self.paste)
                    .desired_rows(3)
                    .hint_text("Name\n1 25544U ...\n2 25544 ..."),
            );
            if ui.button("Read").clicked() {
                let t = std::mem::take(&mut self.paste);
                self.load_text(&t);
            }
        });
        let Some(o) = observer(cx) else {
            ui.label("Set the station position (Station… in the top bar) to see passes.");
            return;
        };
        let sats: Vec<(u64, String, f64, f64)> = {
            let sh = self.sh.borrow();
            sh.sats
                .iter()
                .map(|s| {
                    (
                        s.norad,
                        s.name.clone(),
                        passes::tle_age_days(s, now),
                        s.period_min(),
                    )
                })
                .collect()
        };
        if sats.is_empty() {
            ui.label("No elements loaded. Open a TLE file (for example from celestrak.org) or paste the lines.");
            return;
        }
        let total = sats.len();
        let sats = self.listed(sats);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.find).hint_text("find a satellite (name)").desired_width(200.0));
            if sats.len() < total {
                ui.weak(format!("{} of {total} satellites shown", sats.len()));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Peak at least");
            ui.add(
                egui::DragValue::new(&mut self.s.min_peak_deg)
                    .range(0.0..=90.0)
                    .suffix("°"),
            );
            ui.label("Next");
            ui.add(
                egui::DragValue::new(&mut self.s.hours)
                    .range(1.0..=240.0)
                    .suffix(" h"),
            );
        });
        let phone = Self::phone(ui);
        egui::CollapsingHeader::new("Satellites").id_salt("geo-sats-head").default_open(!phone).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("geo-sats")
            .max_height(140.0)
            .show(ui, |ui| {
                egui::Grid::new("geo-sat-grid")
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("Satellite");
                        ui.strong("Az");
                        ui.strong("El");
                        if !phone {
                            ui.strong("Elements");
                        }
                        ui.strong("Map");
                        ui.end_row();
                        let sh = self.sh.borrow();
                        for (norad, name, age, _) in &sats {
                            let s = sh.sats.iter().find(|s| s.norad == *norad);
                            let look = s.and_then(|s| passes::look_at(s, &o, now));
                            if ui
                                .selectable_label(self.s.selected == Some(*norad), name)
                                .clicked()
                            {
                                self.s.selected = Some(*norad);
                                self.follower = None;
                                self.list_for = None;
                                self.pick = 0;
                            }
                            match look {
                                Some(l) => {
                                    ui.label(format!("{:.0}°", l.az_deg));
                                    ui.label(format!("{:.0}°", l.el_deg));
                                }
                                None => {
                                    ui.label("--");
                                    ui.label("--");
                                }
                            }
                            let fresh = passes::tle_freshness(*age);
                            if !phone {
                                ui.label(format!("{age:.1} d ({fresh:?})"));
                            }
                            let mut on = self.s.on_map.contains(norad);
                            if crate::widgets::named_checkbox(ui, &mut on, &format!("Show {norad} on the map")).changed() {
                                self.s.on_map.retain(|n| n != norad);
                                if on {
                                    self.s.on_map.push(*norad);
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
        });
        self.sh.borrow_mut().sats_on_map = self.s.on_map.iter().copied().collect();
        self.sched_ui(ui, cx, now);
        let Some(sel) = self.s.selected else { return };
        let key = (sel, self.s.min_peak_deg, self.s.hours, (now / 60.0).floor());
        if self.list_for != Some(key) {
            let sh = self.sh.borrow();
            self.list = sh
                .sats
                .iter()
                .find(|s| s.norad == sel)
                .map(|s| {
                    passes::find_passes_peak(
                        s,
                        &o,
                        now,
                        now + self.s.hours * 3600.0,
                        0.0,
                        self.s.min_peak_deg,
                    )
                })
                .unwrap_or_default();
            self.list_for = Some(key);
        }
        ui.separator();
        let mut f = self.downlink(sel).unwrap_or(0.0) / 1e6;
        ui.horizontal(|ui| {
            ui.label("Downlink");
            if ui
                .add(
                    egui::DragValue::new(&mut f)
                        .range(0.0..=100_000.0)
                        .speed(0.001)
                        .max_decimals(6)
                        .suffix(" MHz"),
                )
                .changed()
            {
                self.s.downlinks.retain(|d| d.0 != sel);
                if f > 0.0 {
                    self.s.downlinks.push((sel, f * 1e6));
                }
                self.follower = None;
            }
        });
        if f > 0.0 {
            let sh = self.sh.borrow();
            if let Some(l) = sh
                .sats
                .iter()
                .find(|s| s.norad == sel)
                .and_then(|s| passes::look_at(s, &o, now))
            {
                let d = passes::doppler_hz(f * 1e6, l.range_rate_kms);
                ui.label(format!(
                    "Now: azimuth {:.1}°, elevation {:.1}°, range {:.0} km, Doppler {:+.0} Hz",
                    l.az_deg, l.el_deg, l.range_km, d
                ));
            }
            drop(sh);
            let mut on = self.follower.is_some();
            if ui
                .checkbox(&mut on, "Follow the Doppler shift now")
                .on_hover_text("Retunes the radio while the satellite is up (without the schedule).")
                .changed()
            {
                self.follower = on.then(|| DopplerFollower::new(f * 1e6, 150.0));
            }
            if ui.button("Tune to the downlink").clicked() {
                cx.tune(Some(f * 1e6), Some(0.0));
            }
        }
        self.sky_ui(ui, &o, now);
        ui.label("Passes (UTC):");
        egui::ScrollArea::vertical()
            .id_salt("geo-passes")
            .max_height(170.0)
            .show(ui, |ui| {
                egui::Grid::new("geo-pass-grid")
                    .striped(true)
                    .show(ui, |ui| {
                        let heads: &[&str] = if phone { &["Rise", "Max el", "Length"] } else { &["Rise", "Peak", "Set", "Max el", "Rise az", "Set az", "Length"] };
                        for h in heads {
                            ui.strong(*h);
                        }
                        ui.end_row();
                        for (i, p) in self.list.iter().enumerate() {
                            let day = ((p.aos - now) / 86400.0).floor();
                            let tag = if day >= 1.0 {
                                format!(" +{day:.0}d")
                            } else {
                                String::new()
                            };
                            if ui.selectable_label(i == self.pick, format!("{}{tag}", utc_hms(p.aos))).on_hover_text("Show this pass on the sky plot").clicked() {
                                self.pick = i;
                            }
                            if !phone {
                                ui.label(utc_hms(p.tca));
                                ui.label(utc_hms(p.los));
                            }
                            ui.label(format!("{:.0}°", p.max_el_deg));
                            if !phone {
                                ui.label(format!("{:.0}°", p.aos_az_deg));
                                ui.label(format!("{:.0}°", p.los_az_deg));
                            }
                            ui.label(format!("{:.0} min", p.duration() / 60.0));
                            ui.end_row();
                        }
                    });
            });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(1));
    }
    fn save(&self) -> Option<String> {
        serde_json::to_string(&self.s).ok()
    }
    fn load(&mut self, saved: &str) {
        if let Ok(s) = serde_json::from_str::<PassSettings>(saved) {
            self.s = s;
            self.reload();
        }
    }
}
