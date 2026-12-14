// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The next 24 hours as a strip (OnAir's timeline): the passes the plan
//! takes on the top lane (green, amber when trimmed, blue under way), those
//! it skips in the middle (red), the other passes faint at the bottom; ticks
//! at the local hours. A pointer over a bar names the pass; a click (or tap)
//! selects its satellite.

use super::pass_sched::local_time;
use super::*;

const SPAN: f64 = 86400.0;
const H: f32 = 64.0;
const LANE: f32 = 13.0;

impl PassesPanel {
    pub(super) fn timeline_ui(&mut self, ui: &mut Ui, now: f64) {
        let w = ui.available_width().max(200.0);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, H), Sense::click());
        let paint = ui.painter_at(rect);
        let weak = ui.visuals().weak_text_color();
        paint.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
        let x_of = |t: f64| rect.left() + ((t.clamp(now, now + SPAN) - now) / SPAN) as f32 * w;
        let off = pass_sched::utc_offset();
        let first = ((now + off) / 3600.0).ceil() * 3600.0 - off;
        for i in 0..24 {
            let t = first + f64::from(i) * 3600.0;
            let hour = (((t + off) / 3600.0).round() as i64).rem_euclid(24);
            let x = x_of(t);
            let labelled = hour % 3 == 0;
            paint.line_segment([Pos2::new(x, rect.bottom() - if labelled { 12.0 } else { 5.0 }), Pos2::new(x, rect.bottom())], Stroke::new(1.0, weak));
            if labelled {
                paint.text(Pos2::new(x + 2.0, rect.bottom() - 14.0), Align2::LEFT_BOTTOM, hour.to_string(), FontId::proportional(10.0), weak);
            }
        }
        let pointer = resp.hover_pos();
        let mut hit: Option<(usize, String)> = None;
        let mut bar = |a: f64, b: f64, lane: f32, col: Color32, row: usize, label: String| {
            if b <= now || a >= now + SPAN {
                return;
            }
            let y = rect.top() + 3.0 + lane * LANE;
            let r = Rect::from_min_max(Pos2::new(x_of(a), y), Pos2::new(x_of(b).max(x_of(a) + 2.0), y + LANE - 2.0));
            paint.rect_filled(r, 2.0, col);
            if pointer.is_some_and(|p| r.expand2(Vec2::new(2.0, 0.0)).contains(p)) {
                hit = Some((row, label));
            }
        };
        let label = |r: &pass_sched::SRow| format!("{}  {} - {}, max {:.0}°", self.sat_name(r.norad), local_time(r.pass.aos, now), local_time(r.pass.los, now), r.pass.max_el_deg);
        for (i, r) in self.run.rows.iter().enumerate() {
            if r.pass.max_el_deg >= self.s.min_peak_deg {
                bar(r.pass.aos, r.pass.los, 2.0, weak.gamma_multiply(0.35), i, label(r));
            }
        }
        for d in &self.run.plan.dropped {
            if let Some(r) = self.run.rows.get(d.sp.sat) {
                bar(r.pass.aos, r.pass.los, 1.0, ui.visuals().error_fg_color, d.sp.sat, format!("{}  skipped: {}", label(r), d.why.text()));
            }
        }
        for s in &self.run.plan.slots {
            if let Some(r) = self.run.rows.get(s.sp.sat) {
                let col = if s.trimmed { ui.visuals().warn_fg_color } else { Color32::from_rgb(90, 190, 100) };
                bar(s.start, s.end, 0.0, col, s.sp.sat, label(r));
            }
        }
        if self.run.runner.active() {
            let j = self.run.runner.job();
            bar(j.start, j.end, 0.0, ui.visuals().hyperlink_color, usize::MAX, j.name.clone());
        }
        paint.line_segment([rect.left_top(), rect.left_bottom()], Stroke::new(2.0, ui.visuals().text_color()));
        if let Some((row, text)) = hit {
            let clicked = resp.clicked();
            resp.on_hover_text(text);
            if clicked && let Some(r) = self.run.rows.get(row) {
                self.s.selected = Some(r.norad);
                self.follower = None;
                self.list_for = None;
                self.pick = 0;
            }
        }
    }
}
