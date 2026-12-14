// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The device and channel parameters an RSP gets before `Init`.

use super::source::{Options, SdrplaySource};
use super::{ffi, gain};
use rusty_air_sdr_core::Result;

impl SdrplaySource {
    /// The parameters before `Init`.
    pub(crate) fn setup(&mut self, a: &Options, rate: f64) -> Result<()> {
        let want = a
            .rate
            .unwrap_or(if rate > 0.0 { rate } else { 2e6 })
            .clamp(62.5e3, 10e6);
        let mut dec = 1u8;
        while dec < 32 && want * f64::from(dec) < 2e6 - 1.0 {
            dec *= 2;
        }
        let fs = (want * f64::from(dec)).max(2e6);
        self.rate = fs / f64::from(dec);
        let (hw, port, hi_z) = (self.hw, self.port, self.hi_z());
        let (fm, dab, ppm) = (a.fm_notch, a.dab_notch, a.ppm);
        if !self.devp.is_null() {
            // SAFETY: the API's device block, alive until release
            let d = unsafe { &mut *self.devp };
            d.fsFreq.fsHz = fs;
            d.ppm = ppm;
            match hw {
                ffi::RSP1A | ffi::RSP1B => {
                    d.rsp1aParams.rfNotchEnable = fm.into();
                    d.rsp1aParams.rfDabNotchEnable = dab.into();
                }
                ffi::RSPDX | ffi::RSPDX_R2 => {
                    d.rspDxParams.antennaSel = port as i32;
                    d.rspDxParams.rfNotchEnable = fm.into();
                    d.rspDxParams.rfDabNotchEnable = dab.into();
                }
                _ => {}
            }
        }
        let bw = gain::bandwidth(self.rate, self.rate);
        let (center, bias) = (self.center, self.bias);
        let (lna, gr) = self
            .stages
            .unwrap_or_else(|| gain::split(hw, center, self.gain_db, hi_z));
        let ch = self.ch();
        ch.ctrlParams.decimation.enable = (dec > 1).into();
        ch.ctrlParams.decimation.decimationFactor = dec;
        ch.ctrlParams.decimation.wideBandSignal = 1;
        ch.tunerParams.ifType = ffi::IF_ZERO;
        ch.tunerParams.loMode = ffi::LO_AUTO;
        ch.tunerParams.bwType = bw;
        ch.tunerParams.gain.minGr = ffi::NORMAL_MIN_GR;
        ch.tunerParams.gain.LNAstate = lna;
        ch.tunerParams.gain.gRdB = gr;
        ch.tunerParams.rfFreq.rfHz = center;
        ch.ctrlParams.agc.enable = 0;
        ch.ctrlParams.dcOffset.DCenable = 1;
        ch.ctrlParams.dcOffset.IQenable = 1;
        match hw {
            ffi::RSPDUO => {
                ch.rspDuoTunerParams.tuner1AmPortSel = if port == 2 {
                    ffi::RSPDUO_AMPORT_1
                } else {
                    ffi::RSPDUO_AMPORT_2
                };
                ch.rspDuoTunerParams.rfNotchEnable = fm.into();
                ch.rspDuoTunerParams.rfDabNotchEnable = dab.into();
                ch.rspDuoTunerParams.biasTEnable = (bias && port == 1).into();
            }
            ffi::RSP2 => {
                ch.rsp2TunerParams.antennaSel = if port == 1 {
                    ffi::RSP2_ANTENNA_B
                } else {
                    ffi::RSP2_ANTENNA_A
                };
                ch.rsp2TunerParams.amPortSel = if port == 2 {
                    ffi::RSP2_AMPORT_1
                } else {
                    ffi::RSP2_AMPORT_2
                };
                ch.rsp2TunerParams.rfNotchEnable = fm.into();
                ch.rsp2TunerParams.biasTEnable = bias.into();
            }
            ffi::RSP1A | ffi::RSP1B => ch.rsp1aTunerParams.biasTEnable = bias.into(),
            _ => {}
        }
        if matches!(hw, ffi::RSPDX | ffi::RSPDX_R2) && !self.devp.is_null() {
            // SAFETY: as above
            unsafe { (*self.devp).rspDxParams.biasTEnable = bias.into() };
        }
        self.notch = (fm, dab);
        Ok(())
    }
}
