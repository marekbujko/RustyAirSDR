// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The sky plot of a pass and its "Track and record this pass" button.

use super::pass_sched::mm_ss;
use super::*;

const PLOT: f32 = 210.0;

impl PassesPanel {
    pub(super) fn sat_name(&self, norad: u64) -> String {
        self.sh.borrow().sats.iter().find(|s| s.norad == norad).map_or_else(|| format!("#{norad}"), |s| s.name.clone())
    }

    /// The sky plot of the selected pass, its numbers and the Arm button.
    pub(super) fn sky_ui(&mut self, ui: &mut Ui, o: &Observer, now: f64) {
        let Some(norad) = self.s.selected else { return };
        self.pick = self.pick.min(self.list.len().saturating_sub(1));
        let Some(p) = self.list.get(self.pick).copied() else {
            ui.weak("No pass of this satellite in the chosen time.");
            return;
        };
        let f = self.downlink(norad).unwrap_or(0.0);
        let (mut now_look, mut dop) = (None, None);
        {
            let sh = self.sh.borrow();
            let Some(s) = sh.sats.iter().find(|s| s.norad == norad) else { return };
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
        // side by side when there is room, else the facts under the plot (a phone)
        let layout = if ui.available_width() >= 480.0 { egui::Layout::left_to_right(egui::Align::Min) } else { egui::Layout::top_down(egui::Align::Min) };
        ui.with_layout(layout, |ui| {
            self.sky_plot(ui, now_look.map(|l| (l.az_deg, l.el_deg)));
            ui.vertical(|ui| {
                ui.strong(self.sat_name(norad));
                ui.label(format!("Rise {} UTC, azimuth {:.0}°", utc_hms(p.aos), p.aos_az_deg));
                ui.label(format!("Peak {} UTC, elevation {:.0}°", utc_hms(p.tca), p.max_el_deg));
                ui.label(format!("Set {} UTC, azimuth {:.0}°", utc_hms(p.los), p.los_az_deg));
                ui.label(if now < p.aos {
                    format!("Starts in {}, length {}", mm_ss(p.aos - now), mm_ss(p.duration()))
                } else {
                    format!("Now, {} left", mm_ss(p.los - now))
                });
                if let Some((a, l)) = dop {
                    ui.label(format!("Doppler {:+.1} kHz at the rise, {:+.1} kHz at the set", a / 1e3, l / 1e3));
                }
                let armed = self.s.sched.armed_index(norad, &p).is_some();
                let on = now >= p.aos;
                let label = if armed { "Cancel this pass" } else if on { "Track and record this pass now" } else { "Track and record this pass" };
                if ui
                    .add_enabled(f > 0.0, egui::Button::new(label).min_size(Vec2::new(0.0, self.touch_h(ui))))
                    .on_hover_text("At the rise the receiver starts (or switches), sets the satellite's mode, tunes to the downlink, follows the Doppler shift and records IQ, then puts the receiver back. It goes into the pass schedule below.")
                    .on_disabled_hover_text("Type the downlink frequency first.")
                    .clicked()
                {
                    if armed {
                        self.disarm(norad, &p);
                    } else {
                        self.arm(norad, &p);
                    }
                }
                if let Some(st) = self.status(&pass_sched::SRow { norad, pass: p }) {
                    ui.label(st.text());
                }
            });
        });
    }

    /// Draw the plot: the horizon circle, the rings of 30° and 60°, the
    /// track of the pass and the satellite of now.
    fn sky_plot(&self, ui: &mut Ui, now: Option<(f64, f64)>) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(PLOT), Sense::hover());
        let paint = ui.painter_at(rect);
        let (c, r) = (rect.center(), PLOT / 2.0 - 14.0);
        let at = |az: f64, el: f64| {
            let (x, y) = passes::sky_xy(az, el);
            Pos2::new(c.x + r * x as f32, c.y + r * y as f32)
        };
        let weak = ui.visuals().weak_text_color();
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
        let line = ui.visuals().hyperlink_color;
        let pts: Vec<Pos2> = self.sky.iter().map(|&(az, el)| at(az, el)).collect();
        if let (Some(first), Some(last)) = (pts.first().copied(), pts.last().copied()) {
            paint.add(egui::Shape::line(pts, Stroke::new(2.0, line)));
            paint.circle_filled(first, 3.0, line);
            paint.text(first, Align2::LEFT_BOTTOM, " rise", font.clone(), line);
            paint.text(last, Align2::LEFT_BOTTOM, " set", font, line);
        }
        if let Some((az, el)) = now {
            paint.circle_filled(at(az, el), 5.0, ui.visuals().warn_fg_color);
        }
    }
}
