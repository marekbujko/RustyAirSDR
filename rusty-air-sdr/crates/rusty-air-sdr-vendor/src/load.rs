// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Finding and loading a maker's library.

/// The first of `names` that loads, with its name. `env` names a variable
/// that points at a library elsewhere (a build of the user's own, or a test
/// stand-in); `RUSTY_AIR_SDR_NO_VENDOR_LIBS` switches every library off.
pub fn open(env: &str, names: &[String]) -> Option<(libloading::Library, String)> {
    if std::env::var_os("RUSTY_AIR_SDR_NO_VENDOR_LIBS").is_some() {
        return None;
    }
    let extra = std::env::var(env).ok();
    for name in extra.iter().chain(names) {
        // SAFETY: loading the maker's library runs its initialisers, as
        // every program that uses it does.
        if let Ok(lib) = unsafe { libloading::Library::new(name) } {
            log::info!("loaded {name}");
            return Some((lib, name.clone()));
        }
    }
    None
}

/// Library file names for a base name: `perseus-sdr` gives
/// `libperseus-sdr.so.0`, `libperseus-sdr.so`, `libperseus-sdr.dylib`,
/// `perseus-sdr.dll` ... as fits the system. `win` adds Windows names.
pub fn names(base: &str, so_versions: &[&str], win: &[&str]) -> Vec<String> {
    let mut v = Vec::new();
    if cfg!(windows) {
        v.extend(win.iter().map(|s| (*s).to_owned()));
        v.push(format!("{base}.dll"));
        v.push(format!("lib{base}.dll"));
    } else if cfg!(target_os = "macos") {
        for dir in ["", "/opt/homebrew/lib/", "/usr/local/lib/"] {
            v.push(format!("{dir}lib{base}.dylib"));
        }
    } else {
        for ver in so_versions {
            v.push(format!("lib{base}.so{ver}"));
        }
        v.push(format!("lib{base}.so"));
        for dir in ["/usr/local/lib/", "/usr/lib/"] {
            v.push(format!("{dir}lib{base}.so"));
        }
    }
    v
}

/// Takes a function from a loaded library (None when it lacks it).
///
/// # Safety
/// `T` must be the function pointer type of the symbol.
pub unsafe fn sym<T: Copy>(lib: &libloading::Library, name: &[u8]) -> Option<T> {
    // SAFETY: the caller names the right type
    unsafe { lib.get::<T>(name) }.ok().map(|f| *f)
}
