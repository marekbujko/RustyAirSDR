// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A list for use inside a pop-up: a button that shows the value and opens the list under itself. A drop-down there
//! closed the pop-up around it, because egui keeps one pop-up open.

use egui::Ui;

/// The accessible name of a box that shows the value `selected` (its label is not a part of it).
pub(super) fn name_box(ui: &Ui, resp: &egui::Response, name: &str, selected: &str) {
    let enabled = ui.is_enabled();
    resp.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, name);
        info.current_text_value = Some(selected.to_owned());
        info
    });
}

/// The rows of a list: each is as wide as the list, so that it takes a click beside its name too.
pub(super) fn rows(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), content);
}

/// The button and, while `open`, the list that `list` draws; that gets true in the frame in which the list opens, and
/// gives true when the user picked something: the list then closes.
pub fn inline_list(ui: &mut Ui, name: &str, selected: &str, open: &mut bool, list: impl FnOnce(&mut Ui, bool) -> bool) {
    let text = format!("{selected}{}", if *open { "  (close the list)" } else { "  (change)" });
    let resp = ui.add(egui::Button::new(text).wrap().min_size(egui::vec2(230.0_f32.min(ui.available_width()), 0.0)));
    name_box(ui, &resp, name, selected);
    let clicked = resp.clicked();
    if clicked {
        *open = !*open;
    }
    if *open {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            *open = !list(ui, clicked);
        });
    }
}

/// [`inline_list`] of a few values (key, name), all of them in view.
pub fn choice_inline(ui: &mut Ui, name: &str, value: &mut String, choices: &[(&str, &str)], open: &mut bool) {
    let selected = choices.iter().find(|c| c.0 == value.as_str()).map_or_else(|| value.clone(), |c| c.1.to_owned());
    inline_list(ui, name, &selected, open, |ui, _| {
        let mut picked = false;
        rows(ui, |ui| {
            for (key, name) in choices {
                picked |= ui.selectable_value(value, (*key).to_owned(), *name).clicked();
            }
        });
        picked
    });
}
