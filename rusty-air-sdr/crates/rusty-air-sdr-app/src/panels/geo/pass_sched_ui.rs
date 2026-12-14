// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Pass schedule section of the Satellite passes window: the settings of
//! OnAir's Follow and schedule page, the 24-hour timeline, the list of every
//! pass with Arm / Cancel and what the plan does with it, and Finished
//! passes. In the phone layout the list is one card per pass with
//! touch-sized buttons.

use super::pass_sched::{SRow, Status, compass, local_time, mm_ss};
use super::*;
use rusty_air_sdr_core::Hz;

/// Most passes in the list, and on a phone.
const MAX_LIST: usize = 120;
const MAX_PHONE: usize = 30;
/// Mode groups offered in the "Mode at AOS" list.
const SAT_GROUPS: &[&str] = &["Mobile & Data Satellites", "CubeSats & Small Sats", "Weather Sats - Low Rate", "Weather Sats - High Rate"];
/// Other modes offered there (voice and packet downlinks).
const OTHER_MODES: &[&str] = &["nfm", "fm", "aprs", "sstv", "usb", "cw"];

fn status_colour(ui: &Ui, s: Status) -> Color32 {
    match s {
        Status::Running | Status::Planned => Color32::from_rgb(90, 190, 100),
        Status::Trimmed => ui.visuals().warn_fg_color,
        Status::Skipped(_) => ui.visuals().error_fg_color,
    }
}

impl PassesPanel {
    /// The phone layout (the windows are sheets there).
    pub(super) fn phone(ui: &Ui) -> bool {
        crate::widgets::sheet::area(ui.ctx()).is_some()
    }

    /// Height of a button: touch-sized on a phone.
    pub(super) fn touch_h(&self, ui: &Ui) -> f32 {
        if Self::phone(ui) { crate::widgets::phone_bar::TOUCH_H } else { 0.0 }
    }

    /// The reminder before the next pass, or the pass under way with Stop.
    pub(super) fn banner_ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, now: f64) {
        let Some(text) = self.run.banner.clone() else { return };
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(ui.visuals().warn_fg_color, text);
            if self.run.runner.active() {
                let rec = if self.run.runner.recording_iq() { " Recording IQ." } else { "" };
                ui.label(rec);
                if ui.add(egui::Button::new("Stop this pass").min_size(Vec2::new(0.0, self.touch_h(ui)))).clicked() {
                    self.stop_pass(cx, now);
                }
            }
        });
    }

    pub(super) fn sched_ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, now: f64) {
        let _ = cx;
        egui::CollapsingHeader::new("Pass schedule").id_salt("geo-sched").default_open(true).show(ui, |ui| {
            self.sched_settings_ui(ui);
            self.timeline_ui(ui, now);
            self.sched_list_ui(ui, now);
            egui::CollapsingHeader::new("Finished passes").id_salt("geo-sched-done").show(ui, |ui| {
                if self.s.sched.history.is_empty() {
                    ui.weak("None yet.");
                }
                for l in self.s.sched.history.iter().rev() {
                    ui.label(l);
                }
            });
        });
    }

    fn sched_settings_ui(&mut self, ui: &mut Ui) {
        let mut dirty = false;
        let st = &mut self.s.sched;
        ui.horizontal_wrapped(|ui| {
            dirty |= ui
                .checkbox(&mut st.take_all, "Take every listed pass by itself")
                .on_hover_text("Takes every pass of the list (peak at least the chosen elevation, name filter), highest priority first. Overlapping passes are trimmed or skipped; a pass you armed always wins.")
                .changed();
            if st.take_all {
                dirty |= ui.checkbox(&mut st.take_over, "Also switch a running receiver").on_hover_text("A pass taken by itself may switch a receiver you run in another mode, and puts it back afterwards. Armed passes always do.").changed();
            }
            ui.checkbox(&mut st.record, "Record IQ during the passes").on_hover_text("Armed passes and passes taken by itself record IQ with the Recorder's format and folder.");
        });
        // one slider a line: a slider does not wrap to the next line on a phone
        dirty |= ui.add(egui::Slider::new(&mut st.horizon_deg, 0.0..=25.0).step_by(1.0).text("° horizon")).on_hover_text("Raise it for hills or buildings: AOS and LOS are worked out for this elevation.").changed();
        ui.add(egui::Slider::new(&mut st.notify_min, 0.0..=30.0).step_by(1.0).text("min reminder")).on_hover_text("A line at the top of this window this many minutes before the next planned pass (0: none).");
        ui.horizontal_wrapped(|ui| {
            dirty |= ui.checkbox(&mut st.keep_free, "Keep the SDR free every day").on_hover_text("No pass is planned in these hours (local time).").changed();
            if st.keep_free {
                dirty |= ui.add(egui::DragValue::new(&mut st.free_from).range(0..=23).prefix("from ").suffix(":00")).changed();
                dirty |= ui.add(egui::DragValue::new(&mut st.free_to).range(0..=24).prefix("to ").suffix(":00")).changed();
            }
        });
        let sel = self.s.selected;
        let following = st.follow.is_some();
        ui.horizontal_wrapped(|ui| {
            let mut on = following;
            let name = match (st.follow, sel) {
                (Some(n), _) | (None, Some(n)) => self.sh.borrow().sats.iter().find(|s| s.norad == n).map_or_else(|| format!("#{n}"), |s| s.name.clone()),
                _ => "the selected satellite".into(),
            };
            if ui
                .add_enabled(following || sel.is_some(), egui::Checkbox::new(&mut on, format!("Follow {name}")))
                .on_hover_text("Every pass of this satellite, as long as this is ticked. To take one pass, arm it instead.")
                .changed()
            {
                st.follow = if on { sel } else { None };
                dirty = true;
            }
            ui.add_enabled_ui(following, |ui| {
                dirty |= ui.checkbox(&mut st.follow_start, "Auto start at AOS, stop at LOS").changed();
                dirty |= ui.checkbox(&mut st.follow_record, "Auto record IQ").changed();
            });
        });
        if let Some(norad) = sel {
            ui.horizontal_wrapped(|ui| {
                ui.label("Mode at AOS");
                let mut mode = st.mode(norad);
                if mode_combo(ui, &mut mode) {
                    st.modes.retain(|m| m.0 != norad);
                    st.modes.push((norad, mode));
                }
                ui.label("Priority");
                let mut p = st.priority(norad);
                if ui.add(egui::DragValue::new(&mut p).range(0..=9)).on_hover_text("Higher wins when passes overlap.").changed() {
                    st.priorities.retain(|x| x.0 != norad);
                    st.priorities.push((norad, p));
                    dirty = true;
                }
            });
        }
        if dirty {
            self.run.plan_dirty = true;
        }
    }

    fn list_rows(&self, now: f64) -> Vec<SRow> {
        let find = self.find.trim().to_lowercase();
        let sh = self.sh.borrow();
        self.run
            .rows
            .iter()
            .filter(|r| r.pass.los > now && (r.pass.max_el_deg >= self.s.min_peak_deg || self.s.sched.armed_index(r.norad, &r.pass).is_some()))
            .filter(|r| find.is_empty() || sh.sats.iter().any(|s| s.norad == r.norad && s.name.to_lowercase().contains(&find)))
            .take(MAX_LIST)
            .copied()
            .collect()
    }

    fn starts(r: &SRow, now: f64) -> String {
        if r.pass.aos <= now {
            format!("now, {} left", mm_ss(r.pass.los - now))
        } else if r.pass.aos - now < 3600.0 {
            format!("in {}", mm_ss(r.pass.aos - now))
        } else {
            local_time(r.pass.aos, now)
        }
    }

    fn sched_list_ui(&mut self, ui: &mut Ui, now: f64) {
        let rows = self.list_rows(now);
        if rows.is_empty() {
            ui.weak(if self.run.rows.is_empty() {
                "No passes: the schedule lists the satellites with a downlink frequency (select one and type its downlink)."
            } else {
                "No passes match the elevation and the name filter in the next two days."
            });
            return;
        }
        ui.weak("Times are local. Arm a pass to take it: at the rise the receiver starts, sets the mode, follows the Doppler shift and records.");
        let narrow = ui.available_width() < 600.0;
        let mut act: Option<(SRow, bool)> = None;
        if Self::phone(ui) {
            // the sheet scrolls already: the cards without a scroll area of their own
            for r in rows.iter().take(MAX_PHONE) {
                self.pass_card(ui, r, now, &mut act);
            }
        } else {
            egui::ScrollArea::vertical().id_salt("geo-sched-list").max_height(300.0).show(ui, |ui| {
                if narrow {
                    for r in &rows {
                        self.pass_card(ui, r, now, &mut act);
                    }
                } else {
                    egui::Grid::new("geo-sched-grid").striped(true).show(ui, |ui| {
                        for h in ["Satellite", "Starts", "Max el", "Length", "Direction", "Downlink", "Mode", "", ""] {
                            ui.strong(h);
                        }
                        ui.end_row();
                        for r in &rows {
                            self.pass_row(ui, r, now, &mut act);
                        }
                    });
                }
            });
        }
        if let Some((r, arm)) = act {
            if arm {
                self.arm(r.norad, &r.pass);
            } else {
                self.disarm(r.norad, &r.pass);
            }
        }
    }

    fn row_facts(&self, r: &SRow) -> (String, String, String) {
        let name = self.sat_name(r.norad);
        let f: Hz = self.downlink(r.norad).unwrap_or(0.0);
        let mode = self.s.sched.mode(r.norad);
        let mode = if mode.is_empty() { "mode kept".to_owned() } else { rusty_air_sdr_modes::registry::lookup(&mode).map_or(mode, |d| d.info.name.to_owned()) };
        (name, format!("{:.3} MHz", f / 1e6), mode)
    }

    fn arm_button(&self, ui: &mut Ui, r: &SRow, act: &mut Option<(SRow, bool)>) {
        let armed = self.s.sched.armed_index(r.norad, &r.pass).is_some();
        let b = egui::Button::new(if armed { "Cancel" } else { "Arm" }).min_size(Vec2::new(if Self::phone(ui) { 88.0 } else { 0.0 }, self.touch_h(ui)));
        let tip = if armed { "Take this pass off the schedule" } else { "Track and record this pass: at the rise the receiver tunes, sets the mode, follows the Doppler shift and records" };
        if ui.add(b).on_hover_text(tip).clicked() {
            *act = Some((*r, !armed));
        }
    }

    fn status_label(&self, ui: &mut Ui, r: &SRow) {
        match self.status(r) {
            Some(s) => {
                ui.colored_label(status_colour(ui, s), s.text());
            }
            None => {
                ui.label("");
            }
        }
    }

    fn pass_row(&self, ui: &mut Ui, r: &SRow, now: f64, act: &mut Option<(SRow, bool)>) {
        let (name, f, mode) = self.row_facts(r);
        if r.pass.aos <= now {
            ui.colored_label(Color32::from_rgb(90, 190, 100), name);
        } else {
            ui.label(name);
        }
        ui.label(Self::starts(r, now));
        ui.label(format!("{:.0}°", r.pass.max_el_deg));
        ui.label(mm_ss(r.pass.duration()));
        ui.label(format!("{} > {}", compass(r.pass.aos_az_deg), compass(r.pass.los_az_deg)));
        ui.label(f);
        ui.label(mode);
        self.arm_button(ui, r, act);
        self.status_label(ui, r);
        ui.end_row();
    }

    fn pass_card(&self, ui: &mut Ui, r: &SRow, now: f64, act: &mut Option<(SRow, bool)>) {
        let (name, f, mode) = self.row_facts(r);
        ui.horizontal(|ui| {
            self.arm_button(ui, r, act);
            ui.vertical(|ui| {
                ui.strong(name);
                ui.label(format!("{}  max {:.0}°  {}  {} > {}", Self::starts(r, now), r.pass.max_el_deg, mm_ss(r.pass.duration()), compass(r.pass.aos_az_deg), compass(r.pass.los_az_deg)));
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!("{f}  {mode}"));
                    self.status_label(ui, r);
                });
            });
        });
        ui.separator();
    }
}

/// The "Mode at AOS" list: keep the mode, the satellite groups and a few
/// voice and packet modes. True when the user picked one.
fn mode_combo(ui: &mut Ui, mode: &mut String) -> bool {
    use rusty_air_sdr_modes::registry;
    let shown = if mode.is_empty() { "Keep the mode".to_owned() } else { registry::lookup(mode).map_or_else(|| mode.clone(), |d| d.info.name.to_owned()) };
    let mut picked = false;
    egui::ComboBox::from_id_salt("geo-sched-mode").selected_text(shown).height(320.0).show_ui(ui, |ui| {
        if ui.selectable_label(mode.is_empty(), "Keep the mode").clicked() {
            mode.clear();
            picked = true;
        }
        let others = OTHER_MODES.iter().filter_map(|m| registry::get(rusty_air_sdr_core::ModeId(m)));
        let sats = registry::all().iter().filter(|d| SAT_GROUPS.contains(&d.info.group));
        for d in others.chain(sats) {
            if ui.selectable_label(mode == d.info.id.0, format!("{}  ({})", d.info.name, d.info.group)).clicked() {
                *mode = d.info.id.0.to_owned();
                picked = true;
            }
        }
    });
    picked
}
