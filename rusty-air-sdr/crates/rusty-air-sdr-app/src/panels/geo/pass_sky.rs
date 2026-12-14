// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The next-pass panel of the Satellite passes window: the satellite, a big
//! "AOS in" countdown, rise / peak / set in local time, the quality of the
//! pass, the downlink and what it gives, the Doppler shift, the age of the
//! orbit, "Track and record this pass", and the sky plot.

use super::pass_catalog::{group_colour, rate, stars_word, sun_elevation};
use super::pass_sched::{SRow, compass, local_time, mm_ss};
use super::*;

const PLOT: f32 = 170.0;

/// Five stars, `n` of them filled (painted: the fonts have no star).
pub(super) fn stars(ui: &mut Ui, n: u8) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(5.0 * 13.0, 13.0), Sense::hover());
    let col = Color32::from_rgb(242, 184, 82);
    for i in 0..5u8 {
        let c = Pos2::new(rect.left() + 6.5 + 13.0 * f32::from(i), rect.center().y + 0.5);
        let pts: Vec<Pos2> = (0..10)
            .map(|k| {
                let a = std::f32::consts::PI * (f32::from(k as u8) / 5.0 - 0.5);
                let r = if k % 2 == 0 { 6.0 } else { 2.6 };
                c + Vec2::new(a.cos() * r, a.sin() * r)
            })
            .collect();
        if i < n {
            // a star is not convex: a fan of triangles from the middle
            for k in 0..10 {
                ui.painter().add(egui::Shape::convex_polygon(vec![c, pts[k], pts[(k + 1) % 10]], col, Stroke::NONE));
            }
        } else {
            let mut ring = pts.clone();
            ring.push(pts[0]);
            ui.painter().add(egui::Shape::line(ring, Stroke::new(1.0, col.gamma_multiply(0.7))));
        }
    }
    resp
}

impl PassesPanel {
    pub(super) fn sat_name(&self, norad: u64) -> String {
        self.sh.borrow().sats.iter().find(|s| s.norad == norad).map_or_else(|| format!("#{norad}"), |s| s.name.clone())
    }

    /// The passes of the selected satellite (also one with no downlink or of
    /// a hidden group), worked out again once a minute.
    pub(super) fn refresh_list(&mut self, o: &Observer, now: f64) {
        let Some(sel) = self.s.selected else {
            self.list.clear();
            return;
        };
        let key = (sel, self.s.min_peak_deg, self.s.hours, (now / 60.0).floor());
        if self.list_for == Some(key) {
            return;
        }
        let sh = self.sh.borrow();
        // from before now, as the schedule does: a pass under way keeps its real rise, peak and
        // culmination (the schedule knows a pass by its culmination)
        self.list = sh.sats.iter().find(|s| s.norad == sel).map(|s| passes::find_passes_peak(s, o, now - 1800.0, now + self.s.hours * 3600.0, self.s.sched.horizon_deg, self.s.min_peak_deg)).unwrap_or_default();
        self.list.retain(|p| p.los > now);
        self.list_for = Some(key);
    }

    /// The pass the panel shows: the one clicked, else the next of the
    /// selected satellite, else the next planned one, else the next good one.
    pub(super) fn next_pass(&self, now: f64) -> Option<SRow> {
        if let Some(f) = self.focus.filter(|f| f.pass.los > now) {
            return Some(f);
        }
        if let Some(sel) = self.s.selected {
            return self.list.iter().find(|p| p.los > now).map(|&pass| SRow { norad: sel, pass });
        }
        let up = self.run.rows.iter().filter(|r| r.pass.los > now);
        if let Some(r) = up.clone().find(|r| matches!(self.status(r), Some(pass_sched::Status::Planned | pass_sched::Status::Running | pass_sched::Status::Trimmed))) {
            return Some(*r);
        }
        up.clone().find(|r| r.pass.max_el_deg >= self.s.min_peak_deg).copied()
    }

    /// The quality of a pass, 1 to 5, and why.
    pub(super) fn quality(&self, r: &SRow, o: &Observer) -> (u8, String) {
        let sh = self.sh.borrow();
        let name = sh.sats.iter().find(|s| s.norad == r.norad).map_or("", |s| s.name.as_str());
        let visible = self.link_of(r.norad, name).is_some_and(|l| matches!(l.label, "APT" | "LRPT"));
        rate(r.pass.max_el_deg, r.pass.duration(), sun_elevation(o.lat_deg, o.lon_deg, r.pass.tca), visible)
    }

    pub(super) fn next_ui(&mut self, ui: &mut Ui, o: Option<&Observer>, now: f64) {
        let Some(o) = o else {
            ui.weak("The next pass shows here once the receiver position is set.");
            return;
        };
        self.refresh_list(o, now);
        let Some(r) = self.next_pass(now) else {
            match self.s.selected {
                Some(n) => ui.weak(format!("No pass of {} over {:.0}° in the next {:.0} hours.", self.sat_name(n), self.s.min_peak_deg, self.s.hours)),
                None => ui.weak("No pass to show: select a satellite or update the orbits."),
            };
            return;
        };
        let (norad, p) = (r.norad, r.pass);
        let (name, epoch_age, info) = {
            let sh = self.sh.borrow();
            let s = sh.sats.iter().find(|s| s.norad == norad);
            let name = s.map_or_else(|| format!("#{norad}"), |s| s.name.clone());
            let age = s.map(|s| passes::tle_age_days(s, now));
            let info = pass_catalog::info(norad, &name);
            (name, age, info)
        };
        let g = Self::group_of(norad, &name);
        ui.horizontal_wrapped(|ui| {
            let (rc, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            ui.painter().circle_filled(rc.center(), 5.0, group_colour(g));
            ui.heading(&name);
            ui.weak(pass_catalog::GROUPS[g]);
            let mut on = self.s.on_map.contains(&norad);
            if ui.checkbox(&mut on, "On the Map window").on_hover_text("Draw this satellite, its track and footprint on the Map window too").changed() {
                self.s.on_map.retain(|n| *n != norad);
                if on {
                    self.s.on_map.push(norad);
                }
                self.sh.borrow_mut().sats_on_map = self.s.on_map.iter().copied().collect();
            }
        });
        let (head, left) = if now < p.aos { ("AOS in", p.aos - now) } else { ("LOS in", p.los - now) };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(head).size(16.0));
            ui.label(egui::RichText::new(mm_ss(left)).size(30.0).strong().monospace());
        });
        ui.label(format!("Rise {} {}  ·  Peak {} {:.0}°  ·  Set {} {}", local_time(p.aos, now), compass(p.aos_az_deg), local_time(p.tca, now), p.max_el_deg, local_time(p.los, now), compass(p.los_az_deg)));
        let (q, why) = self.quality(&r, o);
        ui.horizontal_wrapped(|ui| {
            stars(ui, q).on_hover_text(&why);
            ui.label(format!("{} pass, {}", stars_word(q), mm_ss(p.duration())));
        });
        self.link_ui(ui, norad, &name, info.as_ref());
        let f = self.downlink_of(norad, &name).unwrap_or(0.0);
        let (mut now_look, mut dop) = (None, None);
        {
            let sh = self.sh.borrow();
            if let Some(s) = sh.sats.iter().find(|s| s.norad == norad) {
                if self.sky_for != Some((norad, p.aos)) {
                    self.sky = passes::pass_track(s, o, &p, 90);
                    self.sky_for = Some((norad, p.aos));
                }
                if now >= p.aos && now <= p.los {
                    now_look = passes::look_at(s, o, now);
                }
                if f > 0.0
                    && let (Some(a), Some(l)) = (passes::look_at(s, o, p.aos + 1.0), passes::look_at(s, o, p.los - 1.0))
                {
                    dop = Some((passes::doppler_hz(f, a.range_rate_kms), passes::doppler_hz(f, l.range_rate_kms)));
                }
            }
        }
        if let Some((a, l)) = dop {
            ui.label(format!("Doppler {:+.1} kHz at the rise, {:+.1} kHz at the set", a / 1e3, l / 1e3));
        }
        if let Some(age) = epoch_age {
            let fresh = passes::tle_freshness(age);
            let text = format!("Orbit {age:.1} days old");
            if matches!(fresh, passes::TleFresh::Stale | passes::TleFresh::Expired) {
                ui.colored_label(ui.visuals().warn_fg_color, format!("{text}: press Update orbits"));
            } else {
                ui.weak(text);
            }
        }
        let armed = self.taken(norad, &p);
        let by_hand = self.s.sched.armed_index(norad, &p).is_some();
        let label = if by_hand { "Cancel this pass" } else if armed { "Skip this pass" } else if now >= p.aos { "Track and record this pass now" } else { "Track and record this pass" };
        ui.horizontal_wrapped(|ui| {
            let b = egui::Button::new(egui::RichText::new(label).strong()).min_size(Vec2::new(0.0, self.touch_h(ui).max(28.0)));
            if ui
                .add_enabled(f > 0.0, b)
                .on_hover_text("At the rise the receiver starts (or switches), sets the satellite's mode, tunes to the downlink, follows the Doppler shift and records IQ, then puts the receiver back.")
                .on_disabled_hover_text("No downlink known: type it under Advanced.")
                .clicked()
            {
                if armed {
                    self.disarm(norad, &p);
                } else {
                    self.arm(norad, &p);
                }
            }
            if ui.add_enabled(f > 0.0, egui::Button::new("Tune").min_size(Vec2::new(0.0, self.touch_h(ui).max(28.0)))).on_hover_text(super::pass_sched_ui::TUNE_TIP).clicked() {
                self.tune_req = Some(norad);
            }
            if let Some(st) = self.status(&r) {
                ui.label(st.text());
            }
        });
        let mut auto = self.s.sched.auto_sats.contains(&norad);
        if ui
            .add_enabled(f > 0.0, egui::Checkbox::new(&mut auto, egui::RichText::new("Record every pass automatically").strong()))
            .on_hover_text("At each rise of this satellite the receiver starts (or switches), sets its mode, tunes, follows the Doppler shift and records IQ, then puts the receiver back. Also the tick beside it in the satellite list.")
            .changed()
        {
            self.s.sched.set_auto(norad, auto);
            self.run.plan_dirty = true;
        }
        if self.follower.is_some() && self.s.selected == Some(norad) {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(Color32::from_rgb(90, 190, 100), "Tuned: following the Doppler shift while it is up.");
                if ui.add(egui::Button::new("Stop following").min_size(Vec2::new(0.0, self.touch_h(ui)))).clicked() {
                    self.follower = None;
                }
            });
        }
        self.sky_plot(ui, now_look.map(|l| (l.az_deg, l.el_deg)), now);
    }

    /// The downlink in use, a list of the others, and what a pass gives.
    fn link_ui(&mut self, ui: &mut Ui, norad: u64, name: &str, info: Option<&pass_catalog::SatInfo>) {
        let cur = self.downlink_of(norad, name);
        let link = self.link_of(norad, name);
        ui.horizontal_wrapped(|ui| {
            ui.label("Downlink");
            let shown = match (cur, &link) {
                (Some(hz), Some(l)) => format!("{} {:.4} MHz", l.label, hz / 1e6),
                (Some(hz), None) => format!("{:.4} MHz", hz / 1e6),
                _ => "none known".to_owned(),
            };
            match info.filter(|i| i.links.len() > 1) {
                Some(i) => {
                    egui::ComboBox::from_id_salt("geo-next-link").selected_text(shown).show_ui(ui, |ui| {
                        for l in &i.links {
                            if ui.selectable_label(cur == Some(l.hz), format!("{} {:.4} MHz", l.label, l.hz / 1e6)).clicked() {
                                self.s.downlinks.retain(|d| d.0 != norad);
                                self.s.downlinks.push((norad, l.hz));
                                self.s.sched.modes.retain(|m| m.0 != norad);
                                self.follower = None;
                                self.run.plan_dirty = true;
                            }
                        }
                    });
                }
                None => {
                    ui.strong(shown);
                }
            }
        });
        if let Some(l) = link {
            ui.weak(format!("Gives: {}", l.yields));
        }
    }

    /// Draw the plot: the horizon circle, the rings of 30° and 60°, the
    /// track of the pass with AOS, TCA and LOS, and the satellite of now.
    fn sky_plot(&self, ui: &mut Ui, now_at: Option<(f64, f64)>, _now: f64) {
        let side = PLOT.min(ui.available_width());
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
        let paint = ui.painter_at(rect);
        let (c, r) = (rect.center(), side / 2.0 - 14.0);
        let at = |az: f64, el: f64| {
            let (x, y) = passes::sky_xy(az, el);
            Pos2::new(c.x + r * x as f32, c.y + r * y as f32)
        };
        let weak = ui.visuals().weak_text_color();
        paint.circle_filled(c, r, ui.visuals().extreme_bg_color);
        let grid = Stroke::new(1.0, weak.gamma_multiply(0.6));
        for el in [0.0f32, 30.0, 60.0] {
            paint.circle_stroke(c, r * (90.0 - el) / 90.0, grid);
        }
        paint.line_segment([at(0.0, 0.0), at(180.0, 0.0)], grid);
        paint.line_segment([at(90.0, 0.0), at(270.0, 0.0)], grid);
        let font = FontId::proportional(11.0);
        for (az, name, align) in [(0.0, "N", Align2::CENTER_BOTTOM), (90.0, "E", Align2::LEFT_CENTER), (180.0, "S", Align2::CENTER_TOP), (270.0, "W", Align2::RIGHT_CENTER)] {
            paint.text(at(az, 0.0), align, name, font.clone(), weak);
        }
        let line = Color32::from_rgb(255, 160, 60);
        let pts: Vec<Pos2> = self.sky.iter().map(|&(az, el)| at(az, el)).collect();
        if let (Some(first), Some(last)) = (pts.first().copied(), pts.last().copied()) {
            let top = self.sky.iter().enumerate().max_by(|a, b| a.1.1.total_cmp(&b.1.1)).map_or(first, |(i, _)| pts[i]);
            paint.add(egui::Shape::line(pts, Stroke::new(2.0, line)));
            paint.circle_filled(first, 3.0, line);
            paint.circle_filled(top, 3.0, line);
            paint.text(first, Align2::LEFT_BOTTOM, " AOS", font.clone(), line);
            paint.text(top, Align2::LEFT_BOTTOM, " TCA", font.clone(), line);
            paint.text(last, Align2::LEFT_BOTTOM, " LOS", font, line);
        }
        if let Some((az, el)) = now_at {
            paint.circle_filled(at(az, el), 5.0, Color32::from_rgb(90, 190, 100));
        }
    }
}
