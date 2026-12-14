// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Notch filters that a SoapySDR module offers as settings (SoapySDRPlay3's
//! `rfnotch_ctrl` and `dabnotch_ctrl`), for the Radio section's FM / DAB
//! notch switches.

use super::{SoapySource, cstr};
use rusty_air_sdr_core::{Error, Result};

/// The setting keys of the FM and the DAB notch.
pub(super) const NOTCH_KEYS: [&str; 2] = ["rfnotch_ctrl", "dabnotch_ctrl"];

/// A setting's text as a switch: "true" / "1" / "on" are on.
pub(super) fn is_on(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "on")
}

impl SoapySource {
    /// Which notches the module offers, and their state now.
    pub(super) fn read_notches(&mut self) {
        let (api, dev) = (self.api, self.h.dev);
        for (k, slot) in NOTCH_KEYS.iter().zip(self.notch.iter_mut()) {
            let v = api.read_setting(dev, k);
            *slot = (!v.is_empty()).then(|| is_on(&v));
        }
    }

    /// Switches the notches the module offers to `want` (FM, DAB).
    pub(super) fn set_notches(&mut self, want: [bool; 2]) -> Result<()> {
        for i in 0..2 {
            let Some(now) = self.notch[i] else { continue };
            if now == want[i] {
                continue;
            }
            let (kc, vc) = (
                cstr(NOTCH_KEYS[i])?,
                cstr(if want[i] { "true" } else { "false" })?,
            );
            // SAFETY: a plain call on the open device
            if unsafe { (self.api.write_setting)(self.h.dev, kc.as_ptr(), vc.as_ptr()) } != 0 {
                return Err(Error::Device(format!(
                    "SoapySDR: notch filter: {}",
                    self.api.last_error()
                )));
            }
            self.notch[i] = Some(want[i]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn setting_text_as_a_switch() {
        assert!(super::is_on("true") && super::is_on(" 1") && super::is_on("ON"));
        assert!(!super::is_on("false") && !super::is_on("0") && !super::is_on(""));
    }
}
