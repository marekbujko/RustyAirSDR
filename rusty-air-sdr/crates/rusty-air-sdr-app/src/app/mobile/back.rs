// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Back button of a phone: one step back in the app. It closes what lies over the page, then a page of the More tab,
//! then goes to the Spectrum tab. There it does nothing: Back does not stop the receiver or leave the app.

use super::RustyAirSdrApp;
use crate::settings::Workspace;
use crate::widgets::phone_bar::PhoneTab;
use egui::{Key, Modifiers};

impl RustyAirSdrApp {
    pub(super) fn phone_back(&mut self, ctx: &egui::Context) {
        if !ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::BrowserBack)) {
            return;
        }
        if crate::widgets::inline_list::close_open(ctx) {
            // the list in a pop-up closes before the pop-up
        } else if egui::Popup::is_any_open(ctx) {
            egui::Popup::close_all(ctx);
        } else if self.extras.palette.open {
            self.extras.palette.toggle();
        } else if self.tour.is_open() {
            self.tour_close(false);
        } else if self.extras.lost_mode.take().is_some() || std::mem::take(&mut self.aircraft.popped) {
            // that note or window is closed
        } else if self.extras.lessons.open {
            self.extras.lessons.open = false;
        } else if self.sheet_open() {
            self.close_sheets();
        } else if self.s.workspace != Workspace::Rx {
            self.show_phone_tab(PhoneTab::More);
        } else {
            self.show_phone_tab(PhoneTab::Spectrum);
        }
    }

    /// Something of `close_sheets` is open.
    fn sheet_open(&self) -> bool {
        self.about_open || self.station_open || self.settings_window.open || self.codecs_window.open || self.mobile.files.is_some() || !self.mobile.sheets.is_empty()
    }
}
