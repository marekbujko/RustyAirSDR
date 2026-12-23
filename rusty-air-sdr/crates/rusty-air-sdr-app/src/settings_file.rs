// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The file of the saved settings (`app.ron`).
//!
//! eframe writes its settings file in place, so a full storage or a crash
//! during the write cut it, and the next start was a new install. This is the
//! app's own file with the same name, place and format: it is written whole
//! or not at all (`rusty_air_sdr_store::saves`), a failed save is shown and
//! tried again, and each start keeps a copy of what it read (`app.ron.bak`)
//! for the case that the file cannot be read any more.
//!
//! eframe still has to write a file for the place of the window and the
//! memory of egui (the widths of the panels). That is now `window.ron`. The
//! app copies these two values into `app.ron` and makes `window.ron` again
//! from there when it is missing or damaged.

use rusty_air_sdr_core::files::{set_aside, write_atomic};
use rusty_air_sdr_store::saves;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Values = BTreeMap<String, String>;

/// The keys under which eframe keeps the window and egui's memory.
const WINDOW_KEYS: [&str; 2] = ["window", "egui"];

#[derive(Debug, Default, Clone)]
pub struct SettingsFile {
    path: PathBuf,
    values: Values,
    changed: bool,
    /// What the user must know about the start: the settings were damaged.
    pub note: Option<String>,
}

fn with_end(path: &Path, end: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(end);
    p.into()
}

fn parse(bytes: &[u8]) -> Option<Values> {
    ron::from_str(std::str::from_utf8(bytes).ok()?).ok()
}

fn text(v: &Values) -> Option<String> {
    ron::ser::to_string_pretty(v, Default::default()).map_err(|e| log::warn!("settings: {e}")).ok()
}

fn read(path: &Path) -> Option<Values> {
    parse(&std::fs::read(path).ok()?)
}

impl SettingsFile {
    /// Reads the settings file, or its copy when it is damaged.
    pub fn open(path: PathBuf) -> SettingsFile {
        let copy = with_end(&path, ".bak");
        let window = path.with_file_name("window.ron");
        let mut f = SettingsFile { path, ..SettingsFile::default() };
        match std::fs::read(&f.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // a new install, or the user removed the settings to start again
                let _ = std::fs::remove_file(&window);
                return f;
            }
            Ok(b) if let Some(v) = parse(&b) => {
                f.values = v;
                if std::fs::read(&copy).ok().as_ref() != Some(&b)
                    && let Err(e) = write_atomic(&copy, &b)
                {
                    log::warn!("cannot keep a copy of the settings: {e}");
                }
            }
            _ => {
                let kept = set_aside(&f.path).map(|p| format!(" The damaged file is kept as {}.", p.display())).unwrap_or_default();
                let now = match read(&copy) {
                    Some(v) => {
                        f.values = v;
                        f.changed = true;
                        "The settings from the last good start are used."
                    }
                    None => "There is no copy, so the app starts with the standard settings.",
                };
                f.note = Some(format!("The saved settings were damaged. {now}{kept}"));
            }
        }
        if read(&window).is_none() {
            let v = f.values.iter().filter(|(k, _)| WINDOW_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
            if let Some(t) = text(&v)
                && let Err(e) = write_atomic(&window, t.as_bytes())
            {
                log::warn!("cannot write {}: {e}", window.display());
            }
        }
        f
    }

    /// Opens the settings of a window with these options and gives eframe a
    /// file of its own. None when the system has no place for them.
    pub fn of_window(native: &mut eframe::NativeOptions) -> Option<SettingsFile> {
        let path = native.persistence_path.clone().or_else(|| Some(eframe::storage_dir("rustyairsdr")?.join("app.ron")))?;
        native.persistence_path = Some(path.with_file_name("window.ron"));
        Some(SettingsFile::open(path))
    }

    /// Takes the place of the window and egui's memory from eframe.
    pub fn take_window(&mut self, eframe: &dyn eframe::Storage) {
        for k in WINDOW_KEYS {
            if let Some(v) = eframe.get_string(k) {
                eframe::Storage::set_string(self, k, v);
            }
        }
    }
}

impl eframe::Storage for SettingsFile {
    fn get_string(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }

    fn set_string(&mut self, key: &str, value: String) {
        if self.values.get(key) != Some(&value) {
            self.values.insert(key.to_owned(), value);
            self.changed = true;
        }
    }

    fn remove_string(&mut self, key: &str) {
        self.changed |= self.values.remove(key).is_some();
    }

    /// Saves on a thread. `saves` keeps a failed save and tries it again.
    fn flush(&mut self) {
        if self.changed
            && let Some(t) = text(&self.values)
        {
            self.changed = false;
            saves::later(self.path.clone(), "settings", t.into_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::Storage as _;
    use std::time::Duration;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("rusty-air-sdr-settings-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn saved(f: &mut SettingsFile) {
        f.flush();
        assert!(saves::wait(Duration::from_secs(60)));
    }

    #[test]
    fn a_cut_settings_file_gives_the_copy() {
        let t = Dir::new("cut");
        let p = t.0.join("app.ron");
        let mut f = SettingsFile::open(p.clone());
        assert!(f.note.is_none() && f.values.is_empty());
        f.set_string("a", "x".repeat(5000));
        f.set_string("window", "place".into());
        saved(&mut f);
        // the next start reads it and keeps a copy
        let f = SettingsFile::open(p.clone());
        assert!(f.note.is_none() && f.get_string("a").is_some());
        // as the full storage left it
        let whole = std::fs::read(&p).unwrap();
        std::fs::write(&p, &whole[..4096]).unwrap();
        let mut f = SettingsFile::open(p.clone());
        assert_eq!(f.get_string("a").unwrap().len(), 5000);
        assert!(f.note.as_ref().unwrap().contains("last good start"), "{:?}", f.note);
        assert_eq!(std::fs::read(t.0.join("app.ron.corrupt")).unwrap().len(), 4096);
        saved(&mut f);
        assert_eq!(std::fs::read(&p).unwrap(), whole, "the settings are whole again");
        // no copy: the standard settings, and the user is told
        std::fs::remove_file(t.0.join("app.ron.bak")).unwrap();
        std::fs::write(&p, "").unwrap();
        let f = SettingsFile::open(p);
        assert!(f.values.is_empty() && f.note.unwrap().contains("standard settings"));
    }

    #[test]
    fn eframe_has_its_own_file() {
        let t = Dir::new("window");
        let p = t.0.join("app.ron");
        // the file of an earlier version of the app, as eframe wrote it
        std::fs::write(&p, "{\n    \"window\": \"w\",\n    \"egui\": \"e\",\n    \"rusty-air-sdr-settings\": \"(a:1)\",\n}").unwrap();
        let mut native = eframe::NativeOptions { persistence_path: Some(p.clone()), ..Default::default() };
        let f = SettingsFile::of_window(&mut native).unwrap();
        let window = t.0.join("window.ron");
        assert_eq!(native.persistence_path.as_ref(), Some(&window));
        assert_eq!(f.get_string("rusty-air-sdr-settings").as_deref(), Some("(a:1)"));
        assert_eq!(read(&window).unwrap(), Values::from([("window".into(), "w".into()), ("egui".into(), "e".into())]));
        // settings that the user removed do not come back
        std::fs::remove_file(&p).unwrap();
        assert!(SettingsFile::open(p).values.is_empty() && !window.exists());
    }
}
