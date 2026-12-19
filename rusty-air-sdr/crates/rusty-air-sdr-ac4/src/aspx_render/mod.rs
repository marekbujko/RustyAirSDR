// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! A-SPX rendering of one channel pair, streaming: the 64-band complex QMF bank, HF generation, envelope
//! reconstruction, dequantisation, estimation and adjustment, and the per-frame loop (TS 103 190-1 5.7.3, 5.7.4,
//! 5.7.6), with the A-CPL upmix and dialogue enhancement of the pair. Port of libac4dec `aspx_render.c`, same
//! arithmetic in the same order.
//!
//! Core frames go in one at a time; the output for frame j comes out when core frame j + 1 has gone in (the
//! frame's envelopes reach into the next frame). The QMF bank delays the pair by 577 samples.

use std::hint::black_box;

use crate::acpl::{AcplState, AcplWork, Slot, acpl_run, acpl1_run, zslots};
use crate::aspx::{
    Acpl1Frame, AcplFrame, AspxChd, AspxFraming, AspxGrp, AspxTab, GRP_CONCEALED, GRP_NONE,
    MAX_ENV, MAX_NOISE, MAX_NTS, MAX_SBG,
};
use crate::bits::np_sum;
use crate::de::{DE_HOLD, DeEntry, DeMat, de_apply, de_frame};
use crate::tables::{AC4T_ASPX_NOISE as ASPX_NOISE, AC4T_QWIN as QWIN};
use crate::{DEFAULT_FRAME, MAX_FRAME};

const NSB: usize = 64;
const NWIN: usize = 640;
pub const QRING: i64 = 128;
const NOISE_FLOOR_OFFSET: i64 = 6;
const PAN_OFFSET: i64 = 12;
const EPSILON: f64 = 1.0;
const EPSILON0: f64 = 1e-12;
const LIM_GAIN: f64 = 1.41254;
const MAX_SIG_GAIN: f64 = 1e5;
const MAX_BOOST_FACT: f64 = 1.584893192;

/// The QMF matrices, stored transposed (analysis [n][sb], synthesis [sb][n]).
pub struct QmfTables {
    mre: Vec<[f64; NSB]>,
    mim: Vec<[f64; NSB]>,
    nre: Vec<[f64; 2 * NSB]>,
    nim: Vec<[f64; 2 * NSB]>,
}

/// One frame's A-SPX data as the renderer takes it.
#[derive(Clone, Copy, Default)]
pub struct AspxFrame {
    pub kind: i32,
    pub has_tab: bool,
    pub tab: AspxTab,
    pub preflat: i32,
    pub interpolation: i32,
    pub g: AspxGrp,
    pub acpl: AcplFrame,
    pub acpl1_kind: i32,
    pub acpl1: [Acpl1Frame; 2],
    pub de: DeEntry,
}

type Ring = Vec<Slot>;
type Mat = [[f64; MAX_ENV]; NSB];

/// One channel pair's A-SPX renderer.
pub struct AspxPair {
    pub fl: i32,
    pub nts: i32,
    pub tia: i32,
    pub nats: i32,
    pub tso: i32,
    pub n_in: i64,
    ana: [[f64; NWIN]; 2],
    are: [Ring; 2],
    aim: [Ring; 2],
    chirp: [[f64; MAX_NOISE]; 2],
    tna_prev: [[usize; MAX_NOISE]; 2],
    n_tna: [i32; 2],
    sine_sb: [[u8; 64]; 2],
    n_sine_sb: [i32; 2],
    sine_idx: [i32; 2],
    syn: [Vec<f64>; 2],
    qre: [Ring; 2],
    qim: [Ring; 2],
    sprev: [[i64; MAX_SBG]; 2],
    sprev_n: [i32; 2],
    sprev_res: [i32; 2],
    sprev_valid: [bool; 2],
    nprev: [[i64; MAX_NOISE]; 2],
    nprev_n: [i32; 2],
    nprev_valid: [bool; 2],
    idx_noise: i32,
    prev: Box<AspxFrame>,
    pub tab: AspxTab,
    pub has_tab: bool,
    core: [Vec<f64>; 2],
    pub hot_left: i32,
    pub n_applied: i64,
    pub acpl_on: i32,
    pub acpl_dec: i32,
    rana: [[f64; NWIN]; 2],
    rre: [Ring; 2],
    rim: [Ring; 2],
    acpl: AcplState,
    acpl_work: AcplWork,
    ure: Vec<Ring>,
    uim: Vec<Ring>,
    tmp1r: Vec<Vec<Slot>>,
    tmp1i: Vec<Vec<Slot>>,
    usyn: Vec<Vec<f64>>,
    pub upout: Vec<Vec<f64>>,
    pub de_on: i32,
    pub de_ch: [i32; 2],
    pub de_level: f64,
    de_prev: DeMat,
    dre: [Ring; 2],
    dim: [Ring; 2],
    dsyn: [Vec<f64>; 2],
    de_valid: i64,
    pub deout: [Vec<f64>; 2],
}

const NEW_CHIRP: [[f64; 4]; 4] = [
    [0.0, 0.6, 0.9, 0.98],
    [0.6, 0.75, 0.9, 0.98],
    [0.0, 0.75, 0.9, 0.98],
    [0.0, 0.75, 0.9, 0.98],
];
const SINE_RE: [f64; 4] = [1.0, 0.0, -1.0, 0.0];
const SINE_IM: [f64; 4] = [0.0, 1.0, 0.0, -1.0];
const ENV_SCALE: f64 = 64.0 * 2.0 * 1536.0;

const COMPAND_ALPHA: f64 = 0.65;

mod qmf;
pub use qmf::*;
mod adjust;
use adjust::*;
mod acpl1_frame;
mod pair;
mod sines;
pub use acpl1_frame::*;
