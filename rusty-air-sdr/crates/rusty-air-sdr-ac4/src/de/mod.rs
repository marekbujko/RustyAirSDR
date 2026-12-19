// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! Dialogue enhancement: the audio substream's metadata() up to its DE data (TS 103 190-2 6.2.7) and de_method 0
//! in the QMF domain (TS 103 190-1 5.7.8). Port of libac4dec `de.c`.

use crate::bits::{Bits, Huff, R, e};

pub const DE_NONE: i32 = 0;
pub const DE_DATA: i32 = 1;
pub const DE_HOLD: i32 = 2;

#[derive(Clone, Copy, Default, Debug)]
pub struct DeEntry {
    pub kind: i32,
    pub method: i32,
    pub max_gain: i32,
    pub channel_config: i32,
    pub ms: i32,
    pub par: [[i32; 8]; 3],
    pub n_mix: i32,
    pub mix: [i32; 2],
}

#[derive(Clone, Copy, Default, Debug)]
pub struct DeState {
    pub has_cfg: bool,
    pub method: i32,
    pub max_gain: i32,
    pub channel_config: i32,
    pub has_prev: bool,
    pub prev: [[i32; 8]; 3],
    pub n_mix: i32,
    pub mix: [i32; 2],
}

#[derive(Clone, Copy)]
pub struct DeMat {
    pub on: bool,
    pub has: [bool; 3],
    pub g: [[f64; 64]; 3],
    pub ms: bool,
    pub msa: i32,
    pub msb: i32,
    pub msg: [f64; 64],
    pub nx: usize,
    pub xch: [i32; 3],
    pub h: [[[f64; 64]; 3]; 3],
}

const DE_NR: [i32; 8] = [0, 1, 1, 2, 1, 2, 2, 3];
const DE_OFF: [i32; 4] = [0, 31, 30, 60];
const PAR_CI: [f64; 32] = [
    0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.75, 2.0, 2.5,
    3.0, 3.5, 4.0, 4.5, 5.0, 5.5, 6.0, 6.5, 7.0, 7.5, 8.0, 8.5, 9.0,
];
const BAND_FIRST: [usize; 8] = [0, 1, 2, 4, 7, 11, 17, 27];

const MIX_COEF: [f64; 32] = [
    0.0, 6.32e-3, 1e-2, 1.79e-2, 3.16e-2, 5.65e-2, 7.87e-2, 0.111, 0.156, 0.218, 0.303, 0.37,
    0.448, 0.533, 0.577, 0.622, 0.7071, 0.783, 0.846, 0.894, 0.929, 0.953, 0.976, 0.9877, 0.9938,
    0.9969, 0.9984, 0.9995, 0.99984, 0.99995, 0.99998, 1.0,
];

mod mat;
pub use mat::*;
mod de_apply;
pub use de_apply::*;
