// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A list for use inside a pop-up: a button that shows the value and opens the list under itself. A drop-down there
//! closed the pop-up around it, because egui keeps one pop-up open.

use egui::{Context, Id, Key, Modifiers, Order, Ui};

/// The list that is open in a pop-up: the frame that drew it last, and if Back closes it.
#[derive(Clone, Copy, Default)]
struct Open {
    frame: u64,
    close: bool,
}

fn key() -> Id {
    Id::unique("inline-list-open")
}

/// Back on a phone, and [`escape`]: closes the list that is open in the pop-up on the screen; false when there is none.
pub fn close_open(ctx: &Context) -> bool {
    let now = ctx.cumulative_frame_nr();
    let open = ctx.data(|d| d.get_temp::<Open>(key())).is_some_and(|o| !o.close && o.frame + 1 >= now);
    if open {
        ctx.data_mut(|d| d.insert_temp(key(), Open { frame: now, close: true }));
        ctx.request_repaint();
    }
    open
}

/// A list is open in a pop-up.
#[cfg(test)]
pub fn open_for_test(ctx: &Context) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(key(), Open { frame, close: false }));
}

/// Escape: closes the list that is open in a pop-up, and the pop-up stays.
pub fn escape(ctx: &Context) {
    if ctx.input(|i| i.key_pressed(Key::Escape)) && close_open(ctx) {
        ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    }
}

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
    // the id does not depend on what is above it: the focus stays when the list takes the place of that (tuner.rs)
    let id = ui.scope_id().with(("inline-list", name));
    let resp = ui
        .scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
            ui.add(egui::Button::new(text).wrap().min_size(egui::vec2(230.0_f32.min(ui.available_width()), 0.0)))
        })
        .inner;
    name_box(ui, &resp, name, selected);
    let clicked = resp.clicked();
    if clicked {
        *open = !*open;
    }
    let now = ui.ctx().cumulative_frame_nr();
    if *open && ui.data_mut(|d| d.remove_temp::<Open>(key())).is_some_and(|o| o.close && o.frame + 1 >= now) {
        *open = false;
    }
    if *open {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            *open = !list(ui, clicked);
        });
        if *open && ui.layer_id().order == Order::Foreground {
            ui.data_mut(|d| d.insert_temp(key(), Open { frame: now, close: false }));
        }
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
