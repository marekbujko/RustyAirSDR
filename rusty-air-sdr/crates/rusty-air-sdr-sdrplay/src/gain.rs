// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The RSPs' gain: an LNA state (a gain reduction from the model's table for
//! the band) and an IF gain reduction of 20 to 59 dB. Tables from section 5
//! of the SDRplay API Specification 3.15, as the legacy driver has them.

use super::ffi;

/// One band of an LNA table: frequencies below `up_to_hz`, the gain
/// reduction (dB) of each LNA state.
pub struct LnaBand {
    pub up_to_hz: f64,
    pub gr: &'static [i32],
}

const RSP1: [LnaBand; 3] = [
    LnaBand {
        up_to_hz: 420e6,
        gr: &[0, 24, 19, 43],
    },
    LnaBand {
        up_to_hz: 1000e6,
        gr: &[0, 7, 19, 26],
    },
    LnaBand {
        up_to_hz: 1e12,
        gr: &[0, 5, 19, 24],
    },
];
const RSP1A: [LnaBand; 4] = [
    LnaBand {
        up_to_hz: 60e6,
        gr: &[0, 6, 12, 18, 37, 42, 61],
    },
    LnaBand {
        up_to_hz: 420e6,
        gr: &[0, 6, 12, 18, 20, 26, 32, 38, 57, 62],
    },
    LnaBand {
        up_to_hz: 1000e6,
        gr: &[0, 7, 13, 19, 20, 27, 33, 39, 45, 64],
    },
    LnaBand {
        up_to_hz: 1e12,
        gr: &[0, 6, 12, 20, 26, 32, 38, 43, 62],
    },
];
const RSP1B: [LnaBand; 4] = [
    LnaBand {
        up_to_hz: 50e6,
        gr: &[0, 6, 12, 18, 37, 42, 61],
    },
    LnaBand {
        up_to_hz: 420e6,
        gr: &[0, 6, 12, 18, 20, 26, 32, 38, 57, 62],
    },
    LnaBand {
        up_to_hz: 1000e6,
        gr: &[0, 7, 13, 19, 20, 27, 33, 39, 45, 64],
    },
    LnaBand {
        up_to_hz: 1e12,
        gr: &[0, 6, 12, 20, 26, 32, 38, 43, 62],
    },
];
const RSP2: [LnaBand; 3] = [
    LnaBand {
        up_to_hz: 420e6,
        gr: &[0, 10, 15, 21, 24, 34, 39, 45, 64],
    },
    LnaBand {
        up_to_hz: 1000e6,
        gr: &[0, 7, 10, 17, 22, 41],
    },
    LnaBand {
        up_to_hz: 1e12,
        gr: &[0, 5, 21, 15, 15, 34],
    },
];
const HI_Z: [LnaBand; 1] = [LnaBand {
    up_to_hz: 1e12,
    gr: &[0, 6, 12, 18, 37],
}];
const RSPDX: [LnaBand; 7] = [
    LnaBand {
        up_to_hz: 12e6,
        gr: &[
            0, 3, 6, 9, 12, 15, 24, 27, 30, 33, 36, 39, 42, 45, 48, 51, 54, 57, 60,
        ],
    },
    LnaBand {
        up_to_hz: 50e6,
        gr: &[
            0, 3, 6, 9, 12, 15, 18, 24, 27, 30, 33, 36, 39, 42, 45, 48, 51, 54, 57, 60,
        ],
    },
    LnaBand {
        up_to_hz: 60e6,
        gr: &[
            0, 3, 6, 9, 12, 20, 23, 26, 29, 32, 35, 38, 44, 47, 50, 53, 56, 59, 62, 65, 68, 71, 74,
            77, 80,
        ],
    },
    LnaBand {
        up_to_hz: 250e6,
        gr: &[
            0, 3, 6, 9, 12, 15, 24, 27, 30, 33, 36, 39, 42, 45, 48, 51, 54, 57, 60, 63, 66, 69, 72,
            75, 78, 81, 84,
        ],
    },
    LnaBand {
        up_to_hz: 420e6,
        gr: &[
            0, 3, 6, 9, 12, 15, 18, 24, 27, 30, 33, 36, 39, 42, 45, 48, 51, 54, 57, 60, 63, 66, 69,
            72, 75, 78, 81, 84,
        ],
    },
    LnaBand {
        up_to_hz: 1000e6,
        gr: &[
            0, 7, 10, 13, 16, 19, 22, 25, 31, 34, 37, 40, 43, 46, 49, 52, 55, 58, 61, 64, 67,
        ],
    },
    LnaBand {
        up_to_hz: 1e12,
        gr: &[
            0, 5, 8, 11, 14, 17, 20, 32, 35, 38, 41, 44, 47, 50, 53, 56, 59, 62, 65,
        ],
    },
];

pub const GR_IF_MIN: i32 = 20;
pub const GR_IF_MAX: i32 = 59;
const GR_IF_SOFT: i32 = 50;

/// The model's LNA table (the Hi-Z input of the RSP2 and RSPduo has its own).
pub fn table(hw: u8, hi_z: bool) -> &'static [LnaBand] {
    if hi_z && (hw == ffi::RSP2 || hw == ffi::RSPDUO) {
        return &HI_Z;
    }
    match hw {
        ffi::RSP1 => &RSP1,
        ffi::RSP1B => &RSP1B,
        ffi::RSP2 => &RSP2,
        ffi::RSPDX | ffi::RSPDX_R2 => &RSPDX,
        _ => &RSP1A,
    }
}

pub fn band(hw: u8, hz: f64, hi_z: bool) -> &'static LnaBand {
    let t = table(hw, hi_z);
    t.iter()
        .find(|b| hz < b.up_to_hz)
        .unwrap_or(&t[t.len() - 1])
}

/// The top of the one gain in dB: the least reduction (LNA state 0, IF 20 dB)
/// is the top, every dB below it one dB more reduction.
pub fn max_gain(hw: u8, hi_z: bool) -> i32 {
    let top = table(hw, hi_z)
        .iter()
        .flat_map(|b| b.gr.iter())
        .copied()
        .max()
        .unwrap_or(0);
    top + GR_IF_MAX - GR_IF_MIN
}

/// The LNA state and IF gain reduction of an overall gain: the IF stage takes
/// the first 30 dB of reduction, then the LNA steps in with the smallest
/// reduction that keeps the IF at 50 dB or below.
pub fn split(hw: u8, hz: f64, gain_db: f64, hi_z: bool) -> (u8, i32) {
    let g_max = max_gain(hw, hi_z);
    let g = gain_db.clamp(0.0, f64::from(g_max)).round() as i32;
    let reduce = g_max - g + GR_IF_MIN;
    let b = band(hw, hz, hi_z);
    let pick = (0..b.gr.len())
        .filter(|&k| b.gr[k] >= reduce - GR_IF_SOFT)
        .min_by_key(|&k| b.gr[k])
        .or_else(|| (0..b.gr.len()).max_by_key(|&k| b.gr[k]))
        .unwrap_or(0);
    (
        pick as u8,
        (reduce - b.gr[pick]).clamp(GR_IF_MIN, GR_IF_MAX),
    )
}

/// The narrowest analogue filter that holds `want` Hz, never wider than the rate.
pub fn bandwidth(want: f64, rate: f64) -> i32 {
    let mut i = 0;
    while i + 1 < ffi::BWS.len() && f64::from(ffi::BWS[i]) * 1e3 < want * 0.999 {
        i += 1;
    }
    while i > 0 && f64::from(ffi::BWS[i]) * 1e3 > rate * 1.001 {
        i -= 1;
    }
    ffi::BWS[i]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_split_and_filters() {
        // RSP1B: top gain = 64 + 39
        assert_eq!(max_gain(ffi::RSP1B, false), 103);
        // full gain: LNA state 0, IF 20 dB
        assert_eq!(split(ffi::RSP1B, 145e6, 103.0, false), (0, 20));
        // 30 dB less: still the IF alone
        assert_eq!(split(ffi::RSP1B, 145e6, 73.0, false), (0, 50));
        // more: the LNA steps in (state 1, 6 dB) and the IF goes back
        assert_eq!(split(ffi::RSP1B, 145e6, 67.0, false), (1, 50));
        // none: the most of both
        let (l, g) = split(ffi::RSP1B, 145e6, 0.0, false);
        assert_eq!((band(ffi::RSP1B, 145e6, false).gr[l as usize], g), (62, 59));
        assert_eq!(bandwidth(1.5e6, 2e6), 1536);
        assert_eq!(bandwidth(8e6, 2e6), 1536);
        assert_eq!(bandwidth(6e6, 8e6), 6000);
        assert_eq!(bandwidth(10e3, 2e6), 200);
    }
}
