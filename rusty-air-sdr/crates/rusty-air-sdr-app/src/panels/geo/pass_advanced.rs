// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Advanced page of the Satellite passes window (OnAir's TLE data,
//! Follow and schedule and Finished passes pages): where the orbits come
//! from, the schedule settings with the priority of each group, the
//! downlink, mode and Doppler following of the selected satellite, and the
//! passes taken so far.

use super::pass_catalog::{GROUPS, group_colour};
use super::*;

impl PassesPanel {
    pub(super) fn advanced_ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, now: f64) {
        ui.heading("Orbit data (TLE)");
        self.tle_ui(ui, now);
        ui.separator();
        ui.heading("Follow and schedule");
        self.sched_settings_ui(ui);
        self.groups_ui(ui);
        ui.separator();
        ui.heading("Selected satellite");
        self.selected_ui(ui, cx, now);
        ui.separator();
        ui.heading("Finished passes");
        if self.s.sched.history.is_empty() {
            ui.weak("None yet.");
        }
        for l in self.s.sched.history.iter().rev() {
            ui.label(l);
        }
    }

    /// Tune to a satellite now (the Tune buttons): its mode, its downlink
    /// with the Doppler shift of now, then Doppler following while it is up.
    /// Nothing is armed or recorded, and the receiver is not started.
    pub(super) fn tune_to(&mut self, cx: &mut PanelCtx<'_>, norad: u64, now: f64) {
        let name = self.sat_name(norad);
        let Some(hz) = self.downlink_of(norad, &name) else {
            self.message = format!("No downlink known for {name}: type it under Advanced.");
            return;
        };
        if self.run.runner.active() {
            self.message = "A scheduled pass is under way: stop it first.".into();
            return;
        }
        let mode = self.mode_of(norad);
        if !mode.is_empty()
            && mode != cx.mode.0
            && let Some(d) = rusty_air_sdr_modes::registry::lookup(&mode)
        {
            cx.set_mode(d.info.id);
        }
        let dop = observer(cx).and_then(|o| {
            let sh = self.sh.borrow();
            let s = sh.sats.iter().find(|s| s.norad == norad)?;
            passes::look_at(s, &o, now).filter(|l| l.el_deg > -1.0).map(|l| passes::doppler_hz(hz, l.range_rate_kms))
        });
        cx.tune(Some(hz + dop.unwrap_or(0.0)), Some(0.0));
        if self.s.selected != Some(norad) {
            self.s.selected = Some(norad);
            self.list_for = None;
        }
        self.follower = Some(DopplerFollower::new(hz, 150.0));
        self.follow_hz = Some(hz + dop.unwrap_or(0.0));
        self.message = format!("Tuned to {name}, {:.4} MHz.", hz / 1e6);
    }

    fn tle_ui(&mut self, ui: &mut Ui, now: f64) {
        let h = self.touch_h(ui);
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!self.dl.busy(), egui::Button::new("Download from Celestrak").min_size(Vec2::new(0.0, h))).clicked() {
                self.start_download(now);
            }
            ui.checkbox(&mut self.s.auto_tle, "Automatic update").on_hover_text("Downloads the orbits again once a day, only while this window is open or the schedule has a pass to take.");
            if self.s.tle_ok > 0.0 {
                ui.weak(format!("last download {} ago", age_text(now - self.s.tle_ok)));
            }
        });
        ui.weak(format!("Celestrak lists: {}", pass_tle::NAMES.join(", ")));
        ui.horizontal_wrapped(|ui| {
            let clicked = ui.add(egui::Button::new("Open TLE file…").min_size(Vec2::new(0.0, h))).clicked();
            if let Some(p) = crate::filedlg::read_file("tle", clicked, || crate::filedlg::FileDialog::new().add_filter("Elements", &["txt", "tle", "3le"])) {
                match std::fs::read(&p) {
                    Ok(b) if b.len() <= 8_000_000 => self.load_text(&String::from_utf8_lossy(&b)),
                    Ok(_) => self.message = "The file is too large.".into(),
                    Err(e) => self.message = e.to_string(),
                }
            }
            ui.label(&self.message);
        });
        ui.label("Paste elements (name line, then lines 1 and 2):");
        ui.add(egui::TextEdit::multiline(&mut self.paste).desired_rows(3).desired_width(f32::INFINITY).hint_text("Name\n1 25544U ...\n2 25544 ..."));
        if ui.add(egui::Button::new("Read").min_size(Vec2::new(0.0, h))).clicked() {
            let t = std::mem::take(&mut self.paste);
            self.load_text(&t);
        }
    }

    /// Show and priority of each group.
    fn groups_ui(&mut self, ui: &mut Ui) {
        ui.label("Groups: shown in the list and the table, and which wins when passes overlap (higher wins).");
        let mut dirty = false;
        egui::Grid::new("geo-groups").striped(true).show(ui, |ui| {
            for (g, name) in GROUPS.iter().enumerate() {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, group_colour(g));
                    dirty |= ui.checkbox(&mut self.s.show[g], *name).changed();
                });
                dirty |= ui.add(egui::DragValue::new(&mut self.s.prio[g]).range(0..=9).prefix("priority ")).changed();
                ui.end_row();
            }
        });
        if dirty {
            self.run.plan_dirty = true;
            self.run.rows_changed();
        }
    }

    /// The downlink (typed over the catalogue's), Doppler following by hand
    /// and Tune for the selected satellite.
    fn selected_ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, now: f64) {
        let Some(sel) = self.s.selected else {
            ui.weak("Select a satellite in the list or the table.");
            return;
        };
        ui.strong(self.sat_name(sel));
        let mut f = self.downlink(sel).unwrap_or(0.0) / 1e6;
        ui.horizontal_wrapped(|ui| {
            ui.label("Downlink");
            if ui.add(egui::DragValue::new(&mut f).range(0.0..=100_000.0).speed(0.001).max_decimals(6).suffix(" MHz")).changed() {
                self.s.downlinks.retain(|d| d.0 != sel);
                self.s.downlinks.push((sel, f * 1e6));
                self.follower = None;
                self.run.plan_dirty = true;
                self.run.rows_changed();
            }
            if self.s.downlinks.iter().any(|d| d.0 == sel) && ui.button("Use the known one").on_hover_text("Forget the typed frequency").clicked() {
                self.s.downlinks.retain(|d| d.0 != sel);
                self.run.rows_changed();
            }
        });
        if f <= 0.0 {
            return;
        }
        if let Some(o) = observer(cx) {
            let sh = self.sh.borrow();
            if let Some(l) = sh.sats.iter().find(|s| s.norad == sel).and_then(|s| passes::look_at(s, &o, now)) {
                ui.label(format!("Now: azimuth {:.1}°, elevation {:.1}°, range {:.0} km, Doppler {:+.0} Hz", l.az_deg, l.el_deg, l.range_km, passes::doppler_hz(f * 1e6, l.range_rate_kms)));
            }
        }
        ui.horizontal_wrapped(|ui| {
            let mut on = self.follower.is_some();
            if ui.checkbox(&mut on, "Follow the Doppler shift now").on_hover_text("Retunes the radio while the satellite is up (without the schedule).").changed() {
                self.follower = on.then(|| DopplerFollower::new(f * 1e6, 150.0));
                self.follow_hz = None;
            }
            if ui.add(egui::Button::new("Tune to the downlink").min_size(Vec2::new(0.0, self.touch_h(ui)))).clicked() {
                cx.tune(Some(f * 1e6), Some(0.0));
            }
        });
    }
}
