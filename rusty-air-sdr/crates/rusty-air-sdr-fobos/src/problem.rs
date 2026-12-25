// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What to tell the user when neither of RigExpert's libraries loads.

use super::{Flavour, names};
use rusty_air_sdr_core::maker_lib::{MakerLib, error_text, here};
use std::sync::OnceLock;

const INSTALL: &str = here(
    "Install libfobos for the stock firmware, or libfobos_sdr for the agile firmware (https://github.com/rigexpert).",
    "Install libfobos for the stock firmware, or libfobos_sdr for the agile firmware (https://github.com/rigexpert).",
    "Put fobos.dll (stock firmware) or fobos_sdr.dll (agile firmware) from https://github.com/rigexpert and the DLLs that came with it next to the app.",
);

/// Why RigExpert's libraries do not load. Looked at once: the libraries are loaded once too.
pub fn problem() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| {
        let off = std::env::var_os("RUSTY_AIR_SDR_NO_VENDOR_LIBS").is_some();
        let all = [Flavour::Agile, Flavour::Stock].into_iter().flat_map(names).filter(|_| !off);
        let tried: Vec<_> = all
            .map(|n| {
                // SAFETY: loading the library runs its initialisers, as every program that uses it does
                let e = unsafe { libloading::Library::new(&n) }.err().map_or(String::new(), |e| error_text(&e));
                (n, e)
            })
            .collect();
        MakerLib { name: "RigExpert's library", env: "", needs: "", install: INSTALL }.problem(&tried)
    })
}
