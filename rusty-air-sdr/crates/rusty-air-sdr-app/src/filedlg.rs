// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The file dialogs of the app: [`FileDialog`] with "open", "save" and
//! "choose a folder".
//!
//! On Windows, Linux and macOS they are the dialogs of the system (`rfd`).
//!
//! Android has no such dialog for a native app, so the app uses one folder:
//! `Download/RustyAirSDR` ([`shared_dir`]), which each file manager opens.
//! Android 11 and later let an app write there without a permission; on an
//! older Android the app asks for it at the first recording or save. Without
//! it, the folder is the files folder of the app
//! (`Android/data/io.github.ruslanjan.rustyairsdr/files`, [`files_dir`]),
//! which file managers cannot open on Android 11 and later. There:
//! * "save" writes the file with the proposed name into that folder;
//! * "choose a folder" gives that folder;
//! * "open" gives nothing; the Source section lists the recordings of the
//!   folder ([`list_files`]).
//!
//! Each call on Android leaves a notice ([`take_notice`]) that the app shows.

#[cfg(not(any(target_os = "android", test)))]
pub use rfd::FileDialog;

// The tests never open a dialog of the system: they use the folder.
#[cfg(any(target_os = "android", test))]
pub use fallback::FileDialog;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The environment variable with the files folder (the Android app sets it).
pub const FILES_DIR_ENV: &str = "RUSTYAIRSDR_FILES_DIR";

static NOTICE: Mutex<Option<String>> = Mutex::new(None);

/// The folder that the dialogs use on Android (None on the desktop).
pub fn files_dir() -> Option<PathBuf> {
    std::env::var_os(FILES_DIR_ENV).filter(|d| !d.is_empty()).map(PathBuf::from)
}

/// The shared folder, once the app may write there.
static SHARED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The folder for the files that the user takes from the app (recordings,
/// exports) on Android: `Download/RustyAirSDR`. `None` on the desktop, and
/// while the app may not write there.
pub fn shared_dir() -> Option<PathBuf> {
    SHARED.lock().ok().and_then(|s| s.clone())
}

/// [`shared_dir`]; on an older Android without the permission, Android asks
/// the user for it, and a later call gives the folder.
pub fn ask_shared_dir() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    if shared_dir().is_none()
        && let Some(d) = crate::android::shared_dir(true)
    {
        use_shared_dir(d);
    }
    shared_dir()
}

/// The app may write to `d` from now on. The recordings that an older
/// version left in the app's own folder are moved there, once per start and
/// before any new recording can go to the old place.
#[cfg(target_os = "android")]
pub fn use_shared_dir(d: PathBuf) {
    if let Ok(mut s) = SHARED.lock() {
        *s = Some(d.clone());
    }
    static MOVE: std::sync::Once = std::sync::Once::new();
    MOVE.call_once(|| {
        let Some(files) = files_dir() else { return };
        let r = std::thread::Builder::new().name("move-recordings".into()).spawn(move || {
            let (mut moved, mut failed) = (0, 0);
            for sub in ["Recordings", "Clips"] {
                let (m, f) = crate::move_files::move_tree(&files.join(sub), &d.join(sub));
                moved += m;
                failed += f;
            }
            if moved + failed > 0 {
                log::info!("{moved} recordings moved to {}, {failed} not moved", d.display());
            }
            if moved > 0 {
                set_notice(format!("{moved} recording files moved to {}", d.display()));
            }
        });
        if let Err(e) = r {
            log::warn!("the recordings were not moved: {e}");
        }
    });
}

/// `dir`, a folder of the user's settings, in the shared folder when it was
/// in the app's own folder `files` (a setting of an older version).
pub fn in_shared(dir: &Path, files: &Path, shared: &Path) -> Option<PathBuf> {
    dir.strip_prefix(files).ok().map(|rest| shared.join(rest))
}

/// The folder for the recordings of a tool: `Recordings/<sub>` of the shared
/// folder on Android, else `other`.
pub fn recordings_or(sub: &str, other: PathBuf) -> PathBuf {
    shared_dir().map_or(other, |d| d.join("Recordings").join(sub))
}

/// Makes the folder `dir` and a file in it, to see that a recording can be
/// saved there: Android makes some folders in which an app can write nothing.
pub fn check_writable(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let p = dir.join(format!("rustyairsdr-test-{}-{now}.tmp", std::process::id()));
    std::fs::write(&p, b"test")?;
    std::fs::remove_file(&p)
}

/// The text that the last dialog left for the user (Android), taken once.
pub fn take_notice() -> Option<String> {
    NOTICE.lock().ok().and_then(|mut n| n.take())
}

pub(crate) fn set_notice(text: String) {
    if let Ok(mut n) = NOTICE.lock() {
        *n = Some(text);
    }
}

/// The files of `dir` whose extension is in `extensions` (lower case, no
/// dot; empty = all files), newest first, at most `max`.
/// The file names of IQ recordings that File > Open IQ file and the phone's file list offer.
pub const IQ_EXTENSIONS: [&str; 11] = ["cu8", "cs8", "cs16", "ci16", "cf32", "iq", "raw", "bin", "wav", "sigmf-meta", "sigmf-data"];

/// The IQ recordings in `dir` (`list_files` with `IQ_EXTENSIONS`), without the data file of a
/// SigMF pair: that one is listed by its `.sigmf-meta`.
pub fn list_iq_files(dir: &Path, max: usize) -> Vec<PathBuf> {
    let mut v = list_files(dir, &IQ_EXTENSIONS, usize::MAX);
    v.retain(|p| !(p.extension().is_some_and(|x| x.eq_ignore_ascii_case("sigmf-data")) && p.with_extension("sigmf-meta").exists()));
    v.truncate(max);
    v
}

pub fn list_files(dir: &Path, extensions: &[&str], max: usize) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            extensions.is_empty() || extensions.contains(&ext.as_str())
        })
        .map(|p| (p.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p))
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    v.into_iter().take(max).map(|(_, p)| p).collect()
}

#[cfg(any(target_os = "android", test))]
mod fallback {
    use super::{ask_shared_dir, files_dir, set_notice};
    use std::path::{Path, PathBuf};

    /// The part of `rfd::FileDialog` that the app uses, on one fixed folder.
    #[derive(Debug, Default, Clone)]
    pub struct FileDialog {
        file_name: Option<String>,
        dir: Option<PathBuf>,
    }

    impl FileDialog {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn set_title(self, _title: impl Into<String>) -> Self {
            self
        }

        pub fn add_filter(self, _name: impl Into<String>, _extensions: &[impl ToString]) -> Self {
            self
        }

        pub fn set_file_name(mut self, name: impl Into<String>) -> Self {
            self.file_name = Some(name.into());
            self
        }

        #[cfg_attr(test, allow(dead_code))]
        pub fn set_directory(self, _path: impl AsRef<Path>) -> Self {
            self
        }

        /// The folder for the tests (the app's folder comes from the environment).
        #[cfg(test)]
        pub fn in_dir(mut self, dir: impl Into<PathBuf>) -> Self {
            self.dir = Some(dir.into());
            self
        }

        fn folder(&self) -> Option<PathBuf> {
            let d = self.dir.clone().or_else(ask_shared_dir).or_else(files_dir)?;
            std::fs::create_dir_all(&d).ok()?;
            Some(d)
        }

        pub fn pick_file(self) -> Option<PathBuf> {
            set_notice(match self.folder() {
                Some(d) => format!("Android has no file dialog here. Copy the file to {} and open it from the Source section.", d.display()),
                None => "No folder for files is available.".to_owned(),
            });
            None
        }

        pub fn pick_folder(self) -> Option<PathBuf> {
            let d = self.folder();
            set_notice(match &d {
                Some(d) => format!("The folder is {}.", d.display()),
                None => "No folder for files is available.".to_owned(),
            });
            d
        }

        pub fn save_file(self) -> Option<PathBuf> {
            let Some(d) = self.folder() else {
                set_notice("No folder for files is available.".to_owned());
                return None;
            };
            // only the last part of the name: the file stays in the folder
            let name = self.file_name.as_deref().and_then(|n| Path::new(n).file_name()).map_or_else(|| "rustyairsdr-file".into(), |n| n.to_owned());
            let mut p = d.join(name);
            // a file of another app, or of this app before it was installed again: Android keeps it closed
            if p.exists() && std::fs::OpenOptions::new().append(true).open(&p).is_err() {
                p = crate::move_files::free_name(&p);
            }
            set_notice(format!("Saved to {}", p.display()));
            Some(p)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fallback::FileDialog as FolderDialog;
    use super::*;

    #[test]
    fn fallback_uses_one_folder() {
        let dir = std::env::temp_dir().join(format!("rustyairsdr-filedlg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = FolderDialog::new().in_dir(&dir).set_title("x").add_filter("CSV", &["csv"]).set_file_name("../a/log.csv").save_file().unwrap();
        assert_eq!(p, dir.join("log.csv"));
        assert!(take_notice().unwrap().contains("log.csv"));
        assert_eq!(FolderDialog::new().in_dir(&dir).pick_folder().as_deref(), Some(dir.as_path()));
        assert!(FolderDialog::new().in_dir(&dir).pick_file().is_none());
        assert!(take_notice().unwrap().contains("Source"));
        assert!(take_notice().is_none());

        std::fs::write(dir.join("b.cs8"), b"1").unwrap();
        std::fs::write(dir.join("a.CU8"), b"1").unwrap();
        std::fs::write(dir.join("c.txt"), b"1").unwrap();
        let mut names: Vec<String> = list_files(&dir, &["cs8", "cu8"], 10).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["a.CU8", "b.cs8"]);
        assert_eq!(list_files(&dir, &[], 2).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_of_the_app_becomes_one_of_the_shared_folder() {
        let (files, shared) = (Path::new("/s/Android/data/x/files"), Path::new("/s/Download/RustyAirSDR"));
        assert_eq!(in_shared(&files.join("Recordings"), files, shared), Some(shared.join("Recordings")));
        assert_eq!(in_shared(Path::new("/s/Documents/mine"), files, shared), None);
        assert_eq!(recordings_or("Scan", "/data/scan".into()), Path::new("/data/scan"));
    }
}
