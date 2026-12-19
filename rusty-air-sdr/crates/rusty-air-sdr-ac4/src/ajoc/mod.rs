// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! A-JOC full decoding (TS 103 190-2 5.7) and the object rendering matrix. Port of libac4dec `ajoc.c`.

use crate::acpl::{Decorr, Slot, decorr_run, zslots};
use crate::aspx_render::{QmfTables, qmf_synth};
use crate::oamd::{AJOC_ND as ND, AJOC_NU as NU, AjocFrame, Obj, ajoc_input_order};
use crate::render::{
    RN_C, RN_L, RN_LB, RN_LFE, RN_LS, RN_N, RN_R, RN_RB, RN_RS, RN_TBL, RN_TBR, RN_TFL, RN_TFR,
    bed_position, layout_channels, layout_ids, obj_gains, render_matrix,
};
use crate::tables::AC4T_ISF;
use crate::toc::{OBJ_DYN, OBJ_ISF, TocSub, obj_isf_i};
use crate::{MAX_CHANNELS, aspx::MAX_NTS};

const NSB: usize = 64;
const NGEV: usize = 64;
const CYCLE: [usize; ND] = [0, 2, 1, 0, 2, 1, 0];
const NBANDS: [u8; 8] = [23, 15, 12, 9, 7, 5, 3, 1];
const T28_SB: [usize; 24] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16, 18, 20, 23, 26, 30, 35, 41, 48, 64,
];
const T28: [[u8; 23]; 8] = [
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
    ],
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 13, 14, 14, 14,
    ],
    [
        0, 1, 2, 3, 4, 4, 5, 5, 6, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 10, 11, 11, 11,
    ],
    [
        0, 1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8,
    ],
    [
        0, 1, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 6, 6,
    ],
    [
        0, 1, 1, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4,
    ],
    [
        0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    ],
    [0; 23],
];

/// dry [o][ch][sb], wet [o][de][sb], pre [de][ch][sb], flat.
#[derive(Clone)]
struct Targets {
    dry: Vec<f64>,
    wet: Vec<f64>,
    pre: Vec<f64>,
}

const BED_FULL: [i32; 12] = [
    RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_LB, RN_RB, RN_TFL, RN_TFR, RN_TBL, RN_TBR,
];

/// A-JOC full decoding (decoder.AjocFull).
pub struct AjocFull {
    n_in: usize,
    n_umx: usize,
    lfe: usize,
    lay: i32,
    n_out: usize,
    in_pos: [usize; ND],
    types: Vec<i8>,
    slot: i64,
    p: Targets,
    dl: Targets,
    curr: i32,
    target: i32,
    warm: bool,
    nd: usize,
    en: [f64; ND],
    n_pend: usize,
    pend_slot: [i64; 3],
    pend_ramp: [i32; 3],
    tg: [Targets; 3],
    gp: Vec<[f64; NU + 1]>,
    gd: Vec<[f64; NU + 1]>,
    g_curr: i32,
    g_target: i32,
    g_warm: bool,
    n_gev: usize,
    gev_slot: [i64; NGEV],
    gev_ramp: [i32; NGEV],
    gev_m: Vec<Vec<f64>>,
    dec: Vec<Decorr>,
    syn: Vec<Vec<f64>>,
    vr: Vec<Slot>,
    vi: Vec<Slot>,
    ur: Vec<Slot>,
    ui: Vec<Slot>,
    zr: Vec<Slot>,
    zi: Vec<Slot>,
    yr: Vec<Vec<Slot>>,
    yi: Vec<Vec<Slot>>,
    lfe_g: Vec<[f64; MAX_NTS]>,
    m: Vec<f64>,
}

mod sb_to_pb;
pub use sb_to_pb::*;
mod full_frame;
mod full_setup;
