// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The buttons that open a file. On a desktop computer a dialog of the system gives the file at once. On Android the
//! picker of the system gives a copy of it later, so a button asks here in each frame, not only when it is clicked.

use super::FileDialog;
use std::path::PathBuf;

/// The file for the button `key` (a name that no other button has), once. `dialog` makes the dialog of a desktop
/// computer. For a file that is read now: the next start of the Android app deletes the copy ([`keep_file`]).
pub fn read_file(key: &str, clicked: bool, dialog: impl FnOnce() -> FileDialog) -> Option<PathBuf> {
    #[cfg(any(target_os = "android", test))]
    {
        let _ = dialog;
        if clicked {
            // a failure leaves a notice
            let _ = crate::picker::start(crate::picker::PickFor::Button(crate::picker::button(key)));
        }
        crate::picker::take(crate::picker::button(key))
    }
    #[cfg(not(any(target_os = "android", test)))]
    {
        let _ = key;
        if clicked { dialog().pick_file() } else { None }
    }
}

/// A copy that was replaced is deleted when it is larger than this, bytes (a recording). A small one stays, for a saved
/// profile can still name it.
#[cfg(any(target_os = "android", test))]
const LARGE: u64 = 20_000_000;

/// [`read_file`] for a file whose path is kept in the settings: on Android its copy goes into a folder that stays.
/// `before`: the path that the settings have now.
pub fn keep_file(key: &str, clicked: bool, before: &std::path::Path, dialog: impl FnOnce() -> FileDialog) -> Option<PathBuf> {
    let p = read_file(key, clicked, dialog)?;
    #[cfg(not(any(target_os = "android", test)))]
    let _ = before;
    #[cfg(any(target_os = "android", test))]
    if let Some(files) = super::files_dir() {
        let dir = files.join("opened");
        return match keep(&p, &dir) {
            Ok(to) => {
                forget_large(before, &dir, LARGE);
                Some(to)
            }
            Err(e) => {
                super::set_notice(format!("The file could not be kept: {e}."));
                None
            }
        };
    }
    Some(p)
}

/// Moves the copy `p` into `dir`, in the folder of its pick: another pick can have a file of the same name.
#[cfg(any(target_os = "android", test))]
fn keep(p: &std::path::Path, dir: &std::path::Path) -> std::io::Result<PathBuf> {
    let pick = p.parent().unwrap_or(p);
    let to = dir.join(pick.file_name().unwrap_or_default());
    std::fs::create_dir_all(dir)?;
    std::fs::rename(pick, &to)?;
    Ok(to.join(p.file_name().unwrap_or_default()))
}

/// The settings do not name this file of [`keep_file`] any more: a large copy goes. For a caller that reads the new file
/// before it gives up the old one.
pub fn forget_kept(p: &std::path::Path) {
    #[cfg(any(target_os = "android", test))]
    if let Some(files) = super::files_dir() {
        forget_large(p, &files.join("opened"), LARGE);
    }
    #[cfg(not(any(target_os = "android", test)))]
    let _ = p;
}

/// Deletes the copy `p` in `dir` when it is larger than `large`.
#[cfg(any(target_os = "android", test))]
fn forget_large(p: &std::path::Path, dir: &std::path::Path, large: u64) {
    if let Some(pick) = p.parent().filter(|d| d.parent() == Some(dir))
        && p.metadata().is_ok_and(|m| m.len() > large)
    {
        let _ = std::fs::remove_dir_all(pick);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_file_leaves_the_folder_of_the_picks() {
        let dir = std::env::temp_dir().join(format!("rasdr_keep_{}", std::process::id()));
        let mut kept = Vec::new();
        for text in ["one", "two"] {
            let p = dir.join("picked").join(text).join("cty.dat");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            kept.push(keep(&p, &dir.join("opened")).unwrap());
            assert!(!p.exists() && kept[0].ends_with("opened/one/cty.dat"), "{kept:?}");
        }
        // two files of one name do not replace each other
        assert_eq!(kept.iter().map(|p| std::fs::read_to_string(p).unwrap()).collect::<Vec<_>>(), ["one", "two"]);
        forget_large(&kept[0], &dir.join("opened"), 3);
        forget_large(&kept[1], &dir, 2);
        assert!(kept[0].exists() && kept[1].exists());
        forget_large(&kept[0], &dir.join("opened"), 2);
        assert!(!kept[0].exists() && kept[1].exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_picked_file_goes_to_its_button_only() {
        crate::picker::give(crate::picker::button("test-a"), "/picked/1/a.csv".into());
        assert_eq!(read_file("test-b", false, FileDialog::new), None);
        assert_eq!(read_file("test-a", false, FileDialog::new), Some("/picked/1/a.csv".into()));
        assert_eq!(read_file("test-a", false, FileDialog::new), None);
    }
}
