// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Where a B2xx's firmware and FPGA images are found. UHD itself looks in
//! the current folder, then `UHD_IMAGES_DIR`, then its own install. That is
//! why, in OnAir, putting `usrp_b200_fw.hex` and the FPGA file in the
//! folder the program started from was enough. A program started from a
//! shortcut or the Start menu may start elsewhere, so this driver also
//! looks next to the program and in the app's data folder, and hands UHD
//! the files it found by full path (`fw=`, `fpga=`). Without
//! `UHD_IMAGES_DIR` set, a file the user put in one of these folders wins
//! over the images of UHD's install, as the current folder does in UHD.

use std::path::{Path, PathBuf};

/// The firmware of every B2xx (loaded when UHD first finds the radio).
pub const FW: &str = "usrp_b200_fw.hex";

/// The FPGA image UHD loads for a B2xx `product` ("B210" ...), as named in
/// UHD's b200_iface.hpp.
pub fn fpga_name(product: &str) -> Option<&'static str> {
    Some(match product.to_ascii_lowercase().as_str() {
        "b200" => "usrp_b200_fpga.bin",
        "b210" => "usrp_b210_fpga.bin",
        "b200mini" => "usrp_b200mini_fpga.bin",
        "b205mini" | "b206mini" => "usrp_b205mini_fpga.bin",
        _ => return None,
    })
}

/// The folders searched, in order: the current folder, the program's own
/// folder, and ~/RustyAirSDR/Data/usrp (then .../Data/uhd and .../Data).
pub fn search_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    let mut push = |d: PathBuf| {
        if !v.contains(&d) {
            v.push(d);
        }
    };
    if let Ok(d) = std::env::current_dir() {
        push(d);
    }
    if let Some(d) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        push(d);
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    if let Some(h) = home.filter(|h| !h.is_empty()) {
        let data = PathBuf::from(h).join("RustyAirSDR").join("Data");
        push(data.join("usrp"));
        push(data.join("uhd"));
        push(data);
    }
    v
}

/// `name` in the first of `dirs` that has it, as a full path UHD can take
/// in a device argument (none with a ',' or '=', which split UHD's
/// arguments).
pub fn find_in(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| {
        p.is_file() && {
            let s = p.to_string_lossy();
            let ok = !s.contains(',') && !s.contains('=');
            if !ok {
                log::warn!("USRP: {s} has ',' or '=' in its path, which UHD cannot take: move it");
            }
            ok
        }
    })
}

/// True when the user pointed UHD at a folder of images themselves.
fn env_set() -> bool {
    std::env::var_os("UHD_IMAGES_DIR").is_some_and(|v| !v.is_empty())
}

/// Adds `fw=` and, for a known `product`, `fpga=` to UHD's device
/// arguments when the files are in one of the [`search_dirs`] and the user
/// set neither the arguments nor `UHD_IMAGES_DIR`.
pub fn add(pairs: &mut Vec<(String, String)>, product: Option<&str>) {
    add_from(pairs, product, &search_dirs(), env_set());
}

pub(crate) fn add_from(
    pairs: &mut Vec<(String, String)>,
    product: Option<&str>,
    dirs: &[PathBuf],
    env: bool,
) {
    if env {
        return;
    }
    let mut put = |key: &str, name: &str| {
        if pairs.iter().any(|(k, _)| k == key) {
            return;
        }
        if let Some(p) = find_in(dirs, name) {
            log::info!("USRP: {key} image {}", p.display());
            pairs.push((key.into(), p.to_string_lossy().into_owned()));
        }
    };
    put("fw", FW);
    if let Some(f) = product.and_then(fpga_name) {
        put("fpga", f);
    }
}

/// What to do when UHD found no images: the files and where to put them.
pub fn missing_note() -> String {
    let dirs: Vec<String> = search_dirs()
        .iter()
        .map(|d| d.display().to_string())
        .collect();
    format!(
        "USRP: UHD's firmware and FPGA images were not found. A B200/B210 needs {FW} and its FPGA file \
         (usrp_b210_fpga.bin for a B210, usrp_b200_fpga.bin for a B200, usrp_b200mini_fpga.bin / \
         usrp_b205mini_fpga.bin for the minis), from the images of the same UHD version (uhd_images_downloader). \
         Put them in one of: {}; or set UHD_IMAGES_DIR",
        dirs.join("; ")
    )
}
