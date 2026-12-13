// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The bladeRF's FPGA. A bladeRF loses it at power-off, and libbladeRF
//! loads it at open only when it finds the image in its own folders (or the
//! radio was set to load it from flash). Look next to the program and in
//! the app's data folder too, and say plainly what is missing.

use super::api::{Api, Dev};
use rusty_air_sdr_core::{Error, Result};
use std::ffi::{CString, c_int};
use std::path::PathBuf;

/// The image names of an FPGA size (`bladerf_fpga_size`).
pub fn image_names(size: c_int) -> &'static [&'static str] {
    match size {
        40 => &["hostedx40.rbf"],
        115 => &["hostedx115.rbf"],
        49 => &["hostedxA4.rbf"],
        77 => &["hostedxA5.rbf"],
        301 => &["hostedxA9.rbf"],
        _ => &[
            "hostedxA4.rbf",
            "hostedx40.rbf",
            "hostedx115.rbf",
            "hostedxA9.rbf",
            "hostedxA5.rbf",
        ],
    }
}

/// The folders libbladeRF itself looks in, plus the program's own folder
/// and the app's data folder.
pub fn search_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(d) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
    {
        v.push(d);
    }
    if let Some(e) = std::env::var_os("BLADERF_SEARCH_DIR") {
        v.push(e.into());
    }
    let home =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if let Some(h) = &home {
        v.push(h.join("RustyAirSDR").join("Data").join("bladeRF"));
    }
    if cfg!(windows) {
        if let Some(e) = std::env::var_os("APPDATA") {
            v.push(PathBuf::from(e).join("Nuand").join("bladeRF"));
        }
        for env in ["ProgramW6432", "ProgramFiles"] {
            if let Some(e) = std::env::var_os(env) {
                v.push(PathBuf::from(e).join("bladeRF"));
            }
        }
    } else {
        if let Some(h) = &home {
            v.push(h.join(".config/Nuand/bladeRF"));
            v.push(h.join(".Nuand/bladeRF"));
        }
        for d in [
            "/etc/Nuand/bladeRF",
            "/usr/share/Nuand/bladeRF",
            "/usr/local/share/Nuand/bladeRF",
            "/opt/homebrew/share/Nuand/bladeRF",
        ] {
            v.push(d.into());
        }
    }
    v
}

/// Loads the FPGA when the radio has none: from `file` when given, else
/// the first image found in [`search_dirs`].
pub(crate) fn ensure(a: &Api, dev: Dev, file: Option<&str>) -> Result<()> {
    let Some(configured) = a.is_fpga_configured else {
        return Ok(());
    };
    // SAFETY: dev is open. 1 = configured; an error is left to the calls
    // that follow, which then say what is wrong
    if unsafe { configured(dev) } != 0 {
        return Ok(());
    }
    let Some(load) = a.load_fpga else {
        return Err(Error::Device(
            "bladeRF: the radio has no FPGA loaded and this libbladeRF cannot load one".into(),
        ));
    };
    let mut size: c_int = 0;
    if let Some(f) = a.get_fpga_size {
        // SAFETY: dev is open
        unsafe { f(dev, &mut size) };
    }
    let names = image_names(size);
    let path = match file {
        Some(f) => Some(PathBuf::from(f)),
        None => search_dirs()
            .into_iter()
            .flat_map(|d| names.iter().map(move |n| d.join(n)))
            .find(|p| p.is_file()),
    };
    let Some(path) = path else {
        return Err(Error::Device(format!(
            "bladeRF needs its FPGA image ({}): download it from https://www.nuand.com/fpga_images/ \
             and put it in ~/RustyAirSDR/Data/bladeRF (or give fpga=<file> in the radio's arguments)",
            names.join(" or ")
        )));
    };
    log::info!("bladeRF: loading the FPGA image {}", path.display());
    let c = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| Error::Device("bladeRF: the FPGA image path has a zero byte".into()))?;
    // SAFETY: dev is open; c is a valid path string
    let r = unsafe { load(dev, c.as_ptr()) };
    if r != 0 {
        return Err(Error::Device(format!(
            "bladeRF: loading the FPGA image {} failed: {}",
            path.display(),
            a.err(r)
        )));
    }
    Ok(())
}
