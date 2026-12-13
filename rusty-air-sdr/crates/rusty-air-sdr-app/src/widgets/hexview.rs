// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The read-only hex view of a decode's raw bytes (offset, hex, text), in
//! the detail of the Decodes table and of History. The text can be selected
//! and copied; the buttons copy the whole dump or the bytes as plain hex.

use egui::Ui;
use rusty_air_sdr_core::rawhex;

/// Longest dump shown; the rest is cut (the copy buttons still copy all).
const SHOW_BYTES: usize = 64 * 1024;

/// Show `bytes` as a hex dump under a "Raw bytes" heading. `id` keeps the
/// open/closed state apart between views.
pub fn show(ui: &mut Ui, id: &str, bytes: &[u8]) {
    egui::CollapsingHeader::new(format!("Raw bytes ({})", bytes.len()))
        .id_salt(("hexview", id))
        .default_open(true)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if ui
                    .small_button("Copy hex")
                    .on_hover_text("Copy the bytes as one line of hex")
                    .clicked()
                {
                    ui.ctx().copy_text(rawhex::to_hex(bytes));
                }
                if ui
                    .small_button("Copy dump")
                    .on_hover_text("Copy the offset / hex / text view")
                    .clicked()
                {
                    ui.ctx().copy_text(rawhex::dump(bytes));
                }
            });
            let mut text = rawhex::dump(&bytes[..bytes.len().min(SHOW_BYTES)]);
            if bytes.len() > SHOW_BYTES {
                text.push_str(&format!("... {} more bytes (Copy hex copies all)\n", bytes.len() - SHOW_BYTES));
            }
            let mut view: &str = text.trim_end();
            ui.add(
                egui::TextEdit::multiline(&mut view)
                    .id_salt(("hexview-text", id))
                    .font(egui::TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(1),
            );
        });
}
