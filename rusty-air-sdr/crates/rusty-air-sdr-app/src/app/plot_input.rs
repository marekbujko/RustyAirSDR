// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The mouse and the fingers on the plots, before they are drawn. egui knows at the start of a frame what the pointer
//! did to the parts of the last one: a drag that is used at once has its place in the picture of the same frame, and
//! one that is used after the drawing is always a frame late.

use super::RustyAirSdrApp;
use super::central::Axis;
use crate::format::format_freq;
use crate::widgets::spectrum::SpectrumOut;
use egui::{CursorIcon, Id, Rect, Sense, Ui, pos2};

/// The parts of the last frame that take the mouse, and the frequencies that they had.
pub(super) struct Drawn {
    pub axis: Axis,
    pub max_zoom: f32,
    pub scale: Option<Id>,
    /// The spectrum and the waterfall.
    pub plots: [Id; 2],
}

impl RustyAirSdrApp {
    /// What the pointer did since the last frame.
    pub(super) fn plot_input(&mut self, ui: &Ui) {
        self.new_touch(ui.ctx());
        let Some(d) = self.drawn.take() else { return };
        if let Some(r) = d.scale.and_then(|id| ui.ctx().read_response(id))
            && r.dragged()
        {
            let k = d.axis.hz_per_px();
            self.move_radio(-f64::from(r.drag_delta().x) * k, k);
        }
        for id in d.plots {
            if let Some(r) = ui.ctx().read_response(id) {
                self.plot_mouse(ui, &r, self.display_band(), d.axis, d.max_zoom);
            }
        }
    }

    /// The frequency scale under the plot: a drag moves the radio's centre.
    pub(super) fn freq_scale(&mut self, ui: &mut Ui, out: &SpectrumOut, axis: Axis) -> Option<Id> {
        let plot = out.response.rect;
        let bottom = ui.cursor().top();
        if bottom - plot.bottom() < 4.0 {
            return None;
        }
        let rect = Rect::from_min_max(pos2(axis.x0, plot.bottom()), pos2(axis.x1, bottom));
        let resp = ui.interact(rect, ui.make_persistent_id("spectrum-scale"), Sense::drag());
        #[cfg(test)]
        {
            self.geom.scale = Some(rect);
        }
        if !self.can_retune() {
            resp.on_hover_text("The frequency scale. A radio's centre frequency moves when you drag it.");
            return None;
        }
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }
        let id = resp.id;
        resp.on_hover_text(format!("Drag to move the radio's centre frequency ({})", format_freq(self.s.center)));
        Some(id)
    }
}
