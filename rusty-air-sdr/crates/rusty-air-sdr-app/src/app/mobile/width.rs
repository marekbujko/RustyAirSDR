// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The width of the channel on the phone's Spectrum tab. The settings of the mode are on the Results tab, where the
//! channel marker is not on the screen; here one sees the marker while the control is moved.
//!
//! A phone in portrait has it under the waterfall, one row for each setting. A phone on its side has no height for
//! that: it is in the free part of the header's first row. Where there is no room for both cuts of a sideband, one is
//! shown, and a list picks which.

use super::RustyAirSdrApp;
use crate::channel_width;
use crate::widgets::phone_bar::{TOUCH_H, touch_sized};
use egui::{ComboBox, Panel, Ui};
use rusty_air_sdr_core::Param;

/// From this width on the control is in the header, points.
const WIDE: f32 = 520.0;
/// The spectrum, the divider and the waterfall keep this height, points.
const PLOTS_H: f32 = 118.0;
/// With less than this left for them, one row must do for both cuts of a sideband.
const PLOTS_H_TWO: f32 = 180.0;
/// A control with its name needs this width, points.
const CONTROL_W: f32 = 225.0;

impl RustyAirSdrApp {
    /// The settings that are the channel width now; none before the engine runs the mode.
    fn widths(&self) -> Vec<Param> {
        if self.snap.mode != Some(self.s.mode) {
            return Vec::new();
        }
        channel_width::in_use(self.s.mode, &self.snap.params)
    }

    /// Under the waterfall (portrait). Nothing for a mode without such a setting.
    pub(super) fn phone_width(&mut self, ui: &mut Ui) {
        let widths = self.widths();
        // the line of the panel and its margins
        let room = ui.available_height() - 10.0;
        if widths.is_empty() || room < PLOTS_H + TOUCH_H || ui.available_width() >= WIDE {
            return;
        }
        Panel::bottom("phone-width").show(ui, |ui| {
            finger_sized(ui);
            ui.spacing_mut().item_spacing.y = 0.0;
            let w = ui.available_width();
            if widths.len() > 1 && room < PLOTS_H_TWO + TOUCH_H * widths.len() as f32 {
                ui.horizontal(|ui| self.one_width(ui, &widths, w));
            } else {
                for p in &widths {
                    ui.horizontal(|ui| self.width_control(ui, p, w, None));
                }
            }
        });
        // on a short screen the level sliders are longer than the plots: they must not lie over the control
        ui.shrink_clip_rect(ui.available_rect_before_wrap());
    }

    /// The control goes into the header's first row, which then has its height.
    pub(super) fn phone_width_in_header(&self, ui: &Ui) -> bool {
        ui.max_rect().width() >= WIDE && !self.widths().is_empty()
    }

    /// In the header's first row (a phone on its side). True when it took the room of the text of `text_w` at the end
    /// of the row.
    pub(super) fn phone_width_beside(&mut self, ui: &mut Ui, text_w: f32) -> bool {
        let widths = self.widths();
        if widths.is_empty() || ui.max_rect().width() < WIDE {
            return false;
        }
        ui.separator();
        let all = ui.available_width();
        let room = if all - text_w < CONTROL_W { all } else { all - text_w };
        ui.scope(|ui| {
            finger_sized(ui);
            if room >= CONTROL_W * widths.len() as f32 {
                let w = room / widths.len() as f32;
                for p in &widths {
                    self.width_control(ui, p, w - ui.spacing().item_spacing.x, None);
                }
            } else {
                self.one_width(ui, &widths, room);
            }
        });
        room == all
    }

    /// One of the settings, and a list to pick another one.
    fn one_width(&mut self, ui: &mut Ui, widths: &[Param], w: f32) {
        let id = egui::Id::unique(("phone-width-shown", self.s.mode.0));
        // the high cut first: it is the one that a voice needs moved
        let last = widths.len() - 1;
        let mut i = ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(last).min(last);
        if last == 0 {
            return self.width_control(ui, &widths[0], w, None);
        }
        // the cut that a handle on the spectrum moves now
        if let Some(k) = self.extras.edges.dragged().and_then(|key| widths.iter().position(|p| p.key == key)) {
            i = k;
        }
        let from = ui.cursor().left();
        let list = ComboBox::from_id_salt("phone-width-list").width(0.0).selected_text(&widths[i].label).show_ui(ui, |ui| {
            for (k, p) in widths.iter().enumerate() {
                ui.selectable_value(&mut i, k, &p.label);
            }
        });
        ui.data_mut(|d| d.insert_temp(id, i));
        // the slider has its name from the list
        list.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &widths[i].label));
        let used = ui.cursor().left() - from;
        self.width_control(ui, &widths[i], w - used, Some(list.response.id));
    }

    fn width_control(&mut self, ui: &mut Ui, p: &Param, w: f32, named: Option<egui::Id>) {
        if let Some(v) = self.params.in_row(ui, self.s.mode, p, w, named) {
            self.set_param(p.key.clone(), v);
        }
    }
}

/// The height that a finger needs, with less room at the sides: the row is as wide as the screen.
fn finger_sized(ui: &mut Ui) {
    touch_sized(ui);
    ui.spacing_mut().button_padding.x = 8.0;
}
