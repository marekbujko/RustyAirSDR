// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The edges of the channel marker under the mouse and under a finger: a drag makes the filter of the receiver wider
//! or narrower while one listens. Which setting an edge moves is in `channel_edges`; the value goes the way of the
//! slider in the Settings tab (`set_param`). The channel and the view stay where they are.
//!
//! The mouse takes an edge itself, on both plots. A finger takes the handle beside it, on the spectrum only (the
//! phone layout). A click or a tap there still tunes: only a drag moves the edge.

use super::super::RustyAirSdrApp;
use super::super::central::{Axis, hz_text};
use super::super::plot_touch::marker::{GRAB_X, Grab};
use crate::channel_edges::{Side, setting, value_at};
use crate::channel_width::is_live;
use crate::widgets::param_edit::{ANSWER_TIME, same};
use crate::widgets::spectrum::Band;
use egui::{Align2, Color32, CursorIcon, FontId, Id, Key, Modifiers, Painter, PointerButton, Pos2, Rect, Response, Stroke, StrokeKind, Ui, pos2, vec2};
use rusty_air_sdr_core::{ModeId, Param};
use std::borrow::Cow;
use std::time::{Duration, Instant};

/// The mouse takes an edge this far from it, points.
const NEAR: f32 = 5.0;
/// This far from the middle of the channel the mouse has the channel, also when the filter is narrower.
const MIDDLE: f32 = 4.0;
/// A filter that is narrower on the screen has no edges to take: one point would be a large part of its width.
const MIN_W: f32 = 4.0;
/// The same for the handles of a finger.
const MIN_W_TOUCH: f32 = 10.0;
/// The place that a finger can take: this wide and high, and it begins this far inside the edge.
const TOUCH: f32 = 44.0;
const INSIDE: f32 = 12.0;
/// The handle that is drawn in it.
const HANDLE: egui::Vec2 = vec2(12.0, 26.0);
/// A spectrum that is lower than this has no handles: they would take the room to move the view.
const MIN_H: f32 = 60.0;
const COLOR: Color32 = Color32::from_rgb(120, 170, 255);

/// An edge that a pointer has.
struct Held {
    side: Side,
    mode: ModeId,
    plot: Id,
    finger: bool,
    /// Where the pointer came down (x), and how far from the edge: that distance stays.
    from: f32,
    grip: f32,
    /// The setting before; Escape brings it back.
    before: (String, String),
    moved: bool,
    /// Let go before the button came up: the rest of the drag does nothing.
    dropped: bool,
}

/// A value on its way to the receiver: the marker shows it already.
struct OnTheWay {
    mode: ModeId,
    key: String,
    value: String,
    until: Instant,
}

#[derive(Default)]
pub(in crate::app) struct Edges {
    held: Option<Held>,
    /// The edge that the mouse is on, and the plot.
    hover: Option<(Id, Side)>,
    sent: Option<OnTheWay>,
    /// The spectrum: the handles are there.
    spectrum: Option<Id>,
}

impl Edges {
    /// A setting went to the engine.
    pub(in crate::app) fn sent(&mut self, mode: ModeId, key: &str, value: &str) {
        if is_live(mode, key) {
            self.sent = Some(OnTheWay { mode, key: key.into(), value: value.into(), until: Instant::now() + Duration::from_secs_f64(ANSWER_TIME) });
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn held(&self) -> Option<Side> {
        self.held.as_ref().filter(|h| !h.dropped).map(|h| h.side)
    }

    #[cfg(test)]
    pub(in crate::app) fn hovered(&self) -> Option<Side> {
        self.hover.map(|h| h.1)
    }
}

/// The part of a plot, in points from the channel line away from the middle of the channel, where a finger takes an
/// edge that is at `edge`. The finger's place of the marker ([`GRAB_X`]) stays free.
fn finger_place(edge: f32) -> (f32, f32) {
    if edge < 0.0 {
        // the inner cut of a sideband: between the line and the edge, when a finger fits there
        let end = (edge - INSIDE + TOUCH).min(-GRAB_X);
        if end - (edge - INSIDE) >= TOUCH / 2.0 {
            return (edge - INSIDE, end);
        }
    }
    let from = (edge - INSIDE).max(GRAB_X);
    (from, from + TOUCH)
}

/// The handles of a channel with its line at `line` and its edges at `lo` and `hi`: for each edge the place of the
/// finger, and the middle of the handle.
fn finger_places(rect: Rect, line: f32, (lo, hi): (f32, f32)) -> [(Side, Rect, Pos2); 2] {
    let y = rect.center().y;
    let (a, b) = (finger_place(line - lo), finger_place(hi - line));
    let mut low = (line - a.1, line - a.0);
    let mut high = (line + b.0, line + b.1);
    if low.1 > high.0 {
        // a narrow sideband: both are on one side of the line, and the inner cut has the room next to it
        if lo > line {
            high = (low.1, low.1.max(high.1));
        } else {
            low = (low.0.min(high.0), high.0);
        }
    }
    let one = |side, (x0, x1): (f32, f32), edge: f32| {
        let place = Rect::from_min_max(pos2(x0, y - TOUCH / 2.0), pos2(x1, y + TOUCH / 2.0));
        // beside the edge, where the finger's place is
        let out = if side == Side::Low { edge - HANDLE.x } else { edge + HANDLE.x };
        let x = out.clamp(x0 + HANDLE.x / 2.0, (x1 - HANDLE.x / 2.0).max(x0 + HANDLE.x / 2.0));
        (side, place, pos2(x.clamp(rect.left() + HANDLE.x, rect.right() - HANDLE.x), y))
    };
    [one(Side::Low, low, lo), one(Side::High, high, hi)]
}

/// The edge that the mouse at `x` is on: the nearest one, and none in the middle of the channel.
fn mouse_edge(x: f32, (lo, hi): (f32, f32), can: [bool; 2]) -> Option<Side> {
    let (mid, half) = ((lo + hi) / 2.0, (hi - lo) / 2.0);
    let side = if x < mid { Side::Low } else { Side::High };
    let far = (x - mid).abs();
    (2.0 * half >= MIN_W && far <= half + NEAR && far >= MIDDLE.max(half - NEAR) && can[side as usize]).then_some(side)
}

impl RustyAirSdrApp {
    /// The settings of the receiver, with a filter width that is on its way to it.
    pub(in crate::app) fn channel_params(&self) -> Cow<'_, [Param]> {
        if self.snap.mode != Some(self.s.mode) {
            return Cow::Borrowed(&[]);
        }
        let mut all = Cow::Borrowed(self.snap.params.as_slice());
        if let Some(w) = self.extras.edges.sent.as_ref().filter(|w| w.mode == self.s.mode && Instant::now() < w.until)
            && let Some(i) = all.iter().position(|p| p.key == w.key)
        {
            all.to_mut()[i].value.clone_from(&w.value);
        }
        all
    }

    /// The channel line and the edges on the screen.
    fn edges_x(&self, band: Band, axis: Axis) -> (f32, (f32, f32)) {
        let line = band.center + self.s.offset;
        let (lo, hi) = self.channel_band();
        (axis.x(line), (axis.x(line + lo), axis.x(line + hi)))
    }

    fn edges_can(&self) -> [bool; 2] {
        let params = self.channel_params();
        [Side::Low, Side::High].map(|s| !self.identify_tool && setting(self.s.mode, &params, s).is_some())
    }

    /// The handles for a finger on the spectrum in `rect`.
    pub(in crate::app) fn edge_handles(&self, rect: Rect, band: Band, axis: Axis) -> Vec<(Side, Rect, Pos2)> {
        let (line, edges) = self.edges_x(band, axis);
        let held = self.extras.edges.held.as_ref().is_some_and(|h| h.finger);
        if !self.mobile.on || rect.height() < MIN_H || (edges.1 - edges.0 < MIN_W_TOUCH && !held) {
            return Vec::new();
        }
        let can = self.edges_can();
        let seen = |s: Side| (axis.x0..=axis.x1).contains(&if s == Side::Low { edges.0 } else { edges.1 });
        finger_places(rect, line, edges).into_iter().filter(|(s, ..)| can[*s as usize] && seen(*s)).collect()
    }

    fn take_edge(&mut self, side: Side, plot: Id, x: f32, finger: bool, band: Band, axis: Axis) {
        let (_, (lo, hi)) = self.edges_x(band, axis);
        let before = setting(self.s.mode, &self.channel_params(), side).map(|p| (p.key.clone(), p.value.clone()));
        let Some(before) = before else { return };
        let grip = x - if side == Side::Low { lo } else { hi };
        self.extras.edges.held = Some(Held { side, mode: self.s.mode, plot, finger, from: x, grip, before, moved: false, dropped: false });
    }

    /// The pointer that has an edge. True when it is a drag: nothing else must take it.
    fn drag_edge(&mut self, ui: &Ui, resp: &Response, band: Band, axis: Axis) -> bool {
        let Some(mut h) = self.extras.edges.held.take() else { return false };
        if h.plot != resp.id {
            self.extras.edges.held = Some(h);
            return true;
        }
        let stopped = resp.drag_stopped_by(PointerButton::Primary);
        let (down, gone) = ui.input(|i| (i.pointer.primary_down(), !i.focused || !i.pointer.has_pointer()));
        if !down && !stopped {
            return false; // a click, or a release that was not seen
        }
        if !h.dropped {
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                h.dropped = true;
                if h.moved && h.mode == self.s.mode {
                    self.set_param(h.before.0.clone(), h.before.1.clone());
                }
            } else if (gone && !stopped) || h.mode != self.s.mode || self.identify_tool {
                h.dropped = true;
            }
        }
        let drag = stopped || resp.dragged_by(PointerButton::Primary);
        if drag
            && !h.dropped
            && let Some(p) = resp.interact_pointer_pos()
            && (h.moved || (p.x - h.from).abs() >= 0.5)
        {
            h.moved = true;
            let (line, _) = self.edges_x(band, axis);
            let at = f64::from(p.x - h.grip - line) * axis.hz_per_px();
            let params = self.channel_params();
            let now = setting(h.mode, &params, h.side).map(|p| p.value.clone());
            let want = value_at(h.mode, &params, h.side, at);
            if let (Some(now), Some((key, value))) = (now, want)
                && !same(&now, &value)
            {
                self.set_param(key, value);
            }
        }
        if !stopped {
            if drag && !h.dropped && !h.finger {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
            self.extras.edges.held = Some(h);
        }
        drag
    }

    /// The mouse on the edges. True when it drags one.
    pub(super) fn edge_mouse(&mut self, ui: &Ui, resp: &Response, band: Band, axis: Axis) -> bool {
        let (pressed, fingers) = ui.input(|i| (i.pointer.primary_pressed(), i.any_touches() || self.touched_lately(i.time)));
        if fingers {
            self.extras.edges.hover = None;
            return false;
        }
        if pressed && resp.is_pointer_button_down_on() {
            self.extras.edges.held = None; // the end of the last one was not seen
        }
        if self.extras.edges.held.is_some() {
            return self.drag_edge(ui, resp, band, axis);
        }
        let (edges, can) = (self.edges_x(band, axis).1, self.edges_can());
        let at = |p: Option<Pos2>| p.and_then(|p| mouse_edge(p.x, edges, can));
        if pressed && resp.is_pointer_button_down_on() {
            let from = ui.input(|i| i.pointer.press_origin());
            if let (Some(side), Some(p)) = (at(from), from) {
                self.take_edge(side, resp.id, p.x, false, band, axis);
            }
        }
        let held = self.extras.edges.held.is_some();
        let hover = if held || resp.hovered() { at(resp.hover_pos().or(resp.interact_pointer_pos())) } else { None };
        if hover.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        if hover.is_some() || self.extras.edges.hover.is_some_and(|h| h.0 == resp.id) {
            let new = hover.map(|s| (resp.id, s));
            if new != self.extras.edges.hover {
                self.extras.edges.hover = new;
                ui.ctx().request_repaint(); // the other plot shows it too
            }
        }
        false
    }

    /// A finger on a handle. True when it drags the edge.
    pub(in crate::app) fn edge_touch(&mut self, ui: &Ui, resp: &Response, band: Band, axis: Axis) -> bool {
        let (touching, more, from) = ui.input(|i| (i.any_touches(), i.multi_touch().is_some(), i.pointer.press_origin()));
        if self.extras.edges.held.as_ref().is_some_and(|h| h.finger) {
            if more || resp.long_touched() || (!touching && !resp.drag_stopped() && self.extras.edges.held.as_ref().is_some_and(|h| h.plot == resp.id)) {
                // a pinch, or the menu of a long press: the width stays as it is now
                self.extras.edges.held = None;
                return false;
            }
            let drag = self.drag_edge(ui, resp, band, axis);
            if !touching {
                self.mobile.grab = Grab::None;
            }
            return drag;
        }
        if touching
            && !more
            && self.mobile.grab == Grab::None
            && self.extras.edges.spectrum == Some(resp.id)
            && resp.is_pointer_button_down_on()
            && let Some(p) = from
        {
            let all = self.edge_handles(resp.rect, band, axis);
            if let Some((side, ..)) = all.into_iter().find(|(_, place, _)| place.contains(p)) {
                self.take_edge(side, resp.id, p.x, true, band, axis);
                self.mobile.grab = Grab::Edge;
            }
        }
        false
    }

    /// The edge under the pointer, the handles for a finger, and the width while an edge is held.
    pub(in crate::app) fn edge_marks(&mut self, ui: &Ui, resp: &Response, band: Band, axis: Axis, spectrum: bool) {
        let rect = resp.rect;
        let painter = ui.painter_at(rect);
        if spectrum {
            self.extras.edges.spectrum = Some(resp.id);
        }
        let held = self.extras.edges.held.as_ref().filter(|h| !h.dropped);
        let hot = held.filter(|h| h.moved || h.finger).map(|h| h.side).or(self.extras.edges.hover.map(|h| h.1));
        let (_, (lo, hi)) = self.edges_x(band, axis);
        let x_of = |s: Side| if s == Side::Low { lo } else { hi };
        if let Some(side) = hot {
            painter.vline(x_of(side), rect.y_range(), Stroke::new(2.0, COLOR));
        }
        if spectrum {
            for (side, _, c) in self.edge_handles(rect, band, axis) {
                handle(&painter, c, x_of(side), held.is_some_and(|h| h.side == side));
            }
        }
        if let Some(h) = held.filter(|h| h.plot == resp.id && (h.moved || h.finger)) {
            let at = ui.input(|i| i.pointer.interact_pos()).unwrap_or(rect.center());
            self.width_note(&painter, rect, h, x_of(h.side), at);
        }
    }

    /// The width by the held edge: outside the channel, below the mouse; over a finger at the top of the plot.
    fn width_note(&self, painter: &Painter, rect: Rect, h: &Held, x: f32, at: Pos2) {
        let (lo, hi) = self.channel_band();
        let value = setting(h.mode, &self.channel_params(), h.side).map_or_else(String::new, |p| p.value.clone());
        let width = format!("Width {}", hz_text(hi - lo));
        let text = match h.before.0.as_str() {
            "low_cut_hz" => format!("Low cut {value} Hz\n{width}"),
            "high_cut_hz" => format!("High cut {value} Hz\n{width}"),
            _ => width,
        };
        let ink = Color32::WHITE;
        let galley = painter.layout_no_wrap(text, FontId::proportional(if h.finger { 16.0 } else { 14.0 }), ink);
        let size = galley.size() + vec2(12.0, 8.0);
        let gap = if h.finger { 30.0 } else { 12.0 };
        let (left, right) = (x - gap - size.x, x + gap);
        // outside the channel, and on its other side where the plot ends
        let fits = |l: f32| l >= rect.left() && l + size.x <= rect.right();
        let first = if h.side == Side::Low { [left, right] } else { [right, left] };
        let l = first.into_iter().find(|l| fits(*l)).unwrap_or(first[0]).clamp(rect.left(), (rect.right() - size.x).max(rect.left()));
        // at the top it hides the name of the mode, and little of the signal
        let top = if h.finger { rect.top() + 2.0 } else { at.y + 14.0 };
        let top = top.clamp(rect.top(), (rect.bottom() - size.y).max(rect.top()));
        let plate = Align2::LEFT_TOP.anchor_size(pos2(l, top), size);
        painter.rect(plate, 4.0, Color32::from_black_alpha(215), Stroke::new(1.0, COLOR), StrokeKind::Inside);
        painter.galley(plate.min + vec2(6.0, 4.0), galley, ink);
    }
}

/// A handle at `c` for the edge at `x`.
fn handle(painter: &Painter, c: Pos2, x: f32, held: bool) {
    painter.hline(egui::Rangef::new(x.min(c.x), x.max(c.x)), c.y, Stroke::new(1.0, COLOR));
    let r = Rect::from_center_size(c, if held { HANDLE * 1.25 } else { HANDLE });
    let (fill, ink) = if held { (COLOR, Color32::BLACK) } else { (Color32::from_black_alpha(170), Color32::from_gray(235)) };
    painter.rect(r, HANDLE.x / 2.0, fill, Stroke::new(1.0, if held { Color32::WHITE } else { COLOR }), StrokeKind::Inside);
    for dx in [-2.0, 2.0] {
        painter.vline(c.x + dx, egui::Rangef::new(c.y - 5.0, c.y + 5.0), Stroke::new(1.0, ink));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mouse_takes_the_nearest_edge_and_not_the_middle() {
        let can = [true, true];
        for (x, edges, want) in [
            (100.0, (100.0, 200.0), Some(Side::Low)),
            (95.5, (100.0, 200.0), Some(Side::Low)),
            (104.5, (100.0, 200.0), Some(Side::Low)),
            (94.0, (100.0, 200.0), None),
            (106.0, (100.0, 200.0), None),
            (203.0, (100.0, 200.0), Some(Side::High)),
            // 6 points wide: 4 points to each side of the middle stay the channel's
            (100.0, (97.0, 103.0), None),
            (103.0, (97.0, 103.0), None),
            (104.5, (97.0, 103.0), Some(Side::High)),
            (95.0, (97.0, 103.0), Some(Side::Low)),
            // narrower: only the channel
            (103.0, (99.0, 101.0), None),
        ] {
            assert_eq!(mouse_edge(x, edges, can), want, "{x} {edges:?}");
        }
        assert_eq!(mouse_edge(100.0, (100.0, 200.0), [false, true]), None);
    }

    #[test]
    fn the_places_of_a_finger_leave_the_marker_free_and_do_not_overlap() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 165.0));
        for (lo, hi) in [(195.0, 205.0), (150.0, 250.0), (80.0, 320.0), (203.0, 230.0), (170.0, 197.0), (260.0, 380.0), (20.0, 140.0), (240.0, 260.0), (140.0, 160.0)] {
            let [(_, a, ca), (_, b, cb)] = finger_places(rect, 200.0, (lo, hi));
            let marker = Rect::from_x_y_ranges(200.0 - GRAB_X..=200.0 + GRAB_X, rect.y_range());
            let over = |r: Rect, s: Rect| r.intersect(s).width() > 0.01;
            assert!(!over(a, marker) && !over(b, marker) && !over(a, b), "{lo} {hi}: {a:?} {b:?}");
            assert!(a.width() >= 22.0 && b.width() >= 22.0 && a.height() == TOUCH, "{lo} {hi}: {a:?} {b:?}");
            assert!(a.contains(ca) && b.contains(cb) && ca.x < cb.x, "{lo} {hi}: {ca:?} {cb:?}");
        }
    }
}
