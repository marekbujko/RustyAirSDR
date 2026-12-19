// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! Loudness normalisation and DRC (TS 103 190-1 5.7.9, 4.3.13): the presentation substream's dialnorm and
//! drc_frame (TS 103 190-2 6.2.2.3), the mixing and custom downmix metadata, and the output stage. Port of
//! libac4dec `loudness.c`.

use crate::MAX_FRAME;
use crate::bits::{Bits, Huff, R, e};
use crate::render::{
    CDMX_NG, Cdmx, G_B, G_F1, G_F2, G_T1, G_T2A, G_T2B, G_T2C, G_T2D, G_T2E, G_T2F,
};

const DRC_CB_OFF: i32 = 127;
pub const DRC_AUTO: i32 = -1;
pub const DRC_OFF: i32 = -2;
pub const LEV_CH: usize = 16;
pub const MAX_SG: usize = 8;

pub const LC_LORO: usize = 0;
pub const LC_LTRT: usize = 1;
pub const LC_5X: usize = 2;
pub const LC_5X2: usize = 3;
pub const LC_7X: usize = 4;
pub const LC_7X4: usize = 5;
pub const LC_7X2: usize = 6;
pub const LC_5X4: usize = 7;
pub const LC_C5X2: usize = 8;
pub const LC_C5X: usize = 9;
pub const LC_CLORO: usize = 10;
pub const LC_CLTRT: usize = 11;
pub const LC_9X4: usize = 12;
pub const LC_N: usize = 13;

const MODE_RANGE: [[f64; 2]; 4] = [[-31.0, -27.0], [-26.0, -17.0], [-16.0, 0.0], [-16.0, 0.0]];

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct DrcMode {
    pub id: i32,
    pub lo: f64,
    pub hi: f64,
    pub curve_flag: i32,
    pub default_profile: i32,
    pub gains_config: i32,
    pub has_curve: i32,
    pub nb_low: i32,
    pub nb_high: i32,
    pub g_max_boost: i32,
    pub l_max_boost: i32,
    pub n_boost: i32,
    pub g_sec_boost: i32,
    pub l_sec_boost: i32,
    pub g_max_cut: i32,
    pub l_max_cut: i32,
    pub n_cut: i32,
    pub g_sec_cut: i32,
    pub l_sec_cut: i32,
    pub tc_default: i32,
    pub tc: [i32; 4],
    pub adaptive: i32,
    pub th: [i32; 2],
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct DrcConfig {
    pub valid: bool,
    pub n_modes: i32,
    pub eac3_profile: i32,
    pub m: [DrcMode; 8],
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct DrcGains {
    pub present: bool,
    pub n_ch: i32,
    pub n_sf: i32,
    pub n_band: i32,
    pub g: [[[i32; 4]; 8]; 3],
}

/// One frame's loudness metadata (ac4_meta).
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Meta {
    pub valid: bool,
    pub dialnorm: f64,
    pub has_truepk: bool,
    pub truepk: f64,
    pub sg_state: i32,
    pub n_sg: i32,
    pub sg: [f64; MAX_SG],
    pub has_assoc: bool,
    pub has_sc: [bool; 4],
    pub sc: [f64; 4],
    pub cdmx: Cdmx,
    pub has_lc: bool,
    pub lc_has: [bool; LC_N],
    pub lc: [f64; LC_N],
    pub has_drc: bool,
    pub cfg: DrcConfig,
    pub reset: i32,
    pub gains: [DrcGains; 8],
}

const GAIN_F1: [f64; 8] = [3.0, 1.5, 0.0, -1.5, -3.0, -4.5, -6.0, f64::NEG_INFINITY];
const GAIN_CODE: [f64; 8] = [0.0, -1.5, -3.0, -4.5, -6.0, -9.0, -12.0, f64::NEG_INFINITY];

struct Curve {
    l0l: f64,
    l0h: f64,
    gmb: f64,
    lmb: f64,
    gsb: f64,
    lsb: f64,
    gmc: f64,
    lmc: f64,
    gsc: f64,
    lsc: f64,
    has_gsb: bool,
    has_gsc: bool,
}

struct Profile {
    v: [f64; 8],
    has_sc: bool,
    tc: [f64; 6],
}

const PROFILE: [Profile; 6] = [
    Profile {
        v: [0.0; 8],
        has_sc: false,
        tc: [0.0; 6],
    },
    Profile {
        v: [0.0, 5.0, 6.0, -12.0, -24.0, 35.0, 15.0, -5.0],
        has_sc: true,
        tc: [100.0, 3000.0, 10.0, 1000.0, 15.0, 20.0],
    },
    Profile {
        v: [-10.0, 10.0, 6.0, -22.0, -24.0, 40.0, 20.0, -5.0],
        has_sc: true,
        tc: [100.0, 3000.0, 10.0, 1000.0, 15.0, 20.0],
    },
    Profile {
        v: [0.0, 5.0, 12.0, -24.0, -24.0, 35.0, 15.0, -5.0],
        has_sc: true,
        tc: [100.0, 10000.0, 10.0, 1000.0, 15.0, 20.0],
    },
    Profile {
        v: [-10.0, 10.0, 12.0, -34.0, -15.0, 40.0, 0.0, 0.0],
        has_sc: false,
        tc: [100.0, 3000.0, 10.0, 1000.0, 15.0, 20.0],
    },
    Profile {
        v: [0.0, 5.0, 15.0, -19.0, -24.0, 35.0, 15.0, -5.0],
        has_sc: true,
        tc: [100.0, 1000.0, 10.0, 200.0, 10.0, 10.0],
    },
];

const SLOT: usize = 64;
const KB1: [f64; 3] = [1.53512485958697, -2.69169618940638, 1.19839281085285];
const KA1: [f64; 3] = [1.0, -1.69065929318241, 0.73248077421585];
const KB2: [f64; 3] = [1.0, -2.0, 1.0];
const KA2: [f64; 3] = [1.0, -1.99004745483398, 0.99007225036621];

/// The output stage: loudness normalisation and DRC.
pub struct Leveler {
    pub n_ch: usize,
    pub drc: i32,
    pub mode_id: i32,
    pub target: f64,
    pub rate: f64,
    w: [f64; LEV_CH],
    grp: [usize; LEV_CH],
    z1: [[f64; LEV_CH]; 2],
    z2: [[f64; LEV_CH]; 2],
    lin: f64,
    has_lin: bool,
    dfr: Box<Meta>,
    has_dfr: bool,
    g_s: f64,
    l_s: f64,
    has_s: bool,
    kw: Vec<Vec<f64>>,
}

mod full_scale;
pub use full_scale::*;
mod drc_config;
pub use drc_config::*;
mod leveler;
pub use leveler::*;
