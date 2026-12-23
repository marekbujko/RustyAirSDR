// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The line at the top of the window, on the desktop and on the phone, when
//! the app cannot save its own files or found its settings damaged. It stays
//! until the save works or the user closes it.

use egui::{Panel, RichText, Ui, vec2};
use rusty_air_sdr_store::saves::{self, Failure};
use std::io::ErrorKind;

#[derive(Default)]
pub struct SaveNote {
    /// The settings were damaged at the start.
    damaged: Option<String>,
    /// The failure that the user closed.
    closed: String,
}

/// What failed, why, and what to do next.
fn text(f: &[Failure]) -> Option<String> {
    let first = f.first()?;
    let mut what: Vec<&str> = f.iter().map(|f| f.what).collect();
    what.sort_unstable();
    what.dedup();
    let folder = first.path.parent().unwrap_or(&first.path).display();
    let (why, todo) = match first.kind {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => ("the storage is full".to_owned(), "Free some space".to_owned()),
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => ("the app may not write there".to_owned(), format!("Allow writing in {folder}")),
        _ => (first.error.clone(), format!("Check the folder {folder}")),
    };
    Some(format!("Not saved: {} ({why}). {todo}, then press Try again. Otherwise the changes are lost when the app closes.", what.join(", ")))
}

impl SaveNote {
    pub fn new(damaged: Option<String>) -> SaveNote {
        SaveNote { damaged, ..SaveNote::default() }
    }

    pub fn ui(&mut self, ui: &mut Ui, phone: bool) {
        let failed = text(&saves::failures()).filter(|t| *t != self.closed);
        if failed.is_none() && self.damaged.is_none() {
            if saves::failures().is_empty() {
                // the next failure is a new one
                self.closed.clear();
            }
            return;
        }
        let size = if phone { vec2(72.0, 40.0) } else { vec2(0.0, 0.0) };
        Panel::top("save-note").show(ui, |ui| {
            let button = |ui: &mut Ui, text: &str, tip: &str| ui.add(egui::Button::new(text).min_size(size)).on_hover_text(tip).clicked();
            if let Some(t) = failed {
                ui.add(egui::Label::new(RichText::new(&t).color(ui.visuals().error_fg_color)).wrap());
                ui.horizontal(|ui| {
                    if button(ui, "Try again", "Save now. The app also tries again by itself every half minute") {
                        saves::retry();
                    }
                    if button(ui, "Close", "Hide this line. The app goes on trying to save") {
                        self.closed = t;
                    }
                });
            } else if let Some(t) = &self.damaged {
                ui.add(egui::Label::new(RichText::new(t).color(ui.visuals().warn_fg_color)).wrap());
                if button(ui, "Close", "Hide this line") {
                    self.damaged = None;
                }
            }
            // eframe saves only when it draws: the next try
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(30));
            ui.add_space(2.0);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_says_what_why_and_what_next() {
        assert_eq!(text(&[]), None);
        let f = |what, kind| Failure { path: "/data/x.json".into(), what, kind, error: "odd error".into() };
        let t = text(&[f("settings", ErrorKind::StorageFull), f("presets", ErrorKind::StorageFull), f("presets", ErrorKind::StorageFull)]).unwrap();
        assert!(t.starts_with("Not saved: presets, settings (the storage is full). Free some space"), "{t}");
        assert!(text(&[f("settings", ErrorKind::PermissionDenied)]).unwrap().contains("Allow writing in /data"));
        assert!(text(&[f("settings", ErrorKind::Other)]).unwrap().contains("odd error"));
    }
}
