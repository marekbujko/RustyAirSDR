// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A pop-up that is not larger than the free part of the screen: what does not fit scrolls. A pop-up of egui has the
//! height of its content, so on a phone on its side the lower part was below the screen and nothing could reach it.

use egui::{Frame, ScrollArea, Ui};

/// The widest content of a pop-up that is at most `width` points wide.
pub fn width(ui: &Ui, width: f32) -> f32 {
    (ui.ctx().content_rect().width() - 32.0).clamp(200.0, width)
}

/// Draws the `content` of a pop-up in a scrolled area; it gets the height that is there for it, under what the pop-up
/// shows above it.
pub fn scrolled<R>(ui: &mut Ui, id_salt: &str, content: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let above = ui.cursor().top() - ui.min_rect().top();
    let room = ui.ctx().content_rect().height() - Frame::popup(ui.style()).total_margin().sum().y - above;
    ScrollArea::vertical().id_salt(id_salt).max_height(room).min_scrolled_height(room).show(ui, |ui| content(ui, room)).inner
}
