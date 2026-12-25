// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What to tell the user when a radio maker's library does not load: it is not there, or its file is there and
//! something that it needs is not. The crates that load such libraries share these texts.

use std::path::{Path, PathBuf};

/// The systems with their own steps to install a library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Linux,
    MacOs,
    Windows,
}

impl System {
    /// The one this program runs on (Linux stands for every other one too).
    pub const HERE: System = if cfg!(windows) {
        System::Windows
    } else if cfg!(target_os = "macos") {
        System::MacOs
    } else {
        System::Linux
    };
}

/// The one of three texts that is for the running system.
pub const fn here(linux: &'static str, macos: &'static str, windows: &'static str) -> &'static str {
    match System::HERE {
        System::Linux => linux,
        System::MacOs => macos,
        System::Windows => windows,
    }
}

/// Windows' error for a DLL of another processor type (ERROR_BAD_EXE_FORMAT), as `std::io::Error` writes it. The words
/// before it are in the language of the system.
const WRONG_TYPE: &str = "os error 193)";
/// The type of this program, and the one that its libraries often have by mistake.
const BITS: u32 = usize::BITS;
const OTHER_BITS: u32 = 96 - usize::BITS;

/// A maker's library, for the messages.
#[derive(Debug, Clone, Copy)]
pub struct MakerLib<'a> {
    /// Its name ("libairspyhf").
    pub name: &'a str,
    /// The variable that names a file elsewhere; empty when there is none.
    pub env: &'a str,
    /// The DLLs it needs on Windows ("libusb-1.0.dll"); empty when not known.
    pub needs: &'a str,
    /// How to get it on this system: a sentence.
    pub install: &'a str,
}

impl MakerLib<'_> {
    /// Why it does not load. `tried`: each file name or path, with the error that loading it gave.
    pub fn problem(&self, tried: &[(String, String)]) -> String {
        self.broken(tried).unwrap_or_else(|| self.absent(tried))
    }

    /// The text for a library whose file is there; None when no file of `tried` is.
    pub fn broken(&self, tried: &[(String, String)]) -> Option<String> {
        let dirs = search_dirs();
        tried.iter().find_map(|(name, error)| Some(self.broken_text(&present(name, &dirs)?, error, System::HERE)))
    }

    fn broken_text(&self, file: &Path, error: &str, system: System) -> String {
        let (name, file) = (self.name, file.display());
        let mut t = if system == System::Windows && error.contains(WRONG_TYPE) {
            format!(
                "{name} did not load. The file {file} is there, but it (or a DLL that it needs) is for another type of Windows program, \
                 for example a {OTHER_BITS}-bit one. This app needs the {BITS}-bit files: put them in its place, then start the app again."
            )
        } else if system == System::Windows {
            let needs = if self.needs.is_empty() { String::new() } else { format!(" ({})", self.needs) };
            format!(
                "{name} did not load. The file {file} is there, but a DLL that it needs{needs} is probably missing beside it. \
                 Put the DLLs that came with it in the same folder, then start the app again."
            )
        } else {
            format!(
                "{name} did not load. The file {file} is there, but a library that it needs is probably missing. \
                 Install the missing library, then start the app again."
            )
        };
        if !error.is_empty() {
            t.push_str(&format!(" The system says: {error}"));
        }
        t
    }

    fn absent(&self, tried: &[(String, String)]) -> String {
        let mut names: Vec<&str> = Vec::new();
        for (path, _) in tried {
            let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let env = if self.env.is_empty() { String::new() } else { format!(", or as the file named by {}", self.env) };
        // nothing was tried: the libraries are switched off
        let found = if names.is_empty() { String::new() } else { format!(" (not found as {}{env})", names.join(", ")) };
        format!("{} is not installed{found}. {}", self.name, self.install)
    }
}

/// The text of an error with those behind it: the one of a failed load says what the system said only there.
pub fn error_text(e: &dyn std::error::Error) -> String {
    let mut t = e.to_string();
    let mut next = e.source();
    while let Some(s) = next {
        let s_text = s.to_string();
        if !t.contains(&s_text) {
            t = format!("{t}: {s_text}");
        }
        next = s.source();
    }
    t
}

/// The file that `name` means: a path as it is, a bare name in the first of `dirs` that has it.
fn present(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let path = Path::new(name);
    if path.components().count() > 1 {
        return path.is_file().then(|| path.to_owned());
    }
    dirs.iter().map(|d| d.join(path)).find(|p| p.is_file())
}

/// The folders where the system looks for a library given by its bare name.
fn search_dirs() -> Vec<PathBuf> {
    let var = |k: &str| std::env::var_os(k).map(|v| std::env::split_paths(&v).filter(|p| p.is_absolute()).collect::<Vec<_>>()).unwrap_or_default();
    match System::HERE {
        System::Windows => {
            let app = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_owned));
            let system = var("SystemRoot").into_iter().flat_map(|r| [r.join("System32"), r]);
            app.into_iter().chain(system).chain(std::env::current_dir().ok()).chain(var("PATH")).collect()
        }
        System::MacOs => var("DYLD_LIBRARY_PATH").into_iter().chain(["/usr/local/lib", "/usr/lib"].map(PathBuf::from)).collect(),
        System::Linux => {
            let multiarch = format!("/usr/lib/{}-linux-gnu", std::env::consts::ARCH);
            let usual = ["/usr/local/lib", &multiarch, "/usr/lib64", "/usr/lib", "/lib64", "/lib"].map(PathBuf::from);
            var("LD_LIBRARY_PATH").into_iter().chain(usual).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIB: MakerLib = MakerLib { name: "libx", env: "X_LIB", needs: "libusb-1.0.dll", install: "Put x.dll next to the app." };

    fn tried(names: &[&str]) -> Vec<(String, String)> {
        names.iter().map(|n| ((*n).to_owned(), "no such file".to_owned())).collect()
    }

    #[test]
    fn a_library_that_is_absent_names_each_file_once() {
        let t = LIB.problem(&tried(&["rasdr-x.dll", "librasdr-x.dll", "rasdr-x.dll", "/nowhere/librasdr-x.dll", "C:\\nowhere\\rasdr-x.dll"]));
        assert_eq!(t, "libx is not installed (not found as rasdr-x.dll, librasdr-x.dll, or as the file named by X_LIB). Put x.dll next to the app.");
        assert_eq!(LIB.broken(&tried(&["rasdr-x.dll"])), None);
    }

    #[test]
    fn a_file_that_is_there_is_not_called_missing() {
        let dir = std::env::temp_dir().join(format!("rasdr_maker_lib_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("folder");
        let file = dir.join("rasdr-x.dll");
        std::fs::write(&file, b"x").expect("file");
        // by its path, and by its bare name in a folder of the search
        assert_eq!(present(&file.to_string_lossy(), &[]), Some(file.clone()));
        assert_eq!(present("rasdr-x.dll", &["/nowhere".into(), dir.clone()]), Some(file.clone()));
        assert_eq!(present("rasdr-x.dll", &[]), None);
        // a folder of that name is no library
        assert_eq!(present(&dir.to_string_lossy(), &[]), None);
        let t = LIB.problem(&[("rasdr-x.dll".into(), "a".into()), (file.to_string_lossy().into_owned(), "b".into())]);
        assert!(t.starts_with("libx did not load. The file ") && t.ends_with("The system says: b"), "{t}");
        assert!(!t.contains("not installed") && !t.contains("not found"), "{t}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn windows_names_the_dlls_that_may_be_missing() {
        let t = LIB.broken_text(Path::new("x.dll"), "", System::Windows);
        assert_eq!(
            t,
            "libx did not load. The file x.dll is there, but a DLL that it needs (libusb-1.0.dll) is probably missing beside it. \
             Put the DLLs that came with it in the same folder, then start the app again."
        );
        // Windows' error 193: nothing is missing, the file is a 32-bit one
        let error = "LoadLibraryExW failed: %1 is not a valid Win32 application. (os error 193)";
        let t = LIB.broken_text(Path::new("x.dll"), error, System::Windows);
        assert!(t.contains("another type of Windows program") && t.contains(&format!("needs the {}-bit files", usize::BITS)), "{t}");
        assert!(!t.contains("missing") && t.ends_with("(os error 193)"), "{t}");
        let t = LIB.broken_text(Path::new("x.dll"), "The specified module could not be found. (os error 126)", System::Windows);
        assert!(t.contains("missing") && !t.contains("another type"), "{t}");
        let t = LIB.broken_text(Path::new("libx.so"), "libusb-1.0.so.0: cannot open shared object file", System::Linux);
        assert!(!t.contains("DLL") && t.ends_with("The system says: libusb-1.0.so.0: cannot open shared object file"), "{t}");
    }
}
