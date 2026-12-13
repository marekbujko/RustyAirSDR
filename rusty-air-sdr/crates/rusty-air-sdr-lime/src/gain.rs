// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The LMS7002M receive gain stages and the codes of their register fields:
//! LNA (0..30 dB), TIA (0, 9, 12 dB) and PGA (-12..19 dB). The dB to code
//! steps are those of the chip as LimeSuite sets them (`SetRFELNA_dB`,
//! `SetRFETIA_dB`, `SetRBBPGA_dB`). The overall gain (0..73 dB) goes to
//! `LMS_SetGaindB`, which splits it over the three itself.

/// Top of the overall gain.
pub const MAX_DB: f64 = 73.0;
/// The overall gain when none is set (the LimeSDR has no AGC of its own).
pub const DEFAULT_DB: f64 = 40.0;

/// The overall gain as `LMS_SetGaindB` takes it.
pub fn overall(db: f64) -> u32 {
    db.round().clamp(0.0, MAX_DB) as u32
}

/// LNA dB of each G_LNA_RFE code 1..=15 (code 0 is not used).
const LNA_DB: [f32; 15] = [0.0, 3.0, 6.0, 9.0, 12.0, 15.0, 18.0, 21.0, 24.0, 25.0, 26.0, 27.0, 28.0, 29.0, 30.0];

/// The G_LNA_RFE code for `db`: the highest one at or below it.
pub fn lna_code(db: f32) -> u16 {
    let mut code = 1;
    for (i, g) in LNA_DB.iter().enumerate() {
        if db >= *g - 0.01 {
            code = i as u16 + 1;
        }
    }
    code
}

pub fn lna_db(code: u16) -> f32 {
    LNA_DB[usize::from(code.clamp(1, 15)) - 1]
}

/// G_TIA_RFE: 3 = 12 dB, 2 = 9 dB, 1 = 0 dB.
pub fn tia_code(db: f32) -> u16 {
    if db >= 12.0 - 0.01 {
        3
    } else if db >= 9.0 - 0.01 {
        2
    } else {
        1
    }
}

pub fn tia_db(code: u16) -> f32 {
    match code {
        3 => 12.0,
        2 => 9.0,
        _ => 0.0,
    }
}

/// G_PGA_RBB: dB + 12, 0..=31.
pub fn pga_code(db: f32) -> u16 {
    (db + 12.5).floor().clamp(0.0, 31.0) as u16
}

pub fn pga_db(code: u16) -> f32 {
    f32::from(code.min(31)) - 12.0
}

/// The PGA's feedback resistor and capacitor for its gain code, as the chip
/// needs them to stay stable (RCC_CTL_PGA_RBB, C_CTL_PGA_RBB).
pub fn pga_compensation(code: u16) -> (u16, u16) {
    let g = f64::from(code.min(31));
    let rcc = ((430.0 * 0.65f64.powf(g / 10.0) - 110.35) / 20.4516 + 16.0) as u16;
    let c = match code {
        0..=7 => 3,
        8..=12 => 2,
        13..=20 => 1,
        _ => 0,
    };
    (rcc, c)
}
