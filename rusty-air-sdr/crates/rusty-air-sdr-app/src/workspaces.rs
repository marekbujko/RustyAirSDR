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
use std::sync::Arc;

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
    load_file(&listed(dir, name)?)
}

/// The file of a name of `list`, as it is: a file copied into the folder can have a name that `clean_name` changes.
fn listed(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let file = format!("{name}.json");
    if Path::new(&file).file_name() != Some(file.as_ref()) {
        return Err(format!("\"{name}\" is not a name of a profile"));
    }
    Ok(dir.join(file))
}

/// Reads a workspace file (also one from another computer).
pub fn load_file(p: &Path) -> Result<Settings, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    let v = serde_json::from_str::<serde_json::Value>(&text).map_err(|e| format!("{} is not a profile file: {e}", p.display()))?;
    // each field has a default, so any other JSON file would give the settings of a new install
    if !["source", "mode", "center"].iter().all(|k| v.get(k).is_some()) {
        return Err(format!("{} is not a profile file of RustyAirSDR", p.display()));
    }
    serde_json::from_value::<Settings>(v).map(Settings::sanitized).map_err(|e| format!("{} is not a profile file: {e}", p.display()))
}

pub fn delete(dir: &Path, name: &str) -> Result<(), String> {
    let p = listed(dir, name)?;
    std::fs::remove_file(&p).map_err(|e| format!("cannot delete {}: {e}", p.display()))
}

/// Set for one frame when a profile was loaded: its source must be opened.
pub(crate) fn loaded_id() -> egui::Id {
    egui::Id::unique("workspace-loaded")
}

/// Neither a load nor its undo switches the amplifier or the antenna power of a radio on: only the user does.
fn powers_off(s: &mut Settings) {
    (s.rf_amp, s.bias_tee, s.bias_tee_radio) = (false, false, None);
}

/// A question stands for so long before its answer works: the answer can be where the button was that asked, and a
/// double click must not give it.
const ANSWER_AFTER: f64 = 0.6;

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
    let undo_id = egui::Id::unique("workspace-undo");
    let mut msg: Option<Result<String, String>> = None;
    let now = ui.input(|i| i.time);
    let (mut ask, since) = ui.data(|d| d.get_temp::<(Option<Ask>, f64)>(ask_id)).unwrap_or_default();
    let was = ask.clone();
    // the settings before a load
    let mut before: Option<Settings> = None;
    let answer = now - since >= ANSWER_AFTER;
    ui.vertical(|ui| {
        sheet::phone(ui);
        let names = list(dir);
        if names.is_empty() {
            ui.weak("No profile is saved yet. Give a name and press \"Save as\": the radio, the mode, the view and the settings of this window go into it.");
        }
        for name in &names {
            ui.horizontal_wrapped(|ui| {
                if ask == Some(Ask::Delete(name.clone())) {
                    ui.label(format!("Delete \"{name}\"?"));
                    if ui.button("Cancel").clicked() {
                        ask = None;
                    }
                    if ui.add_enabled(answer, egui::Button::new("Delete")).clicked() {
                        msg = Some(delete(dir, name).map(|()| format!("Deleted \"{name}\".")));
                    }
                    return;
                }
                ui.label(name);
                if small_button(ui, "Load").on_hover_text("Use the settings of this profile now").clicked() {
                    msg = Some(load(dir, name).map(|l| {
                        before = Some(std::mem::replace(s, l));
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
            if ui.button("Save as").on_hover_text("Save the radio, the mode, the view and the settings of this window as they are now, under this name").clicked() {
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
                if ui.add_enabled(answer, egui::Button::new("Replace")).clicked() {
                    msg = Some(save(dir, &name, s).map(|()| format!("Saved \"{name}\".")));
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            let clicked = small_button(ui, "Import file…").clicked();
            if let Some(p) = crate::filedlg::read_file("profile", clicked, || crate::filedlg::FileDialog::new().add_filter("Profile", &["json"])) {
                msg = Some(load_file(&p).map(|l| {
                    before = Some(std::mem::replace(s, l));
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
            ui.data_mut(|d| {
                d.insert_temp(msg_id, m);
                d.remove_temp::<Arc<Settings>>(undo_id);
            });
        }
        let mut loaded = before.is_some();
        if loaded {
            powers_off(s);
        }
        if let Some(b) = before {
            ui.data_mut(|d| d.insert_temp(undo_id, Arc::new(b)));
        }
        match ui.data(|d| d.get_temp::<Result<String, String>>(msg_id)) {
            Some(Ok(t)) => drop(ui.weak(t)),
            Some(Err(t)) => drop(ui.colored_label(ui.visuals().error_fg_color, t)),
            None => {}
        }
        if let Some(old) = ui.data(|d| d.get_temp::<Arc<Settings>>(undo_id))
            && small_button(ui, "Undo the load").on_hover_text("Back to the settings before the profile").clicked()
        {
            *s = (*old).clone();
            powers_off(s);
            loaded = true;
            ui.data_mut(|d| {
                d.insert_temp(msg_id, Ok::<String, String>("The settings are as before.".to_owned()));
                d.remove_temp::<Arc<Settings>>(undo_id);
            });
        }
        if loaded {
            ui.data_mut(|d| d.insert_temp(loaded_id(), true));
        }
    });
    let since = if ask == was { since } else { now };
    if ask.is_some() && now - since < ANSWER_AFTER {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    ui.data_mut(|d| d.insert_temp(ask_id, (ask, since)));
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
        let mut h = Harness::builder().with_step_dt(0.1).with_size(egui::vec2(390.0, 500.0)).build_ui_state(move |ui, s: &mut Settings| ui_in(ui, s, &d), Settings::default());
        let press = |h: &mut Harness<'_, Settings>, label: &str| {
            h.get_by_label(label).click();
            h.run();
            // a question takes its answer after a moment
            h.run_steps(8);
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
        // a double click on "Delete…" does not answer the question
        h.get_by_label("Delete…").click();
        h.step();
        h.step();
        h.get_by_label("Delete").click();
        h.step();
        h.step();
        assert_eq!(list(&dir), ["airband"]);
        h.run_steps(8);
        press(&mut h, "Delete");
        assert!(list(&dir).is_empty() && h.query_by_label("Cancel").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_of_the_list_is_its_own_file() {
        let dir = std::env::temp_dir().join(format!("rusty-air-sdr-ws-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        save(&dir, "Airband", &Settings::default()).unwrap();
        let long = "n".repeat(60);
        for copied in ["Air.band", &long] {
            std::fs::copy(dir.join("Airband.json"), dir.join(format!("{copied}.json"))).unwrap();
            assert!(load(&dir, copied).is_ok());
            delete(&dir, copied).unwrap();
            assert_eq!(list(&dir), ["Airband"]);
        }
        assert!(delete(&dir, "../Airband").is_err() && load(&dir, "x/../Airband").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_json_file_is_refused_and_a_load_can_be_undone() {
        use egui_kittest::{Harness, kittest::Queryable as _};
        let dir = std::env::temp_dir().join(format!("rusty-air-sdr-ws-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        save(&dir, "fm", &Settings::default()).unwrap();
        std::fs::write(dir.join("other.json"), r#"{"name":"some other program"}"#).unwrap();
        assert!(load(&dir, "other").unwrap_err().contains("not a profile"));
        delete(&dir, "other").unwrap();
        let mine = Settings { center: 433.92e6, rf_amp: true, bias_tee: true, ..Settings::default() };
        let d = dir.clone();
        let mut h = Harness::builder().with_size(egui::vec2(390.0, 500.0)).build_ui_state(move |ui, s: &mut Settings| ui_in(ui, s, &d), mine);
        h.get_by_label("Load").click();
        h.run();
        assert_ne!(h.state().center, 433.92e6);
        assert!(h.ctx.data(|d| d.get_temp::<bool>(loaded_id())).is_some());
        h.get_by_label("Undo the load").click();
        h.run();
        assert!(!h.state().rf_amp && !h.state().bias_tee);
        assert!(h.state().center == 433.92e6 && h.query_by_label("Undo the load").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
