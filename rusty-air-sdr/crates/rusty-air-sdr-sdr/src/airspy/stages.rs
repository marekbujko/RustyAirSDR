// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The three gain stages of the Airspy one by one (LNA, mixer, VGA), as
//! the steps of the R820T2 that libairspy takes.

use super::*;

impl AirspySource {
    /// (lna, mixer, vga) of the gain in use. With the radio's AGC the LNA
    /// and the mixer are not known: 8 stands for them.
    pub fn stage_values(&self) -> (u8, u8, u8) {
        match self.cfg.gain {
            AirspyGain::Auto => (8, 8, 5),
            AirspyGain::Step { step, sensitivity } => stages_for(step, sensitivity),
            AirspyGain::Stages { lna, mixer, vga } => (lna, mixer, vga),
        }
    }

    pub(super) fn stages(&self) -> Vec<GainStage> {
        let (l, m, v) = self.stage_values();
        let f = self.cfg.board.family();
        vec![
            GainStage::new(
                &format!("{f}.lna"),
                "LNA",
                (0.0, 14.0),
                1.0,
                "",
                f32::from(l),
            ),
            GainStage::new(
                &format!("{f}.mixer"),
                "Mixer",
                (0.0, 15.0),
                1.0,
                "",
                f32::from(m),
            ),
            GainStage::new(
                &format!("{f}.vga"),
                "VGA",
                (0.0, 15.0),
                1.0,
                "",
                f32::from(v),
            ),
        ]
    }

    /// Sets one stage; the two others keep their values and the AGC ends.
    pub(super) fn set_stage(&mut self, key: &str, value: f32) -> Result<()> {
        let stages = self.stages();
        let Some(st) = stages.iter().find(|s| s.key == key) else {
            let b = self.cfg.board.label();
            return Err(Error::Unsupported(format!("{b}: gain stage {key}")));
        };
        let x = st.snap(value) as u8;
        let (mut lna, mut mixer, mut vga) = self.stage_values();
        match key.rsplit('.').next() {
            Some("lna") => lna = x,
            Some("mixer") => mixer = x,
            _ => vga = x,
        }
        self.set_airspy_gain(AirspyGain::Stages { lna, mixer, vga })
    }
}
