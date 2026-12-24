// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Profiles (File > Profiles…, Settings > Profiles; "workspaces" in the
//! files and the code): named copies of all the settings of the app
//! (source, mode, frequency, view, panels that are open). Each one is a
//! JSON file in the `workspaces` folder beside the saved settings, so a
//! file can be copied to another computer.

use crate::settings::Settings;
use crate::widgets::{phone_bar::small_button, sheet};
use std::path::{Path, PathBuf};

/// The folder of the workspace files (None: the system gives no data folder).
pub fn dir() -> Option<PathBuf> {
    // Android has no such folder: the data folder of the app there (`android::set_folders`)
    let android = || cfg!(target_os = "android").then(|| std::env::var_os("RUSTYAIRSDR_DATA_DIR").map(PathBuf::from)).flatten();
    eframe::storage_dir("rustyairsdr").or_else(android).map(|d| d.join("workspaces"))
}

/// A name that is safe as a file name: letters, digits, space, "-" and "_".
pub fn clean_name(name: &str) -> String {
    let n: String = name.trim().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).take(48).collect();
    n.trim().to_owned()
}

fn path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{}.json", clean_name(name)))
}

/// The names of the saved workspaces, in the order of the alphabet.
pub fn list(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            (p.extension().and_then(|x| x.to_str()) == Some("json")).then(|| p.file_stem()?.to_str().map(str::to_owned)).flatten()
        })
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

pub fn save(dir: &Path, name: &str, s: &Settings) -> Result<(), String> {
    if clean_name(name).is_empty() {
        return Err("Give the profile a name (letters and digits).".to_owned());
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    let p = path(dir, name);
    rusty_air_sdr_store::util::write_atomic(&p, text.as_bytes()).map_err(|e| format!("cannot write {}: {e}", p.display()))
}

pub fn load(dir: &Path, name: &str) -> Result<Settings, String> {
    load_file(&path(dir, name))
}

/// Reads a workspace file (also one from another computer).
pub fn load_file(p: &Path) -> Result<Settings, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    serde_json::from_str::<Settings>(&text).map(Settings::sanitized).map_err(|e| format!("{} is not a profile file: {e}", p.display()))
}

pub fn delete(dir: &Path, name: &str) -> Result<(), String> {
    let p = path(dir, name);
    std::fs::remove_file(&p).map_err(|e| format!("cannot delete {}: {e}", p.display()))
}

/// What the user must confirm, with the name of the profile.
#[derive(Clone, PartialEq)]
enum Ask {
    Delete(String),
    Replace(String),
}

/// The controls: the list with Load and Delete, "Save as", and the file import and export (Settings > Profiles).
pub fn ui(ui: &mut egui::Ui, s: &mut Settings) {
    match dir() {
        Some(dir) => ui_in(ui, s, &dir),
        None => drop(ui.weak("This system gives no folder for the files of the profiles.")),
    }
}

pub(crate) fn ui_in(ui: &mut egui::Ui, s: &mut Settings, dir: &Path) {
    let (msg_id, name_id, ask_id) = (egui::Id::unique("workspace-message"), egui::Id::unique("workspace-name"), egui::Id::unique("workspace-ask"));
    let mut msg: Option<Result<String, String>> = None;
    let mut ask = ui.data(|d| d.get_temp::<Option<Ask>>(ask_id)).flatten();
    ui.vertical(|ui| {
        sheet::phone(ui);
        let names = list(dir);
        if names.is_empty() {
            ui.weak("No profile is saved yet. Give a name and press \"Save as\": all the settings go into it.");
        }
        for name in &names {
            ui.horizontal_wrapped(|ui| {
                if ask == Some(Ask::Delete(name.clone())) {
                    ui.label(format!("Delete \"{name}\"?"));
                    if ui.button("Cancel").clicked() {
                        ask = None;
                    }
                    if ui.button("Delete").clicked() {
                        msg = Some(delete(dir, name).map(|()| format!("Deleted \"{name}\".")));
                    }
                    return;
                }
                ui.label(name);
                if small_button(ui, "Load").on_hover_text("Use the settings of this profile now").clicked() {
                    msg = Some(load(dir, name).map(|l| {
                        *s = l;
                        format!("Loaded \"{name}\".")
                    }));
                }
                if small_button(ui, "Delete…").on_hover_text("Delete the file of this profile").clicked() {
                    ask = Some(Ask::Delete(name.clone()));
                }
            });
        }
        let row = ui.horizontal_wrapped(|ui| {
            let mut name = ui.data(|d| d.get_temp::<String>(name_id)).unwrap_or_default();
            let edit = ui.add(egui::TextEdit::singleline(&mut name).hint_text("name").desired_width(140.0));
            edit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Profile name"));
            if ui.button("Save as").on_hover_text("Save all the settings as they are now, under this name").clicked() {
                let clean = clean_name(&name);
                if !clean.is_empty() && path(dir, &clean).exists() {
                    ask = Some(Ask::Replace(clean));
                } else {
                    msg = Some(save(dir, &name, s).map(|()| format!("Saved \"{clean}\".")));
                }
            }
            ui.data_mut(|d| d.insert_temp(name_id, name));
            edit.has_focus()
        });
        sheet::keep_in_view(ui, name_id.with("view"), row.response.rect, row.inner);
        if let Some(Ask::Replace(name)) = ask.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Replace \"{name}\" with the settings as they are now?"));
                if ui.button("Cancel").clicked() {
                    ask = None;
                }
                if ui.button("Replace").clicked() {
                    msg = Some(save(dir, &name, s).map(|()| format!("Saved \"{name}\".")));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if small_button(ui, "Import file…").clicked()
                && let Some(p) = crate::filedlg::FileDialog::new().add_filter("Profile", &["json"]).pick_file()
            {
                msg = Some(load_file(&p).map(|l| {
                    *s = l;
                    "Loaded the file.".to_owned()
                }));
            }
            if small_button(ui, "Export file…").clicked()
                && let Some(p) = crate::filedlg::FileDialog::new().add_filter("Profile", &["json"]).set_file_name("rusty-air-sdr-profile.json").save_file()
            {
                msg = Some(serde_json::to_string_pretty(s).map_err(|e| e.to_string()).and_then(|t| crate::filedlg::written(&p, rusty_air_sdr_store::util::write_atomic(&p, t.as_bytes())).map_err(|e| e.to_string())).map(|()| "Saved the file.".to_owned()));
            }
        });
        if let Some(m) = msg {
            ask = None;
            ui.data_mut(|d| d.insert_temp(msg_id, m));
        }
        match ui.data(|d| d.get_temp::<Result<String, String>>(msg_id)) {
            Some(Ok(t)) => drop(ui.weak(t)),
            Some(Err(t)) => drop(ui.colored_label(ui.visuals().error_fg_color, t)),
            None => {}
        }
    });
    ui.data_mut(|d| d.insert_temp(ask_id, ask));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_list_load_delete() {
        let dir = std::env::temp_dir().join(format!("rusty-air-sdr-ws-{}", std::process::id()));
        let mut s = Settings::default();
        (s.center, s.zoom, s.show_left) = (433.92e6, 4.0, false);
        assert!(save(&dir, "  ", &s).is_err());
        save(&dir, "Field day/../x", &s).unwrap();
        save(&dir, "airband", &Settings::default()).unwrap();
        // the name cannot leave the folder
        assert_eq!(list(&dir), ["airband", "Field dayx"]);
        let l = load(&dir, "Field dayx").unwrap();
        assert_eq!((l.center, l.zoom, l.show_left), (433.92e6, 4.0, false));
        delete(&dir, "airband").unwrap();
        assert_eq!(list(&dir), ["Field dayx"]);
        assert!(load(&dir, "airband").is_err());
        std::fs::write(dir.join("bad.json"), "{ not json").unwrap();
        assert!(load(&dir, "bad").is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Delete and "Save as" over a saved name ask first and name the profile.
    #[test]
    fn what_cannot_be_undone_asks_first() {
        use egui_kittest::{Harness, kittest::Queryable as _};
        let dir = std::env::temp_dir().join(format!("rusty-air-sdr-ws-ask-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let d = dir.clone();
        let mut h = Harness::builder().with_size(egui::vec2(390.0, 500.0)).build_ui_state(move |ui, s: &mut Settings| ui_in(ui, s, &d), Settings::default());
        let press = |h: &mut Harness<'_, Settings>, label: &str| {
            h.get_by_label(label).click();
            h.run();
        };
        h.get_by_label("Profile name").focus();
        h.run();
        h.get_by_label("Profile name").type_text("airband");
        h.run();
        press(&mut h, "Save as");
        assert_eq!(list(&dir), ["airband"]);
        h.state_mut().center = 433.92e6;
        press(&mut h, "Save as");
        assert_ne!(load(&dir, "airband").unwrap().center, 433.92e6);
        press(&mut h, "Cancel");
        assert!(h.query_by_label("Replace").is_none());
        press(&mut h, "Save as");
        press(&mut h, "Replace");
        assert_eq!(load(&dir, "airband").unwrap().center, 433.92e6);
        press(&mut h, "Delete…");
        h.get_by_label("Delete \"airband\"?");
        press(&mut h, "Cancel");
        assert_eq!(list(&dir), ["airband"]);
        press(&mut h, "Delete…");
        press(&mut h, "Delete");
        assert!(list(&dir).is_empty() && h.query_by_label("Cancel").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
