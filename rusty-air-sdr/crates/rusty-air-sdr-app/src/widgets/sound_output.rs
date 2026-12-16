// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The sound output of the receiver: a list of the system's sound outputs
//! (every host API of the build: WASAPI on Windows, ALSA on Linux, CoreAudio,
//! AAudio), so the sound can go to another card or to a virtual cable
//! (VAC "Line 1", VB-Cable) for another program. The choice is the id of
//! `rusty_air_sdr_engine::output_devices`, "" for the system default.
//! The list is read once and again with "Find devices": reading it is slow
//! on some systems.

use egui::{Id, Ui};
use rusty_air_sdr_engine::OutputDevice;
use std::sync::Arc;

/// The text of the system default in the list.
pub const DEFAULT_TEXT: &str = "System default";

fn list_id() -> Id {
    Id::unique("sound-output-list")
}

/// The cached list of outputs; read on first use.
pub fn devices(ctx: &egui::Context) -> Arc<Vec<OutputDevice>> {
    if let Some(v) = ctx.data(|d| d.get_temp::<Arc<Vec<OutputDevice>>>(list_id())) {
        return v;
    }
    refresh(ctx)
}

/// Reads the list of outputs again.
pub fn refresh(ctx: &egui::Context) -> Arc<Vec<OutputDevice>> {
    let v = Arc::new(rusty_air_sdr_engine::output_devices());
    ctx.data_mut(|d| d.insert_temp(list_id(), v.clone()));
    v
}

/// Puts a list in the cache (the tests: no sound card in the container).
#[cfg(test)]
pub fn set_devices(ctx: &egui::Context, v: Vec<OutputDevice>) {
    ctx.data_mut(|d| d.insert_temp(list_id(), Arc::new(v)));
}

/// The text of one output; with more than one host API, the host too.
pub fn label(d: &OutputDevice, many_hosts: bool) -> String {
    let mut t = d.name.clone();
    if many_hosts {
        t.push_str(&format!(" ({})", d.host));
    }
    if d.default {
        t.push_str(" \u{2014} default");
    }
    t
}

/// The text of the chosen output `id`.
pub fn chosen_text(id: &str, list: &[OutputDevice]) -> String {
    if id.is_empty() {
        return DEFAULT_TEXT.to_owned();
    }
    let many = many_hosts(list);
    match list.iter().find(|d| d.id == id || d.name == id) {
        Some(d) => label(d, many),
        None => format!("{id} (not found: plays on the default)"),
    }
}

fn many_hosts(list: &[OutputDevice]) -> bool {
    list.first()
        .is_some_and(|f| list.iter().any(|d| d.host != f.host))
}

/// The picker: a list of the outputs and a "Find devices" button. `width`:
/// the width of the list (None: the default). True when the choice changed.
pub fn picker(ui: &mut Ui, id: &mut String, width: Option<f32>, salt: &str) -> bool {
    let list = devices(ui.ctx());
    let many = many_hosts(&list);
    let before = id.clone();
    let mut combo =
        egui::ComboBox::from_id_salt(("sound-output", salt)).selected_text(chosen_text(id, &list));
    if let Some(w) = width {
        combo = combo.width(w);
    }
    combo
        .show_ui(ui, |ui| {
            ui.selectable_value(id, String::new(), DEFAULT_TEXT);
            for d in list.iter() {
                ui.selectable_value(id, d.id.clone(), label(d, many)).on_hover_text(&d.id);
            }
        })
        .response
        .on_hover_text("Where the receiver's sound plays: a sound card, or a virtual cable (VAC, VB-Cable) for another program");
    *id != before
}

/// The "Find devices" button: reads the list again and says how many.
pub fn find_button(ui: &mut Ui, size: Option<egui::Vec2>) {
    let r = match size {
        Some(s) => ui.add_sized(
            s,
            egui::Button::new(egui::RichText::new("Find devices").size(16.0)),
        ),
        None => ui.add(egui::Button::new("Find devices")),
    };
    if r.on_hover_text("Read the list of sound outputs again (a cable or card added since)")
        .clicked()
    {
        let n = refresh(ui.ctx()).len();
        crate::notice::show(ui.ctx(), format!("{n} sound outputs found"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str, host: &str, default: bool) -> OutputDevice {
        OutputDevice {
            id: id.into(),
            name: name.into(),
            host: host.into(),
            default,
        }
    }

    #[test]
    fn texts() {
        let one = vec![
            dev("wasapi:a", "Speakers", "WASAPI", true),
            dev("wasapi:b", "Line 1 (Virtual Audio Cable)", "WASAPI", false),
        ];
        assert_eq!(chosen_text("", &one), DEFAULT_TEXT);
        assert_eq!(
            chosen_text("wasapi:b", &one),
            "Line 1 (Virtual Audio Cable)"
        );
        assert_eq!(chosen_text("wasapi:a", &one), "Speakers \u{2014} default");
        assert!(chosen_text("wasapi:gone", &one).contains("not found"));
        let two = vec![
            dev("alsa:x", "Card", "ALSA", true),
            dev("jack:y", "Card", "JACK", false),
        ];
        assert_eq!(chosen_text("jack:y", &two), "Card (JACK)");
    }
}
