// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The files that got another name when the start of the Android app moved them to the shared folder, because their old
//! one was taken there. A setting with the old path (the log of Ham > Log) finds its file here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Renames = BTreeMap<PathBuf, PathBuf>;

/// In the data folder of the app.
const FILE: &str = "moved-files.json";

fn load(data: &Path) -> Renames {
    std::fs::read_to_string(data.join(FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Adds the renames of this start.
#[cfg(any(target_os = "android", test))]
pub(super) fn note(data: &Path, new: &Renames) {
    if new.is_empty() {
        return;
    }
    let mut all = load(data);
    all.extend(new.clone());
    let text = serde_json::to_string_pretty(&all).unwrap_or_default();
    if let Err(e) = rusty_air_sdr_store::util::write_atomic(&data.join(FILE), text.as_bytes()) {
        log::warn!("the new names of moved files were not noted: {e}");
    }
}

/// Where the file that was at `path` is now. None: it is still there, or it did not get another name.
pub(super) fn find(data: &Path, path: &Path) -> Option<PathBuf> {
    if path.exists() {
        return None;
    }
    load(data).remove(path).filter(|p| p.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_that_got_another_name_is_found() {
        let t = std::env::temp_dir().join(format!("rasdr_renames_{}", std::process::id()));
        let (files, shared, data) = (t.join("files"), t.join("shared"), t.join("data"));
        for d in [&files, &shared, &data] {
            std::fs::create_dir_all(d).unwrap();
        }
        let old = files.join("log.adi");
        std::fs::write(&old, "mine").unwrap();
        std::fs::write(files.join("other.adi"), "x").unwrap();
        std::fs::write(shared.join("log.adi"), "of an earlier install").unwrap();
        assert_eq!(find(&data, &old), None);
        let mut done = crate::move_files::Moved::default();
        crate::move_files::move_top(&files, &shared, &mut done, &mut |_| {});
        note(&data, &done.renamed);
        assert_eq!(find(&data, &old), Some(shared.join("log_2.adi")));
        assert_eq!(std::fs::read_to_string(shared.join("log_2.adi")).unwrap(), "mine");
        // its own name was free: the caller looks there
        assert_eq!(find(&data, &files.join("other.adi")), None);
        let _ = std::fs::remove_dir_all(t);
    }
}
