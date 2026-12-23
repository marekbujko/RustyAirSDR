// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The plugin state that the user sets: safe mode (no plugin is loaded) and
//! the plugins that are disabled. It is the file `state.toml` in the user
//! plugin folder:
//!
//! ```toml
//! safe_mode = false
//! disabled = ["example_tone"]
//! ```
//!
//! The program reads it one time at the start, so a change has an effect
//! at the next start. Port of the safe mode and the enable / disable state
//! of the plugin manager of the C++ program (`core/src/plugin`).

use crate::manifest::is_id;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The name of the state file in the user plugin folder.
pub const STATE_FILE: &str = "state.toml";
/// The largest state file that is read.
const MAX_STATE: u64 = 64 << 10;
/// The most plugin ids in the list.
const MAX_DISABLED: usize = 1024;

/// What the user set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// No plugin is loaded.
    pub safe_mode: bool,
    /// The ids of the plugins that are not loaded.
    pub disabled: Vec<String>,
    /// Why the state file could not be read; empty when it could. `safe_mode` is then on.
    #[serde(skip)]
    pub damaged: String,
}

impl State {
    /// The state file of a plugin folder.
    pub fn path(dir: &Path) -> PathBuf {
        dir.join(STATE_FILE)
    }

    /// Reads the state of a plugin folder. A file that is not there gives
    /// the default state. A file that cannot be read gives safe mode,
    /// because the list of disabled plugins is then not known.
    pub fn load(dir: &Path) -> State {
        let path = State::path(dir);
        match State::read(&path) {
            Ok(mut s) => {
                s.disabled.retain(|id| is_id(id, 64));
                s.disabled.truncate(MAX_DISABLED);
                s
            }
            Err(why) => {
                let damaged = format!("{} cannot be read: {why}", path.display());
                log::warn!("{damaged}. No plugin is loaded");
                State { safe_mode: true, disabled: Vec::new(), damaged }
            }
        }
    }

    fn read(path: &Path) -> Result<State, String> {
        let meta = match std::fs::metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(State::default()),
            Err(e) => return Err(e.to_string()),
            Ok(m) => m,
        };
        if meta.len() > MAX_STATE {
            return Err(format!("it is larger than {} KiB", MAX_STATE >> 10));
        }
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        toml::from_str(&text).map_err(|e| crate::manifest::toml_error(&text, &e))
    }

    /// Where [`State::save`] keeps a state file that could not be read.
    pub fn kept_path(dir: &Path) -> PathBuf {
        dir.join(format!("{STATE_FILE}.bad"))
    }

    /// Writes the state into a plugin folder (the folder is made). The file of a state that is
    /// `damaged` is copied to [`State::kept_path`] first: the user can still look into it.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let text = toml::to_string(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = State::path(dir);
        if !self.damaged.is_empty() {
            let kept = State::kept_path(dir);
            std::fs::copy(&path, &kept).map_err(|e| format!("{}: {e}", kept.display()))?;
        }
        let part = dir.join(format!("{STATE_FILE}.part"));
        std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, &path)).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn is_disabled(&self, id: &str) -> bool {
        self.disabled.iter().any(|d| d == id)
    }

    /// Puts a plugin id into the disabled list, or removes it.
    pub fn set_enabled(&mut self, id: &str, on: bool) {
        self.disabled.retain(|d| d != id);
        if !on && is_id(id, 64) {
            self.disabled.push(id.to_string());
            self.disabled.sort();
        }
    }
}
