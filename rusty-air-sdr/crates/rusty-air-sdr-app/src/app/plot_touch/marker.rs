// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The channel marker under a finger (the phone layout): a drag that starts on the line of the channel, or close to
//! it, moves the channel, and a drag that starts elsewhere moves the view. A handle on the waterfall shows where to
//! take it. What a touch moves is decided when the finger comes down, and holds until all the fingers are up.

use super::super::RustyAirSdrApp;
use super::super::central::Axis;
use crate::format::snap_offset;
use crate::widgets::spectrum::{Band, CHANNEL_COLOR};
use egui::{Color32, Painter, PointerButton, Rect, Response, Stroke, StrokeKind, Ui, pos2, vec2};
use rusty_air_sdr_core::Hz;

/// The marker is taken this far to each side of its line, points: a finger's width, also for a wide channel (its
/// band can fill the screen, and the view must still move).
pub(in crate::app) const GRAB_X: f32 = 22.0;
/// The handle: its size, and its distance from the bottom of the waterfall.
const HANDLE: egui::Vec2 = vec2(34.0, 22.0);
const HANDLE_UP: f32 = 10.0;

/// What the finger that is down moves.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(in crate::app) enum Grab {
    /// No finger is down on a plot.
    #[default]
    None,
    /// The view (or a pinch, or nothing).
    View,
    /// The channel: the offset where the finger has it, without the tuning step and the edges.
    Marker(Hz),
}

/// The offset for a finger that has the marker at `raw`: on the tuning step, inside `lo..hi`.
pub(super) fn held_offset(raw: Hz, step: Hz, lo: Hz, hi: Hz) -> Hz {
    let kept = raw.clamp(lo, hi.max(lo));
    let on = snap_offset(kept, step);
    // the step at an edge can be outside; a view narrower than a step has none
    let inside = [on, on - step, on + step].into_iter().find(|o| (lo..=hi).contains(o));
    inside.unwrap_or(kept.round())
}

impl RustyAirSdrApp {
    /// The finger on the marker. True when it has the channel.
    pub(super) fn marker_touch(&mut self, ui: &Ui, resp: &Response, band: Band, axis: Axis) -> bool {
        let (touching, more, from) = ui.input(|i| (i.any_touches(), i.multi_touch().is_some(), i.pointer.press_origin()));
        if !touching {
            self.mobile.grab = Grab::None;
            return false;
        }
        if more || resp.long_touched() || self.identify_tool || !self.mobile.on {
            // a pinch, or the menu of a long press: the finger that stays down does not tune
            self.mobile.grab = Grab::View;
            return false;
        }
        if self.mobile.grab == Grab::None
            && resp.is_pointer_button_down_on()
            && let Some(p) = from
        {
            let x = axis.x(band.center + self.s.offset);
            let seen = (axis.x0..=axis.x1).contains(&x);
            self.mobile.grab = if seen && (p.x - x).abs() <= GRAB_X { Grab::Marker(self.s.offset) } else { Grab::View };
        }
        let Grab::Marker(raw) = self.mobile.grab else { return false };
        if !resp.dragged_by(PointerButton::Primary) {
            // not a drag yet: it can still be a tap
            return false;
        }
        let raw = raw + f64::from(resp.drag_delta().x) * axis.hz_per_px();
        self.mobile.grab = Grab::Marker(raw);
        let (lo, hi) = (axis.view.lo().max(band.lo()) - band.center, axis.view.hi().min(band.hi()) - band.center);
        self.s.offset = held_offset(raw, self.s.step(), lo, hi);
        // the channel is under the finger: the view must not jump
        self.followed_offset = Some(self.s.offset);
        true
    }

    /// The handle of the marker at the bottom of the waterfall, on the line of the channel at screen `x`. The
    /// waterfall is dark in both themes, and so is the handle.
    pub(in crate::app) fn marker_handle(&self, painter: &Painter, rect: Rect, x: f32) {
        if !self.mobile.on || self.identify_tool || !(rect.left()..=rect.right()).contains(&x) || rect.height() < 3.0 * HANDLE.y {
            return;
        }
        let held = matches!(self.mobile.grab, Grab::Marker(_));
        let size = if held { HANDLE * 1.25 } else { HANDLE };
        let c = pos2(x, rect.bottom() - HANDLE_UP - HANDLE.y / 2.0);
        let r = Rect::from_center_size(c, size);
        // the line of the channel goes on from the spectrum while a finger has it; else it would hide the signal there
        let line = Stroke::new(if held { 2.0 } else { 1.0 }, CHANNEL_COLOR);
        painter.line_segment([pos2(x, if held { rect.top() } else { r.top() - HANDLE_UP }), pos2(x, r.top())], line);
        painter.line_segment([pos2(x, r.bottom()), pos2(x, rect.bottom())], line);
        let (fill, ink) = if held { (CHANNEL_COLOR, Color32::BLACK) } else { (Color32::from_black_alpha(190), Color32::from_gray(235)) };
        painter.rect(r, size.y / 2.0, fill, Stroke::new(1.5, if held { Color32::WHITE } else { CHANNEL_COLOR }), StrokeKind::Inside);
        // an arrow to each side
        for side in [-1.0, 1.0] {
            let (a, b) = (c.x + side * size.x * 0.32, c.x + side * size.x * 0.14);
            let h = size.y * 0.2;
            painter.add(egui::Shape::convex_polygon(vec![pos2(a, c.y), pos2(b, c.y - h), pos2(b, c.y + h)], ink, Stroke::NONE));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::held_offset;

    #[test]
    fn the_marker_stays_on_the_step_and_in_the_view() {
        assert_eq!(held_offset(12_400.0, 5_000.0, -50e3, 50e3), 10_000.0);
        assert_eq!(held_offset(12_600.0, 5_000.0, -50e3, 50e3), 15_000.0);
        // past an edge that is not on the step
        assert_eq!(held_offset(90e3, 5_000.0, -48e3, 48e3), 45_000.0);
        assert_eq!(held_offset(-90e3, 5_000.0, -48e3, 48e3), -45_000.0);
        // a view narrower than a step: a plain frequency in it
        assert_eq!(held_offset(12_345.6, 100e3, 10e3, 20e3), 12_346.0);
        assert_eq!(held_offset(12_345.6, 0.0, 10e3, 20e3), 12_345.6);
    }
}
