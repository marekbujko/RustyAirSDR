// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! Rendering to an output layout (TS 103 190-2 5.10.2, Tables 38 - 43 with custom_dmx_data or Table 130's
//! defaults; TS 103 190-1 6.2.17.4 LoRo, 6.2.17.3, 6.2.17.6, Table 219), and object panning gains. Port of
//! libac4dec `render.c`.

use std::f64::consts::PI;

pub const RN_L: i32 = 0;
pub const RN_R: i32 = 1;
pub const RN_C: i32 = 2;
pub const RN_LFE: i32 = 3;
pub const RN_LS: i32 = 4;
pub const RN_RS: i32 = 5;
pub const RN_LB: i32 = 6;
pub const RN_RB: i32 = 7;
pub const RN_TFL: i32 = 8;
pub const RN_TFR: i32 = 9;
pub const RN_TBL: i32 = 10;
pub const RN_TBR: i32 = 11;
pub const RN_TSL: i32 = 12;
pub const RN_TSR: i32 = 13;
pub const RN_LW: i32 = 14;
pub const RN_RW: i32 = 15;
pub const RN_N: usize = 16;

pub const G_F1: usize = 0;
pub const G_F2: usize = 1;
pub const G_B: usize = 2;
pub const G_T1: usize = 3;
pub const G_T2A: usize = 4;
pub const G_T2B: usize = 5;
pub const G_T2C: usize = 6;
pub const G_T2D: usize = 7;
pub const G_T2E: usize = 8;
pub const G_T2F: usize = 9;
pub const CDMX_NG: usize = 10;

/// custom_dmx_data (TS 103 190-2 6.2.9.2): gains (dB) per out_ch_config sent, and the stereo coefficients.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cdmx {
    pub present: bool,
    pub bs_ch_config: i32,
    pub has_cfg: [bool; 8],
    pub g: [[f64; CDMX_NG]; 8],
    pub has_g: [[bool; CDMX_NG]; 8],
    pub has_stereo: bool,
    pub loro_c: f64,
    pub loro_s: f64,
    pub has_ltrt: bool,
    pub ltrt_c: f64,
    pub ltrt_s: f64,
    pub lfe_mixgain: i32,
    pub pref: i32,
}

const LAY_N: [usize; 8] = [0, 2, 6, 8, 10, 8, 10, 12];
const LAY: [&[i32]; 8] = [
    &[],
    &[RN_L, RN_R],
    &[RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS],
    &[RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_TSL, RN_TSR],
    &[
        RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_TFL, RN_TFR, RN_TBL, RN_TBR,
    ],
    &[RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_LB, RN_RB],
    &[
        RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_LB, RN_RB, RN_TSL, RN_TSR,
    ],
    &[
        RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_LB, RN_RB, RN_TFL, RN_TFR, RN_TBL, RN_TBR,
    ],
];
const FAM: [i32; 8] = [0, 0, 0, 1, 2, 3, 4, 5];
const CI_74: i32 = 0;
const CI_54: i32 = 1;
const CI_70: i32 = 2;
const CI_520: i32 = 3;
const CI_50: i32 = 4;
const CI_30: i32 = 5;
const CI_20: i32 = 6;
const CI_10: i32 = 7;

type M = [[f64; RN_N]; RN_N];

mod layout_channels;
pub use layout_channels::*;
