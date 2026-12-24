// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Where the notes of the Recording library are (`panels::audio::rec_notes`).

use std::path::{Path, PathBuf};

pub const NOTES: &str = "notes.json";
/// Names for the notes that [`notes_file`] tries.
const MOST_NOTES: usize = 50;

/// The file with the notes of the Recording library for the folder `dir`: `notes.json`. After a reinstall Android keeps
/// the file of the earlier install closed to the app; the notes are then in `notes_2.json`, and so on.
pub fn notes_file(dir: &Path) -> PathBuf {
    let closed = |p: &Path| cfg!(target_os = "android") && std::fs::File::open(p).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
    notes_file_in(dir, closed)
}

fn notes_file_in(dir: &Path, closed: impl Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(NOTES);
    // all closed: the app may not use the folder at all, and the first name is the right one again when it may
    (1..=MOST_NOTES).map(|n| if n == 1 { first.clone() } else { dir.join(format!("notes_{n}.json")) }).find(|p| !closed(p)).unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_of_an_earlier_install_do_not_stop_new_ones() {
        let dir = Path::new("/d");
        assert_eq!(notes_file_in(dir, |_| false), dir.join("notes.json"));
        assert_eq!(notes_file_in(dir, |p| p.ends_with("notes.json")), dir.join("notes_2.json"));
        assert_eq!(notes_file_in(dir, |p| !p.ends_with("notes_3.json")), dir.join("notes_3.json"));
        assert_eq!(notes_file_in(dir, |_| true), dir.join("notes.json"), "no access to the folder");
    }
}
