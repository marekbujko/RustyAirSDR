// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The world map of the Satellite passes window: the map tiles (or lines of
//! latitude and longitude), night and the day and night line, the sun, the
//! satellites of the shown groups, the orbit of the selected one (the last
//! half hour faint, the next hour and a half bright), its footprint, the
//! stretch of the pass in the next-pass panel, and the receiver. Drag to
//! move, the wheel to zoom, double-click to see the whole world again.

use super::pass_catalog::{group_colour, subsolar, terminator};
use super::*;
use crate::widgets::tile_map;
use rusty_air_sdr_geo::locator::circle_points;

/// Most satellites drawn as dots.
const MAX_DOTS: usize = 400;

impl PassesPanel {
    pub(super) fn map_ui(&mut self, ui: &mut Ui, size: Vec2, o: Option<&Observer>, now: f64) {
        // on a phone a drag scrolls the page: the map stays on the whole world there
        let phone = Self::phone(ui);
        let (rect, resp) = ui.allocate_exact_size(size, if phone { Sense::hover() } else { Sense::click_and_drag() });
        if resp.double_clicked() || phone {
            self.map_fit = true;
        }
        if !phone && tile_map::pan_zoom(ui, &resp, &mut self.map_view) {
            self.map_fit = false;
        }
        if self.map_fit {
            // the whole world across the map
            self.map_view = MapView { lat: 15.0, lon: o.map_or(0.0, |o| o.lon_deg), zoom: (f64::from(rect.width()) / 256.0).log2().max(0.0) };
        }
        let v = self.map_view;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(28, 44, 62));
        tile_map::graticule(&painter, rect, &v);
        tile_map::with(|t| t.draw(ui.ctx(), &painter, rect, &v));
        self.night(&painter, rect, &v, now);
        let to = |la: f64, lo: f64| tile_map::to_screen(&v, rect, la, lo);
        let (sla, slo) = subsolar(now);
        painter.circle_filled(to(sla, slo), 6.0, Color32::from_rgb(255, 214, 80));
        let font = FontId::proportional(11.0);
        let sh = self.sh.borrow();
        let sel = self.s.selected;
        let focus = self.focus.map(|f| f.norad).or(sel);
        let mut dots = 0;
        for s in sh.sats.iter() {
            let picked = Some(s.norad) == sel || Some(s.norad) == focus;
            let mapped = self.s.on_map.contains(&s.norad);
            if !(picked || mapped || (self.downlink_of(s.norad, &s.name).is_some() && self.shown(s.norad, &s.name))) {
                continue;
            }
            if dots >= MAX_DOTS && !picked {
                continue;
            }
            dots += 1;
            let Some((la, lo, alt)) = passes::sub_point(s, now) else { continue };
            let col = group_colour(Self::group_of(s.norad, &s.name));
            if picked {
                let (past, _) = passes::ground_track(s, now, 30.0, 0.0, 1.0);
                let (next, _) = passes::ground_track(s, now, 0.0, 95.0, 1.0);
                line(&painter, &v, rect, &past, Stroke::new(1.5, col.gamma_multiply(0.45)));
                line(&painter, &v, rect, &next, Stroke::new(2.0, col));
                let mut ring = circle_points(la, lo, passes::footprint_radius_km(alt, 0.0), 72);
                if let Some(f) = ring.first().copied() {
                    ring.push(f);
                }
                line(&painter, &v, rect, &ring, Stroke::new(1.0, col.gamma_multiply(0.8)));
            }
            let p = to(la, lo);
            if !rect.contains(p) {
                continue;
            }
            painter.circle_filled(p, if picked { 6.0 } else { 3.5 }, col);
            if picked || mapped {
                painter.circle_stroke(p, 6.5, Stroke::new(1.5, Color32::WHITE));
                let t = painter.text(p + Vec2::new(8.0, -4.0), Align2::LEFT_BOTTOM, &s.name, font.clone(), Color32::WHITE);
                painter.rect_filled(t.expand(1.0), 2.0, Color32::from_black_alpha(140));
                painter.text(p + Vec2::new(8.0, -4.0), Align2::LEFT_BOTTOM, &s.name, font.clone(), Color32::WHITE);
            }
        }
        // the stretch of the pass shown in the next-pass panel
        if let Some(r) = self.next_pass(now)
            && let Some(s) = sh.sats.iter().find(|s| s.norad == r.norad)
        {
            let pts: Vec<(f64, f64)> = (0..=40).filter_map(|i| passes::sub_point(s, r.pass.aos + r.pass.duration() * f64::from(i) / 40.0)).map(|(la, lo, _)| (la, lo)).collect();
            line(&painter, &v, rect, &pts, Stroke::new(4.0, Color32::from_rgb(255, 160, 60)));
        }
        if let Some(o) = o {
            let p = to(o.lat_deg, o.lon_deg);
            painter.circle_filled(p, 5.0, Color32::from_rgb(230, 70, 70));
            painter.circle_stroke(p, 5.0, Stroke::new(1.5, Color32::WHITE));
        }
        drop(sh);
        tile_map::credit_and_scale(&painter, rect, &v);
        resp.on_hover_text("Drag to move, wheel to zoom, double-click for the whole world. Red: the receiver. Yellow: the sun. Orange: the pass on the right.");
    }

    /// Shade the night side, strip by strip (each strip is a convex quad).
    fn night(&self, painter: &egui::Painter, rect: Rect, v: &MapView, now: f64) {
        let line = terminator(now, 72);
        let (sun_lat, _) = subsolar(now);
        // night is on the pole away from the sun
        let pole = if sun_lat >= 0.0 { -85.0 } else { 85.0 };
        let shade = Color32::from_black_alpha(90);
        for w in line.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (xa, _) = v.to_screen(a.0, a.1);
            let (xb, _) = v.to_screen(b.0, b.1);
            if (xb - xa).abs() > f64::from(rect.width()) {
                continue;
            }
            let at = |la: f64, lo: f64| tile_map::to_screen(v, rect, la.clamp(-85.0, 85.0), lo);
            let quad = vec![at(a.0, a.1), at(b.0, b.1), at(pole, b.1), at(pole, a.1)];
            painter.add(egui::Shape::convex_polygon(quad, shade, Stroke::NONE));
        }
        let clamped: Vec<(f64, f64)> = line.iter().map(|&(la, lo)| (la.clamp(-85.0, 85.0), lo)).collect();
        self::line(painter, v, rect, &clamped, Stroke::new(1.0, Color32::from_rgb(255, 214, 80).gamma_multiply(0.5)));
    }
}

/// A line through positions, broken where it jumps across the map (the
/// longitude opposite the middle of the view, or the date line).
fn line(painter: &egui::Painter, v: &MapView, rect: Rect, pts: &[(f64, f64)], stroke: Stroke) {
    let mut run: Vec<Pos2> = Vec::new();
    for &(la, lo) in pts {
        let p = tile_map::to_screen(v, rect, la, lo);
        if run.last().is_some_and(|q| (q.x - p.x).abs() > rect.width() / 2.0) || !p.x.is_finite() || p.x.abs() > 1e5 {
            if run.len() > 1 {
                painter.add(egui::Shape::line(std::mem::take(&mut run), stroke));
            }
            run.clear();
        }
        if p.x.is_finite() && p.x.abs() <= 1e5 {
            run.push(p);
        }
    }
    if run.len() > 1 {
        painter.add(egui::Shape::line(run, stroke));
    }
}
