// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The parts of the window that the system bars and the screen keyboard of Android cover: an empty panel at each side
//! (`android::inset_panels`; here, so that the tests draw the same).

use egui::epaint::MarginF32;
use egui::{Panel, Ui};

/// Keeps `cover` free at the sides of `ui`. A side comes and goes: on a phone on its side the bottom is covered only
/// while the keyboard is there. The page after it keeps its ids then, else its pop-up closes and its text field loses
/// the keyboard that has just come.
pub fn panels(ui: &mut Ui, cover: MarginF32) {
    let sides = [
        (cover.top, Panel::top("system-bar-top")),
        (cover.bottom, Panel::bottom("system-bar-bottom")),
        (cover.left, Panel::left("system-bar-left").resizable(false)),
        (cover.right, Panel::right("system-bar-right").resizable(false)),
    ];
    for (size, panel) in sides {
        if size > 0.0 {
            panel.exact_size(size).show_separator_line(false).show(ui, |_| {});
        } else {
            ui.skip_ahead_auto_ids(1); // as many as a panel takes
        }
    }
}
