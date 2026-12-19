// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! A-SPX subband tables, A-SPX side information and A-CPL side information (parsing only): TS 103 190-1 4.2.10,
//! 4.2.13, 5.7.6.3, Pseudocodes 67-72, 76, 77, 79. Port of libac4dec `aspx.c`.

use crate::asf::{Acpl1Cfg, AcplCfg, AspxCfg};
use crate::bits::{Bits, Huff, R, e};
use crate::tables::{AC4T_ACPL_BOOKS, AC4T_ASPX_BOOKS};

pub const MAX_NATS: usize = 16;
pub const MAX_NTS: usize = 32;
pub const MAX_ENV: usize = 8;
pub const MAX_SBG: usize = 24;
pub const MAX_NOISE: usize = 16;
pub const MAX_PATCH: usize = 64;
pub const MAX_LIM: usize = 96;
pub const ACPL_NB: usize = 15;

pub const GRP_NONE: i32 = 0;
pub const GRP_CONCEALED: i32 = 1;
pub const GRP_DATA: i32 = 2;

const TPL_HI: [i32; 23] = [
    18, 19, 20, 21, 22, 23, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 47, 50, 53, 56, 59, 62,
];
const TPL_LO: [i32; 21] = [
    10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 22, 24, 26, 28, 30, 32, 35, 38, 42, 46,
];

pub const FIXFIX: i32 = 0;
pub const FIXVAR: i32 = 1;
pub const VARFIX: i32 = 2;
pub const VARVAR: i32 = 3;
const MAX_NUM_ENV: [i32; 4] = [4, 5, 5, 5];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct AspxTab {
    pub n_master: i32,
    pub master: [i32; MAX_SBG],
    pub n_hi: i32,
    pub hi: [i32; MAX_SBG],
    pub n_lo: i32,
    pub lo: [i32; MAX_SBG],
    pub n_noise: i32,
    pub noise: [i32; MAX_NOISE + 1],
    pub sba: i32,
    pub sbz: i32,
    pub sbx: i32,
    pub num_sb: i32,
    pub n_patches: i32,
    pub patch_num_sb: [i32; MAX_PATCH],
    pub patch_start_sb: [i32; MAX_PATCH],
    pub patches: [i32; MAX_PATCH + 1],
    pub n_lim: i32,
    pub lim: [i32; MAX_LIM],
    pub high2low: [i32; MAX_SBG],
    pub low2high: [i32; MAX_SBG + 1],
}

/// The A-SPX and A-CPL Huffman books.
pub struct AspxBooks {
    pub h: Vec<Huff>,
    pub centre: Vec<i32>,
    pub acpl: Vec<Huff>,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct AspxFraming {
    pub int_class: i32,
    pub num_env: i32,
    pub num_noise: i32,
    pub freq_res: [i32; MAX_ENV],
    pub borders: [i32; MAX_ENV + 1],
    pub tsg_ptr: i32,
    pub sine_at_end: i32,
}

#[derive(Clone, Copy, Default)]
pub struct AspxChd {
    pub fr: AspxFraming,
    pub balance: i32,
    pub ch: i32,
    pub tna: [u8; MAX_NOISE],
    pub ah: [u8; MAX_SBG],
    pub has_fic: bool,
    pub has_tic: bool,
    pub fic: [u8; MAX_SBG],
    pub tic: [u8; MAX_NATS],
    pub comp_set: i32,
    pub comp_on: i32,
    pub comp_avg: i32,
    pub comp_sync: i32,
    pub qmode: i32,
    pub dir_sig: [i32; MAX_ENV],
    pub dir_noise: [i32; 2],
    pub n_sig: [i32; MAX_ENV],
    pub sig: [[i32; MAX_SBG]; MAX_ENV],
    pub n_noi: [i32; 2],
    pub noi: [[i32; MAX_NOISE]; 2],
}

#[derive(Clone, Copy, Default)]
pub struct AspxGrp {
    pub c: [AspxChd; 2],
    pub xover: i32,
}

#[derive(Clone, Copy, Default)]
pub struct AspxState {
    pub stop: [[i32; 2]; 4],
    pub has: [[u8; 2]; 4],
    pub missing: bool,
    pub ptr: [[i32; 2]; 4],
    pub nenv: [[i32; 2]; 4],
    pub has_ptr: [[u8; 2]; 4],
    pub xover: [i32; 4],
}

// ------------------------------------------------------------ A-CPL side information

const ACPL_TYPE: [usize; 11] = [0, 0, 1, 1, 2, 3, 3, 3, 3, 3, 3];
const ACPL_WHICH: [i32; 11] = [0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1];
const ACPL_CB_OFF: [[[i32; 3]; 2]; 4] = [
    [[0, 32, 32], [0, 16, 16]],
    [[0, 8, 8], [0, 4, 4]],
    [[0, 16, 16], [0, 8, 8]],
    [[20, 40, 40], [10, 20, 20]],
];

/// acpl_<SET>_q_prev of the eleven sets (Pseudocode 121); n[k] = 0: none.
#[derive(Clone, Copy, Default)]
pub struct AcplQState {
    pub q: [[i32; ACPL_NB]; 11],
    pub n: [i32; 11],
}

#[derive(Clone, Copy, Default)]
pub struct AcplFrame {
    pub kind: i32,
    pub cfg: AcplCfg,
    pub interp: i32,
    pub n_sets: i32,
    pub ts: [i32; 2],
    pub q: [[[i32; ACPL_NB]; 2]; 11],
}

#[derive(Clone, Copy, Default)]
pub struct Acpl1Frame {
    pub kind: i32,
    pub cfg: Acpl1Cfg,
    pub interp: i32,
    pub n_sets: i32,
    pub ts: [i32; 2],
    pub q: [[[i32; ACPL_NB]; 2]; 2],
}

/// acpl_q state of the two parameters of a module: q[p][band], qn[p].
#[derive(Clone, Copy, Default)]
pub struct Acpl1Q {
    pub q: [[i32; ACPL_NB]; 2],
    pub qn: [i32; 2],
}

mod base;
pub use base::*;
mod hfgen_iwc;
pub use hfgen_iwc::*;
