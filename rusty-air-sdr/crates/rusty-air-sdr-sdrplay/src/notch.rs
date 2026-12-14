// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The RSPs' FM broadcast and DAB notch filters, switched while the radio
//! runs (the Radio section's switches, `RadioSettings::fm_notch` /
//! `dab_notch`). The `fmnotch=on` / `dabnotch=on` arguments keep a notch in
//! whatever the switch says.

use super::ffi;
use super::source::SdrplaySource;
use rusty_air_sdr_core::{Error, Result};

/// The notches a model has: (FM, DAB). The RSP2 has only the FM notch, the
/// RSP1 none. The RSP1A/1B/dx keep them in the device block, which a radio
/// opened as an RSPduo's second program has not.
pub(crate) fn has_notches(hw: u8, dev_block: bool) -> (bool, bool) {
    match hw {
        ffi::RSP1A | ffi::RSP1B | ffi::RSPDX | ffi::RSPDX_R2 => (dev_block, dev_block),
        ffi::RSPDUO => (true, true),
        ffi::RSP2 => (true, false),
        _ => (false, false),
    }
}

impl SdrplaySource {
    /// The notches this radio has: (FM, DAB).
    pub(crate) fn notches(&self) -> (bool, bool) {
        has_notches(self.hw, !self.devp.is_null())
    }

    /// Switches the notches to `fm` / `dab` (or-ed with the arguments'),
    /// telling the API only what changed. A notch the model lacks is left alone.
    pub(crate) fn set_notches(&mut self, fm: bool, dab: bool) -> Result<()> {
        let (has_fm, has_dab) = self.notches();
        let fm = has_fm && (fm || self.arg_notch.0);
        let dab = has_dab && (dab || self.arg_notch.1);
        let (old_fm, old_dab) = self.notch;
        let (mut why, mut why1) = (ffi::UPDATE_NONE, ffi::EXT1_NONE);
        match self.hw {
            ffi::RSP1A | ffi::RSP1B if !self.devp.is_null() => {
                // SAFETY: the API's device block, alive until release
                let d = unsafe { &mut *self.devp };
                d.rsp1aParams.rfNotchEnable = fm.into();
                d.rsp1aParams.rfDabNotchEnable = dab.into();
                why |= if fm != old_fm {
                    ffi::UPDATE_RSP1A_RF_NOTCH
                } else {
                    0
                };
                why |= if dab != old_dab {
                    ffi::UPDATE_RSP1A_DAB_NOTCH
                } else {
                    0
                };
            }
            ffi::RSPDX | ffi::RSPDX_R2 if !self.devp.is_null() => {
                // SAFETY: as above
                let d = unsafe { &mut *self.devp };
                d.rspDxParams.rfNotchEnable = fm.into();
                d.rspDxParams.rfDabNotchEnable = dab.into();
                why1 |= if fm != old_fm {
                    ffi::EXT1_RSPDX_RF_NOTCH
                } else {
                    0
                };
                why1 |= if dab != old_dab {
                    ffi::EXT1_RSPDX_DAB_NOTCH
                } else {
                    0
                };
            }
            ffi::RSPDUO => {
                let t = &mut self.ch().rspDuoTunerParams;
                t.rfNotchEnable = fm.into();
                t.rfDabNotchEnable = dab.into();
                why |= if fm != old_fm {
                    ffi::UPDATE_RSPDUO_RF_NOTCH
                } else {
                    0
                };
                why |= if dab != old_dab {
                    ffi::UPDATE_RSPDUO_DAB_NOTCH
                } else {
                    0
                };
            }
            ffi::RSP2 => {
                self.ch().rsp2TunerParams.rfNotchEnable = fm.into();
                why |= if fm != old_fm {
                    ffi::UPDATE_RSP2_RF_NOTCH
                } else {
                    0
                };
            }
            _ => {}
        }
        self.update(why, why1)
            .map_err(|e| Error::Device(format!("notch filter: {e}")))?;
        self.notch = (fm, dab);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_model_offers_the_notches_it_has() {
        assert_eq!(has_notches(ffi::RSP1B, true), (true, true));
        assert_eq!(has_notches(ffi::RSP1A, true), (true, true));
        assert_eq!(has_notches(ffi::RSPDX_R2, true), (true, true));
        assert_eq!(has_notches(ffi::RSPDUO, false), (true, true));
        assert_eq!(has_notches(ffi::RSP2, true), (true, false));
        assert_eq!(has_notches(1, true), (false, false), "the RSP1 has none");
        assert_eq!(has_notches(ffi::RSP1B, false), (false, false));
    }
}
