// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The layout of the Satellite passes window, as OnAir's Passes window: a
//! header (receiver position, orbit age, Update orbits, Hide map,
//! Advanced), then the satellite list, the world map and the next pass side
//! by side, the filters and the satellites overhead now, the table of passes
//! and the 24-hour timeline. A narrower window puts the satellite list
//! under the table; a phone stacks everything. The Advanced page (orbit
//! data, follow and schedule, finished passes) is in `pass_advanced.rs`.

use super::pass_catalog::{ANTENNAS, GROUPS, group_colour};
use super::*;

/// Height of the row of the map and the next pass.
const TOP_H: f32 = 340.0;
const LIST_W: f32 = 230.0;
const NEXT_W: f32 = 310.0;
/// Most satellites in the list on the left.
const MAX_LIST: usize = 300;

impl PassesPanel {
    pub(super) fn window_ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>) {
        let now = now_unix();
        self.shown_at = now;
        let phone = Self::phone(ui);
        if let Some(area) = crate::widgets::sheet::area(ui.ctx()) {
            // a finger needs taller buttons and boxes; the text wraps at the screen's width
            ui.spacing_mut().interact_size.y = crate::widgets::phone_bar::TOUCH_H;
            ui.set_max_width(crate::widgets::sheet::content_size(area).x - 34.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        }
        self.header_ui(ui, cx, now);
        self.banner_ui(ui, cx, now);
        ui.separator();
        if self.advanced {
            if phone {
                self.advanced_ui(ui, cx, now);
            } else {
                egui::ScrollArea::vertical().id_salt("geo-adv").auto_shrink([false, false]).show(ui, |ui| self.advanced_ui(ui, cx, now));
            }
        } else if phone {
            self.passes_page(ui, cx, now, phone);
        } else {
            egui::ScrollArea::vertical().id_salt("geo-page").auto_shrink([false, false]).show(ui, |ui| self.passes_page(ui, cx, now, phone));
        }
        if let Some(n) = self.tune_req.take() {
            self.tune_to(cx, n, now);
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    }

    /// The header: where the receiver is, how old the orbits are, Update
    /// orbits, Hide map and Advanced.
    fn header_ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, now: f64) {
        let h = self.touch_h(ui);
        ui.horizontal_wrapped(|ui| {
            ui.strong("Receiver");
            let (mut la, mut lo) = self.pos_edit.or(cx.station.position).unwrap_or((0.0, 0.0));
            let a = ui.add(egui::DragValue::new(&mut la).range(-90.0..=90.0).speed(0.01).max_decimals(4).suffix("° N")).on_hover_text("Latitude of the antenna (south is negative)");
            let b = ui.add(egui::DragValue::new(&mut lo).range(-180.0..=180.0).speed(0.01).max_decimals(4).suffix("° E")).on_hover_text("Longitude of the antenna (west is negative)");
            if a.changed() || b.changed() {
                self.pos_edit = Some((la, lo));
            }
            if let Some(p) = self.pos_edit
                && cx.station.position != Some(p)
            {
                if ui.add(egui::Button::new("Set").min_size(Vec2::new(0.0, h))).on_hover_text("Use this position for the passes (it is the station position of the whole app)").clicked() {
                    let mut st = cx.station.clone();
                    st.position = Some(p);
                    cx.set_station(st);
                    self.pos_edit = None;
                    self.run.plan_dirty = true;
                }
            } else if cx.station.position.is_none() {
                ui.colored_label(ui.visuals().warn_fg_color, "type your position to see passes");
            }
            ui.separator();
            let n = self.sh.borrow().sats.len();
            let age = if self.dl.busy() {
                "updating…".to_owned()
            } else if self.s.tle_ok > 0.0 {
                format!("updated {} ago", age_text(now - self.s.tle_ok))
            } else if n > 0 {
                "loaded from a file".to_owned()
            } else {
                "none yet".to_owned()
            };
            ui.label(format!("Orbits: {n} satellites, {age}"));
            if ui.add_enabled(!self.dl.busy(), egui::Button::new("Update orbits").min_size(Vec2::new(0.0, h))).on_hover_text(format!("Download the orbital elements from Celestrak now:\n{}", pass_tle::SOURCES.join("\n"))).clicked() {
                self.start_download(now);
            }
            if !self.advanced {
                let t = if self.s.big_map { "Hide map" } else { "Show map" };
                if ui.add(egui::Button::new(t).min_size(Vec2::new(0.0, h))).clicked() {
                    self.s.big_map = !self.s.big_map;
                }
            }
            let t = if self.advanced { "Back to passes" } else { "Advanced" };
            if ui.add(egui::Button::new(t).min_size(Vec2::new(0.0, h))).on_hover_text("Orbit data, follow and schedule settings, finished passes").clicked() {
                self.advanced = !self.advanced;
            }
        });
        if !self.message.is_empty() && self.sh.borrow().sats.is_empty() {
            ui.weak(&self.message);
        }
    }

    /// The main page: top row, filters, overhead now, table and timeline.
    fn passes_page(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, now: f64, phone: bool) {
        let o = observer(cx);
        if let Some(o) = &o {
            self.refresh_list(o, now);
        }
        let w = ui.available_width();
        let wide = !phone && w >= 1000.0;
        let mid = !phone && !wide && w >= 700.0;
        if self.sh.borrow().sats.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, if self.dl.busy() { "Downloading the orbits from Celestrak…" } else { "No orbits yet: press Update orbits (or open a TLE file under Advanced)." });
        }
        if wide || mid {
            let top_h = if self.s.big_map { TOP_H } else { 300.0 };
            ui.horizontal_top(|ui| {
                if wide {
                    ui.allocate_ui_with_layout(Vec2::new(LIST_W, top_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_min_size(Vec2::new(LIST_W, top_h));
                        self.sat_list_ui(ui, o.as_ref(), now, top_h - 90.0);
                    });
                    ui.add_space(6.0);
                }
                if self.s.big_map {
                    let map_w = (ui.available_width() - NEXT_W - 12.0).max(200.0);
                    self.map_ui(ui, Vec2::new(map_w, top_h), o.as_ref(), now);
                }
                ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), top_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    self.next_ui(ui, o.as_ref(), now);
                });
            });
        } else {
            self.next_ui(ui, o.as_ref(), now);
            if self.s.big_map {
                let w = ui.available_width();
                self.map_ui(ui, Vec2::new(w, (w * 0.55).clamp(160.0, 260.0)), o.as_ref(), now);
            }
        }
        if !wide {
            // pick a satellite here (open in a narrow window; closed on a phone, where the page is long)
            egui::CollapsingHeader::new("Satellites: pick one, tick it to record every pass").id_salt("geo-sats-head").default_open(!phone).show(ui, |ui| {
                self.sat_list_ui(ui, o.as_ref(), now, if phone { f32::INFINITY } else { 220.0 });
            });
        }
        ui.separator();
        self.filter_ui(ui);
        if let Some(o) = &o {
            self.overhead_ui(ui, o, now);
        }
        match &o {
            Some(o) => self.table_ui(ui, o, now),
            None => {
                ui.colored_label(ui.visuals().warn_fg_color, "Type the receiver position at the top (or set it with Station… in the top bar): the passes are worked out for it.");
            }
        }
        ui.add_space(4.0);
        self.timeline_ui(ui, now);
        let _ = cx;
    }

    /// Peak at least, Only what my setup can hear and the antenna.
    fn filter_ui(&mut self, ui: &mut Ui) {
        let mut dirty = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Peak over");
            dirty |= ui.add(egui::DragValue::new(&mut self.s.min_peak_deg).range(0.0..=90.0).suffix("°")).on_hover_text("Lists only the passes that climb at least this high").changed();
            ui.add(egui::TextEdit::singleline(&mut self.find).hint_text("find a satellite").desired_width(150.0));
        });
        // a checkbox's text does not wrap: the antenna list on a line of its own on a phone
        ui.horizontal_wrapped(|ui| {
            dirty |= ui.checkbox(&mut self.s.only_hearable, "Only what my setup can hear").on_hover_text("Hides the satellites whose downlink the antenna in the list cannot receive").changed();
            if self.s.only_hearable {
                egui::ComboBox::from_id_salt("geo-antenna").selected_text(ANTENNAS[self.s.antenna.min(ANTENNAS.len() - 1)]).show_ui(ui, |ui| {
                    for (i, a) in ANTENNAS.iter().enumerate() {
                        dirty |= ui.selectable_value(&mut self.s.antenna, i, *a).changed();
                    }
                });
            }
            let st = &mut self.s.sched;
            dirty |= ui
                .checkbox(&mut st.take_all, "Take every listed pass")
                .on_hover_text("Records every pass of the table by itself, without arming: highest priority first (priorities per group under Advanced). Overlapping passes are trimmed or skipped; a pass you armed always wins. Off: only the passes you arm.")
                .changed();
            if st.take_all {
                dirty |= ui.checkbox(&mut st.take_over, "Also switch a running receiver").on_hover_text("A pass taken by itself may switch a receiver you run in another mode, and puts it back afterwards. Armed passes always do.").changed();
            }
        });
        if dirty {
            self.run.plan_dirty = true;
            self.run.rows_changed();
        }
    }

    /// The group chips: show or hide each group.
    fn chips_ui(&mut self, ui: &mut Ui) {
        let mut dirty = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            for (g, name) in GROUPS.iter().enumerate() {
                let on = self.s.show[g];
                let fill = if on { group_colour(g).gamma_multiply(0.45) } else { Color32::TRANSPARENT };
                let b = egui::Button::new(*name).fill(fill).stroke(Stroke::new(1.0, group_colour(g))).corner_radius(10.0).min_size(Vec2::new(0.0, self.touch_h(ui)));
                if ui.add(b).on_hover_text(if on { "Shown: click to hide this group" } else { "Hidden: click to show this group" }).clicked() {
                    self.s.show[g] = !on;
                    dirty = true;
                }
            }
            let only = self.s.show.iter().enumerate().all(|(g, on)| *on == (g == pass_catalog::WEATHER));
            let b = egui::Button::new("Weather only").selected(only).min_size(Vec2::new(0.0, self.touch_h(ui)));
            if ui.add(b).on_hover_text("Show only the weather satellites (click again for the usual groups)").clicked() {
                self.s.show = if only { PassSettings::default().show } else { std::array::from_fn(|g| g == pass_catalog::WEATHER) };
                dirty = true;
            }
            dirty |= ui.checkbox(&mut self.s.show_retired, "Retired").on_hover_text("Also the satellites that are off the air for good (NOAA 15, 18, 19)").changed();
        });
        if dirty {
            self.run.plan_dirty = true;
            self.run.rows_changed();
        }
    }

    /// Satellites of the shown groups: the name, the elevation of now, and
    /// whether the map draws it. Click to select.
    fn sat_list_ui(&mut self, ui: &mut Ui, o: Option<&Observer>, now: f64, max_h: f32) {
        ui.add(egui::TextEdit::singleline(&mut self.find).hint_text("search satellites").desired_width(f32::INFINITY));
        self.chips_ui(ui);
        let find = self.find.trim().to_lowercase();
        let rows: Vec<(u64, String, usize, Option<f64>)> = {
            let sh = self.sh.borrow();
            let mut v: Vec<(u64, String, usize, Option<f64>)> = sh
                .sats
                .iter()
                .filter(|s| self.shown(s.norad, &s.name) || self.s.selected == Some(s.norad))
                .filter(|s| find.is_empty() || s.name.to_lowercase().contains(&find))
                .take(MAX_LIST)
                .map(|s| (s.norad, s.name.clone(), Self::group_of(s.norad, &s.name), o.and_then(|o| passes::look_at(s, o, now)).map(|l| l.el_deg)))
                .collect();
            // the ones with a downlink first, then by name
            v.sort_by_key(|r| (self.downlink(r.0).is_none(), r.1.clone()));
            v
        };
        if rows.is_empty() {
            ui.weak("No satellite of the shown groups.");
            return;
        }
        ui.weak("Click a name to see its next pass; tick it to record every pass.");
        let mut pick = None;
        egui::ScrollArea::vertical().id_salt("geo-sat-list").max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
            for (norad, name, g, el) in &rows {
                ui.horizontal(|ui| {
                    let mut auto = self.s.sched.auto_sats.contains(norad);
                    let has_link = self.downlink(*norad).is_some();
                    let tip = if has_link { "Record every pass of this satellite: at each rise the receiver starts, tunes and records" } else { "No downlink known: type it under Advanced first" };
                    if ui.add_enabled(has_link, egui::Checkbox::without_text(&mut auto)).on_hover_text(tip).on_disabled_hover_text(tip).changed() {
                        self.s.sched.set_auto(*norad, auto);
                        self.run.plan_dirty = true;
                    }
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.0, group_colour(*g));
                    let up = el.is_some_and(|e| e > 0.0);
                    let text = egui::RichText::new(name).color(if up { Color32::from_rgb(90, 190, 100) } else { ui.visuals().text_color() });
                    if ui.selectable_label(self.s.selected == Some(*norad), text).on_hover_text(format!("NORAD {norad}")).clicked() {
                        pick = Some(*norad);
                    }
                    if let Some(e) = el {
                        ui.weak(format!("{e:.0}°"));
                    }
                });
            }
        });
        if let Some(n) = pick {
            self.select(n);
        }
    }

    /// Chips of the listed satellites above the horizon now.
    fn overhead_ui(&mut self, ui: &mut Ui, o: &Observer, now: f64) {
        let up: Vec<(u64, String, usize, f64)> = {
            let sh = self.sh.borrow();
            sh.sats
                .iter()
                .filter(|s| self.downlink_of(s.norad, &s.name).is_some() && self.shown(s.norad, &s.name))
                .filter_map(|s| passes::look_at(s, o, now).filter(|l| l.el_deg > 0.0).map(|l| (s.norad, s.name.clone(), Self::group_of(s.norad, &s.name), l.el_deg)))
                .take(12)
                .collect()
        };
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            ui.label("Overhead now:");
            if up.is_empty() {
                ui.weak("nothing you can hear");
            }
            for (norad, name, g, el) in &up {
                let b = egui::Button::new(format!("{name}  {el:.0}°")).stroke(Stroke::new(1.0, group_colour(*g))).corner_radius(10.0).min_size(Vec2::new(0.0, self.touch_h(ui)));
                if ui.add(b).on_hover_text("Show this satellite").clicked() {
                    pick = Some(*norad);
                }
            }
        });
        if let Some(n) = pick {
            self.select(n);
        }
    }
}
