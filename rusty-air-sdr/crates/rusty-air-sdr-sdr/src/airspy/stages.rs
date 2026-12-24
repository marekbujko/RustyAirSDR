// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The gain of the Airspy and the HydraSDR: the tables of libairspy, and the
//! three stages one by one (LNA, mixer, VGA) as the steps of the R820T2. The
//! own driver and the one on the makers' libraries ([`crate::hydrasdr`])
//! share this: they differ only in the [`GainPort`].

use super::Board;
use rusty_air_sdr_core::{Error, GainStage, Result};

const GAIN_STEPS: usize = 22;
/// libairspy's linearity table (index = 21 - gain step).
const LIN_VGA: [u8; GAIN_STEPS] = [
    13, 12, 11, 11, 11, 11, 11, 10, 10, 10, 10, 10, 10, 10, 10, 10, 9, 8, 7, 6, 5, 4,
];
const LIN_MIXER: [u8; GAIN_STEPS] = [
    12, 12, 11, 9, 8, 7, 6, 6, 5, 0, 0, 1, 0, 0, 2, 2, 1, 1, 1, 1, 0, 0,
];
const LIN_LNA: [u8; GAIN_STEPS] = [
    14, 14, 14, 13, 12, 10, 9, 9, 8, 9, 8, 6, 5, 3, 1, 0, 0, 0, 0, 0, 0, 0,
];
/// libairspy's sensitivity table.
const SENS_VGA: [u8; GAIN_STEPS] = [
    13, 12, 11, 10, 9, 8, 7, 6, 5, 5, 5, 5, 5, 4, 4, 4, 4, 4, 4, 4, 4, 4,
];
const SENS_MIXER: [u8; GAIN_STEPS] = [
    12, 12, 12, 12, 11, 10, 10, 9, 9, 8, 7, 4, 4, 4, 3, 2, 2, 1, 0, 0, 0, 0,
];
const SENS_LNA: [u8; GAIN_STEPS] = [
    14, 14, 14, 14, 14, 14, 14, 14, 14, 13, 12, 12, 9, 9, 8, 7, 6, 5, 3, 2, 1, 0,
];

/// The three stages for a gain step 0..21 (21 = most gain): (lna, mixer, vga).
pub fn stages_for(step: i32, sensitivity: bool) -> (u8, u8, u8) {
    let i = GAIN_STEPS - 1 - step.clamp(0, 21) as usize;
    if sensitivity {
        (SENS_LNA[i], SENS_MIXER[i], SENS_VGA[i])
    } else {
        (LIN_LNA[i], LIN_MIXER[i], LIN_VGA[i])
    }
}

/// The VGA beside the radio's AGC, which rules the LNA and the mixer only.
pub const AUTO_VGA: u8 = 5;

/// Gain of the Airspy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AirspyGain {
    /// The radio's AGC (LNA and mixer), VGA 5.
    Auto,
    /// A step 0..21 of a table.
    Step { step: i32, sensitivity: bool },
    /// The stages by hand. None: the radio's AGC has this stage.
    Stages {
        lna: Option<u8>,
        mixer: Option<u8>,
        vga: u8,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Lna,
    Mixer,
    Vga,
}

impl Stage {
    const ALL: [Stage; 3] = [Stage::Lna, Stage::Mixer, Stage::Vga];

    fn key(self, board: Board) -> String {
        let name = match self {
            Stage::Lna => "lna",
            Stage::Mixer => "mixer",
            Stage::Vga => "vga",
        };
        format!("{}.{name}", board.family())
    }

    pub fn max(self) -> u8 {
        match self {
            Stage::Lna => 14,
            Stage::Mixer | Stage::Vga => 15,
        }
    }
}

/// Where the gain goes: to the radio, or to the maker's library.
pub trait GainPort {
    fn set_value(&mut self, stage: Stage, value: u8) -> Result<()>;
    /// The radio's AGC of the LNA or the mixer (the VGA has none).
    fn set_agc(&mut self, stage: Stage, on: bool) -> Result<()>;
}

impl AirspyGain {
    /// (lna, mixer, vga); None where the radio's AGC sets the value, which
    /// the radio does not tell.
    pub fn values(self) -> (Option<u8>, Option<u8>, u8) {
        match self {
            AirspyGain::Auto => (None, None, AUTO_VGA),
            AirspyGain::Step { step, sensitivity } => {
                let (l, m, v) = stages_for(step, sensitivity);
                (Some(l), Some(m), v)
            }
            AirspyGain::Stages { lna, mixer, vga } => (lna, mixer, vga),
        }
    }

    /// Gives the radio all of this gain, in the order of libairspy.
    pub fn apply(self, port: &mut dyn GainPort) -> Result<()> {
        let (lna, mixer, vga) = self.values();
        port.set_agc(Stage::Mixer, mixer.is_none())?;
        port.set_agc(Stage::Lna, lna.is_none())?;
        port.set_value(Stage::Vga, vga)?;
        if let Some(v) = mixer {
            port.set_value(Stage::Mixer, v)?;
        }
        if let Some(v) = lna {
            port.set_value(Stage::Lna, v)?;
        }
        Ok(())
    }

    /// Sets one stage by its key ("airspy.lna"). The others keep what they
    /// have, and nothing is sent for them: of the AGCs only that of this
    /// stage ends.
    pub fn set_stage(
        &mut self,
        port: &mut dyn GainPort,
        board: Board,
        key: &str,
        value: f32,
    ) -> Result<()> {
        let Some((stage, st)) = Stage::ALL
            .into_iter()
            .zip(self.stages(board))
            .find(|(_, st)| st.key == key)
        else {
            let b = board.label();
            return Err(Error::Unsupported(format!("{b}: gain stage {key}")));
        };
        let x = st.snap(value) as u8;
        if st.auto {
            port.set_agc(stage, false)?;
        }
        port.set_value(stage, x)?;
        let (mut lna, mut mixer, mut vga) = self.values();
        match stage {
            Stage::Lna => lna = Some(x),
            Stage::Mixer => mixer = Some(x),
            Stage::Vga => vga = x,
        }
        *self = AirspyGain::Stages { lna, mixer, vga };
        Ok(())
    }

    /// The stages with the values the radio has, for `Source::gain_stages`.
    pub fn stages(self, board: Board) -> Vec<GainStage> {
        let (lna, mixer, vga) = self.values();
        [("LNA", lna), ("Mixer", mixer), ("VGA", Some(vga))]
            .into_iter()
            .zip(Stage::ALL)
            .map(|((label, value), s)| {
                let max = f32::from(s.max());
                let now = f32::from(value.unwrap_or(0));
                let mut st = GainStage::new(&s.key(board), label, (0.0, max), 1.0, "", now);
                st.auto = value.is_none();
                st
            })
            .collect()
    }

    /// For the status line.
    pub fn text(self) -> String {
        let v = |x: Option<u8>| x.map_or("AGC".to_owned(), |x| x.to_string());
        match self {
            AirspyGain::Auto => "AGC".to_owned(),
            AirspyGain::Step { step, sensitivity } => {
                let table = if sensitivity {
                    "sensitivity"
                } else {
                    "linearity"
                };
                format!("gain {step} ({table})")
            }
            AirspyGain::Stages { lna, mixer, vga } => {
                format!("LNA {} mixer {} VGA {vga}", v(lna), v(mixer))
            }
        }
    }
}
