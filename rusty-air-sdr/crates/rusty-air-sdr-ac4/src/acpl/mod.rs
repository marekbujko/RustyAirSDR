// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! A-CPL, advanced coupling: the 5.1 upmix of 5_X_codec_mode ASPX_ACPL_3 and the 1ch modules of ASPX_ACPL_1 / _2,
//! TS 103 190-1 5.7.7 (dequantisation 5.7.7.7, Tables 203-208; parameter bands Table 197; interpolation
//! Pseudocodes 109-110; decorrelators Pseudocode 111, Tables 198-201; transient ducker Pseudocodes 112-114;
//! the upmix Pseudocodes 118-119). Port of libac4dec `acpl.c`, same arithmetic in the same order.

use crate::aspx::{ACPL_NB, Acpl1Frame, AcplFrame, GRP_CONCEALED, GRP_DATA, GRP_NONE, MAX_NTS};
use crate::bits::np_sum;

pub const NQ: usize = 19;
const NSB: usize = 64;
const HIST: usize = 14;
const MAXL: usize = 7;

pub type Slot = [f64; 64];

/// Table 197
const GROUPS: [[usize; 2]; 15] = [
    [0, 0],
    [1, 1],
    [2, 2],
    [3, 3],
    [4, 4],
    [5, 5],
    [6, 6],
    [7, 7],
    [8, 8],
    [9, 10],
    [11, 13],
    [14, 17],
    [18, 22],
    [23, 34],
    [35, 63],
];
const PB15: [usize; 15] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];
const PB12: [usize; 15] = [0, 1, 2, 3, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11];
const PB9: [usize; 15] = [0, 1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8];
const PB7: [usize; 15] = [0, 1, 2, 2, 3, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6];

const ALPHA_FINE: [f64; 33] = [
    -2.0, -1.809375, -1.6375, -1.484375, -1.35, -1.234375, -1.1375, -1.059375, -1.0, -0.940625,
    -0.8625, -0.765625, -0.65, -0.515625, -0.3625, -0.190625, 0.0, 0.190625, 0.3625, 0.515625,
    0.65, 0.765625, 0.8625, 0.940625, 1.0, 1.059375, 1.1375, 1.234375, 1.35, 1.484375, 1.6375,
    1.809375, 2.0,
];
const IBETA_FINE: [usize; 33] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 7, 6, 5, 4, 3, 2, 1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 7, 6, 5, 4, 3, 2, 1,
    0,
];
const ALPHA_COARSE: [f64; 17] = [
    -2.0, -1.6375, -1.35, -1.1375, -1.0, -0.8625, -0.65, -0.3625, 0.0, 0.3625, 0.65, 0.8625, 1.0,
    1.1375, 1.35, 1.6375, 2.0,
];
const IBETA_COARSE: [usize; 17] = [0, 1, 2, 3, 4, 3, 2, 1, 0, 1, 2, 3, 4, 3, 2, 1, 0];
const BETA_FINE: [[f64; 9]; 9] = [
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [
        0.2375, 0.2035449, 0.1729297, 0.1456543, 0.1217188, 0.101123, 0.0838672, 0.0699512,
        0.059375,
    ],
    [
        0.55, 0.4713672, 0.4004688, 0.3373047, 0.281875, 0.2341797, 0.1942188, 0.1619922, 0.1375,
    ],
    [
        0.9375, 0.8034668, 0.6826172, 0.5749512, 0.4804688, 0.3991699, 0.3310547, 0.276123,
        0.234375,
    ],
    [
        1.4, 1.199844, 1.019375, 0.8585938, 0.7175, 0.5960938, 0.494375, 0.4123438, 0.35,
    ],
    [
        1.9375, 1.660498, 1.410742, 1.1882319, 0.9929688, 0.8249512, 0.6841797, 0.5706543, 0.484375,
    ],
    [
        2.55, 2.18543, 1.856719, 1.563867, 1.306875, 1.085742, 0.9004688, 0.7510547, 0.6375,
    ],
    [
        3.2375, 2.7746389, 2.357305, 1.985498, 1.659219, 1.378467, 1.143242, 0.9535449, 0.809375,
    ],
    [
        4.0, 3.4281249, 2.9124999, 2.453125, 2.05, 1.703125, 1.4125, 1.178125, 1.0,
    ],
];
const BETA_COARSE: [[f64; 5]; 5] = [
    [0.0, 0.0, 0.0, 0.0, 0.0],
    [0.55, 0.4004688, 0.281875, 0.1942188, 0.1375],
    [1.4, 1.019375, 0.7175, 0.494375, 0.35],
    [2.55, 1.856719, 1.306875, 0.9004688, 0.6375],
    [4.0, 2.9124999, 2.05, 1.4125, 1.0],
];

const Q_LO: [[i32; 2]; 4] = [[0, 0], [0, 0], [0, 0], [-20, -10]];
const Q_HI: [[i32; 2]; 4] = [[32, 16], [8, 4], [16, 8], [20, 10]];

/// Tables 198-201: [lo, hi, delay, L] per region
const REG: [[usize; 4]; 3] = [[0, 7, 7, 7], [7, 23, 10, 4], [23, 64, 12, 2]];
const COEF: [[[f64; 7]; 3]; 3] = [
    [
        [0.5306, -0.4533, -0.6248, 0.0424, 0.4237, 0.4311, 0.1688],
        [0.5561, -0.3039, -0.5024, -0.1850, 0.0, 0.0, 0.0],
        [0.5773, 0.3321, 0.0, 0.0, 0.0, 0.0, 0.0],
    ],
    [
        [-0.4178, 0.1082, -0.2368, -0.1014, -0.1052, -0.3528, 0.4665],
        [0.0425, 0.3235, -0.1556, 0.4958, 0.0, 0.0, 0.0],
        [0.2327, -0.3901, 0.0, 0.0, 0.0, 0.0, 0.0],
    ],
    [
        [0.4007, 0.4747, 0.2611, -0.1211, -0.4248, -0.2989, -0.1932],
        [-0.4361, 0.0345, 0.5215, -0.4178, 0.0, 0.0, 0.0],
        [-0.6057, 0.3804, 0.0, 0.0, 0.0, 0.0, 0.0],
    ],
];

const DUCK_ALPHA: f64 = 0.76592833836465;
const DUCK_ALPHA_SMOOTH: f64 = 0.25;
const DUCK_GAMMA: f64 = 1.5;
const DUCK_EPSILON: f64 = 1.0e-9;

const G1: usize = 0;
const G2: usize = 1;
const G3: usize = 2;
const G4: usize = 3;
const G5: usize = 4;
const G6: usize = 5;
const A1: usize = 6;
const A2: usize = 7;
const B1: usize = 8;
const B2: usize = 9;
const B3: usize = 10;
const G1A1: usize = 11;
const G2A1: usize = 12;
const G3A2: usize = 13;
const G4A2: usize = 14;
const B3A1: usize = 15;
const B3A2: usize = 16;
const G135: usize = 17;
const G246: usize = 18;

/// One decorrelator with its ducker (the A-JOC tool's seven, and the A-CPL state's three).
#[derive(Clone)]
pub struct Decorr {
    pub xr: Vec<Slot>,
    pub xi: Vec<Slot>,
    pub yr: Vec<Slot>,
    pub yi: Vec<Slot>,
    pub peak: [f64; 15],
    pub smooth: [f64; 15],
    pub spd: [f64; 15],
}

/// The tool's state between frames (acpl.new_state).
#[derive(Clone)]
pub struct AcplState {
    pub warm: bool,
    pub qb: [i32; 2],
    pub prev: Vec<Slot>,
    pub d: [Decorr; 3],
}

/// Scratch space (no state); the gather / scatter buffers xr/xi (2) and zr/zi (5).
pub struct AcplWork {
    pub ip: Vec<Vec<Slot>>,
    pub sets: Vec<[Slot; 2]>,
    pub vr: Vec<Vec<Slot>>,
    pub vi: Vec<Vec<Slot>>,
    pub ur: Vec<Vec<Slot>>,
    pub ui: Vec<Vec<Slot>>,
    pub xr: Vec<Vec<Slot>>,
    pub xi: Vec<Vec<Slot>>,
    pub zr: Vec<Vec<Slot>>,
    pub zi: Vec<Vec<Slot>>,
}

mod sb_to_pb;
pub use sb_to_pb::*;
mod acpl1_run;
pub use acpl1_run::*;
