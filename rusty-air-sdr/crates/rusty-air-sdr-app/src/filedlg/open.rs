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

/// [`read_file`] for a file whose path is kept in the settings: on Android its copy goes into a folder that stays.
pub fn keep_file(key: &str, clicked: bool, dialog: impl FnOnce() -> FileDialog) -> Option<PathBuf> {
    let p = read_file(key, clicked, dialog)?;
    #[cfg(any(target_os = "android", test))]
    if let Some(files) = super::files_dir() {
        return match keep(&p, &files.join("opened")) {
            Ok(to) => Some(to),
            Err(e) => {
                super::set_notice(format!("The file could not be kept: {e}."));
                None
            }
        };
    }
    Some(p)
}

/// Moves the copy `p` into `dir`; a file of the same name there is the one of an earlier pick.
#[cfg(any(target_os = "android", test))]
fn keep(p: &std::path::Path, dir: &std::path::Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let to = dir.join(p.file_name().unwrap_or_default());
    std::fs::rename(p, &to)?;
    crate::picker::discard(&[p.to_path_buf()]);
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_file_leaves_the_folder_of_the_picks() {
        let dir = std::env::temp_dir().join(format!("rasdr_keep_{}", std::process::id()));
        for text in ["one", "two"] {
            let p = dir.join("picked/1/cty.dat");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            let to = keep(&p, &dir.join("opened")).unwrap();
            assert_eq!((to.clone(), std::fs::read_to_string(&to).unwrap()), (dir.join("opened/cty.dat"), text.to_owned()));
            assert!(!dir.join("picked/1").exists());
        }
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
