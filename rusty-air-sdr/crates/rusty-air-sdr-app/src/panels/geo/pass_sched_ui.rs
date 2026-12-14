// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The table of passes of the Satellite passes window (every pass of the
//! listed satellites with its quality, Arm / Cancel and what the plan does
//! with it) and the settings of OnAir's Follow and schedule page. In the
//! phone layout the table is one card per pass with touch-sized buttons.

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

/// What a button of the table asks for.
#[derive(Clone, Copy)]
enum Act {
    Arm,
    Disarm,
    Tune,
}

pub(super) const TUNE_TIP: &str = "Tune to this satellite now: sets its mode and downlink and follows the Doppler shift while it is up. Nothing is armed or recorded; the receiver is not started.";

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

    pub(super) fn sched_settings_ui(&mut self, ui: &mut Ui) {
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
            let (mut mode, mut p) = (self.mode_of(norad), self.priority_of(norad));
            let st = &mut self.s.sched;
            ui.horizontal_wrapped(|ui| {
                ui.label("Mode at AOS");
                if mode_combo(ui, &mut mode) {
                    st.modes.retain(|m| m.0 != norad);
                    st.modes.push((norad, mode));
                }
                ui.label("Priority");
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

    pub(super) fn table_ui(&mut self, ui: &mut Ui, o: &Observer, now: f64) {
        let rows = self.list_rows(now);
        if rows.is_empty() {
            ui.weak(if self.run.rows.is_empty() {
                "No passes: the table lists the satellites of the shown groups that have a known downlink (turn on more groups with the chips, or type a downlink under Advanced)."
            } else {
                "No passes match the elevation and the name filter in the next two days."
            });
            return;
        }
        ui.weak("Times are local. Arm a pass to take it: at the rise the receiver starts, sets the mode, follows the Doppler shift and records.");
        if self.s.sched.take_all {
            ui.colored_label(ui.visuals().warn_fg_color, "\"Take every listed pass\" is on (Advanced): passes marked \"auto\" are taken by themselves. Skipping one lets the next overlapping pass take its place.");
        }
        let narrow = ui.available_width() < 600.0;
        let mut act: Option<(SRow, Act)> = None;
        let mut focus: Option<SRow> = None;
        let max_h = (ui.available_height() - 70.0).max(220.0);
        if Self::phone(ui) {
            // the sheet scrolls already: the cards without a scroll area of their own
            for r in rows.iter().take(MAX_PHONE) {
                self.pass_card(ui, r, o, now, &mut act, &mut focus);
            }
        } else {
            egui::ScrollArea::vertical().id_salt("geo-sched-list").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                if narrow {
                    for r in &rows {
                        self.pass_card(ui, r, o, now, &mut act, &mut focus);
                    }
                } else {
                    egui::Grid::new("geo-sched-grid").striped(true).min_col_width(40.0).show(ui, |ui| {
                        for h in ["Satellite", "Quality", "Starts", "Max el", "Length", "Direction", "Downlink", "Mode", "Arm / Tune", ""] {
                            ui.strong(h);
                        }
                        ui.end_row();
                        for r in &rows {
                            self.pass_row(ui, r, o, now, &mut act, &mut focus);
                        }
                    });
                }
            });
        }
        if let Some(r) = focus {
            self.focus_row(r);
        }
        match act {
            Some((r, Act::Arm)) => self.arm(r.norad, &r.pass),
            Some((r, Act::Disarm)) => self.disarm(r.norad, &r.pass),
            Some((r, Act::Tune)) => self.tune_req = Some(r.norad),
            None => {}
        }
    }

    fn row_facts(&self, r: &SRow) -> (String, String, String) {
        let name = self.sat_name(r.norad);
        let f: Hz = self.downlink_of(r.norad, &name).unwrap_or(0.0);
        let label = self.link_of(r.norad, &name).map_or(String::new(), |l| format!("{} ", l.label));
        let mode = self.mode_of(r.norad);
        let mode = if mode.is_empty() { "mode kept".to_owned() } else { rusty_air_sdr_modes::registry::lookup(&mode).map_or(mode, |d| d.info.name.to_owned()) };
        (name, format!("{label}{:.3} MHz", f / 1e6), mode)
    }

    /// The satellite's name in its group's colour (green while it is up);
    /// a click shows the pass in the next-pass panel.
    fn name_button(&self, ui: &mut Ui, r: &SRow, name: &str, now: f64, focus: &mut Option<SRow>) {
        let g = Self::group_of(r.norad, name);
        let (rc, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().circle_filled(rc.center(), 4.0, pass_catalog::group_colour(g));
        let mut t = egui::RichText::new(name);
        if r.pass.aos <= now {
            t = t.color(Color32::from_rgb(90, 190, 100));
        }
        let on = self.next_pass(now).is_some_and(|f| f.norad == r.norad && f.pass.aos == r.pass.aos);
        if ui.selectable_label(on, t).on_hover_text("Show this pass on the map and the sky plot").clicked() {
            *focus = Some(*r);
        }
    }

    fn arm_button(&self, ui: &mut Ui, r: &SRow, act: &mut Option<(SRow, Act)>) {
        let taken = self.taken(r.norad, &r.pass);
        let by_hand = self.s.sched.armed_index(r.norad, &r.pass).is_some();
        let w = if Self::phone(ui) { 88.0 } else { 0.0 };
        let h = self.touch_h(ui);
        // Arm over Tune on a phone (the card stays narrow), side by side on a desktop
        let layout = if Self::phone(ui) { egui::Layout::top_down(egui::Align::Min) } else { egui::Layout::left_to_right(egui::Align::Center) };
        ui.with_layout(layout, |ui| {
            // armed by you: Cancel; taken by "every listed pass" or a followed satellite: Skip
            let (label, tip) = match (by_hand, taken) {
                (true, _) => ("Cancel", "You armed this pass: take it off the schedule (stops it if it is under way)"),
                (false, true) => ("Skip", "Not armed by you: \"Take every listed pass\" (or Follow) takes it by itself. Skip it (stops it if it is under way)."),
                _ => ("Arm", "Track and record this pass: at the rise the receiver tunes, sets the mode, follows the Doppler shift and records"),
            };
            if ui.add(egui::Button::new(label).min_size(Vec2::new(w, h))).on_hover_text(tip).clicked() {
                *act = Some((*r, if taken { Act::Disarm } else { Act::Arm }));
            }
            if ui.add(egui::Button::new("Tune").min_size(Vec2::new(w, h))).on_hover_text(TUNE_TIP).clicked() {
                *act = Some((*r, Act::Tune));
            }
        });
    }

    fn status_label(&self, ui: &mut Ui, r: &SRow) {
        match self.status(r) {
            Some(s) => {
                let auto = matches!(s, Status::Planned | Status::Trimmed) && self.s.sched.armed_index(r.norad, &r.pass).is_none();
                let text = if auto { format!("{} (auto)", s.text()) } else { s.text().to_owned() };
                ui.colored_label(status_colour(ui, s), text).on_hover_text(if auto { "Taken by \"Take every listed pass\" or Follow, not armed by you" } else { "" });
            }
            None if self.dismissed(r.norad, &r.pass) => {
                ui.weak("skipped by you").on_hover_text("You cancelled or skipped this pass: it is not taken. Arm it to take it again.");
            }
            None => {
                ui.label("");
            }
        }
    }

    fn pass_row(&self, ui: &mut Ui, r: &SRow, o: &Observer, now: f64, act: &mut Option<(SRow, Act)>, focus: &mut Option<SRow>) {
        let (name, f, mode) = self.row_facts(r);
        ui.horizontal(|ui| self.name_button(ui, r, &name, now, focus));
        let (q, why) = self.quality(r, o);
        super::pass_sky::stars(ui, q).on_hover_text(why);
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

    fn pass_card(&self, ui: &mut Ui, r: &SRow, o: &Observer, now: f64, act: &mut Option<(SRow, Act)>, focus: &mut Option<SRow>) {
        let (name, f, mode) = self.row_facts(r);
        let (q, _) = self.quality(r, o);
        ui.horizontal(|ui| {
            self.arm_button(ui, r, act);
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    self.name_button(ui, r, &name, now, focus);
                    super::pass_sky::stars(ui, q);
                });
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
