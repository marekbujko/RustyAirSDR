// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! ASF (MDCT core) bitstream parse: framing (asf_transform_info / asf_psy_info), section, spectral, scale factor
//! and noise fill data, stereo side information (all sap_modes), and the channel element walks (TS 103 190-1
//! 4.2.6 - 4.2.10, TS 103 190-2 6.2.4). Port of libac4dec `asf.c`.

use crate::bits::{Bits, Huff, R, e};
use crate::tables::{AC4T_SFB, Sfb};
use crate::{MAX_FRAME, MAX_SFB, MAX_WIN};

const MAX_QUANT: i32 = 8191;
const MAX_EXT_N: i32 = 8;
const SF_CENTRE: i32 = 60;
const SNF_CENTRE: i32 = 17;
pub const SF_NONE: i16 = -32768;

pub const NCH: usize = 8;
pub const MAX_ST: usize = 9;
pub const K_L: usize = 0;
pub const K_R: usize = 1;
pub const K_C: usize = 2;
pub const K_LFE: usize = 3;
pub const K_LS: usize = 4;
pub const K_RS: usize = 5;
pub const K_X1: usize = 6;
pub const K_X2: usize = 7;

pub const ACPL1_NONE: i32 = 0;
pub const ACPL1_5X: i32 = 1;
pub const ACPL1_PAIR: i32 = 2;
pub const ACPL1_ICE: i32 = 3;

const N_GRP_BITS: [[i32; 4]; 4] = [[15, 10, 8, 7], [10, 7, 4, 3], [8, 4, 3, 1], [7, 3, 1, 1]];

const CB_MOD: [i32; 12] = [0, 3, 3, 3, 3, 9, 9, 8, 8, 13, 13, 17];
const CB_OFF: [i32; 12] = [0, 1, 1, 0, 0, 4, 4, 0, 0, 0, 0, 0];
const CB_DIM: [i32; 12] = [0, 4, 4, 4, 4, 2, 2, 2, 2, 2, 2, 2];

#[derive(Clone, Copy, Default)]
pub struct Framing {
    pub fl: i32,
    pub is_long: bool,
    pub tl: [i32; 2],
    pub lens: [i32; 2],
    pub different: bool,
    pub max_sfb: [i32; 2],
    pub n_max_sfb: i32,
    pub max_sfb_side: [i32; 2],
    pub n_max_sfb_side: i32,
    pub side: bool,
    pub num_windows: i32,
    pub num_groups: i32,
    pub w2g: [i32; MAX_WIN],
    pub nwin: [i32; MAX_WIN],
    pub glen: [i32; MAX_WIN],
    pub gmax: [i32; MAX_WIN],
    pub gbase: [i32; MAX_WIN],
    pub gtab: [Option<&'static Sfb>; MAX_WIN],
}

#[derive(Clone)]
pub struct Chan {
    pub lines: [i32; MAX_FRAME],
    pub n_lines: i32,
    pub sfs: [[i16; MAX_SFB]; MAX_WIN],
    pub has_snf: bool,
    pub snf: [[i16; MAX_SFB]; MAX_WIN],
}

#[derive(Clone, Copy)]
pub struct Stereo {
    pub sap_mode: i32,
    pub ms_used: [[u8; MAX_SFB]; MAX_WIN],
    pub coeff_all: bool,
    pub coeff_used: [[u8; MAX_SFB]; MAX_WIN],
    pub delta_code_time: i32,
    pub dpcm: [[i16; MAX_SFB]; MAX_WIN],
}

/// The ASF books (1..11, scale factors, noise fill) and the stream's frame_len_base.
pub struct Books {
    pub cb: Vec<Huff>,
    pub sf: Huff,
    pub snf: Huff,
    pub fl: i32,
}

/// aspx_config(), Table 50.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct AspxCfg {
    pub quant_mode_env: i32,
    pub start_freq: i32,
    pub stop_freq: i32,
    pub master_freq_scale: i32,
    pub interpolation: i32,
    pub preflat: i32,
    pub limiter: i32,
    pub noise_sbg: i32,
    pub num_env_bits_fixfix: i32,
    pub freq_res_mode: i32,
}

/// acpl_config_2ch(), Table 60.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct AcplCfg {
    pub num_param_bands: i32,
    pub param_band: i32,
    pub quant_mode_0: i32,
    pub quant_mode_1: i32,
}

/// acpl_config_1ch(), Table 59.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Acpl1Cfg {
    pub num_param_bands: i32,
    pub param_band: i32,
    pub qmf_band: i32,
    pub quant_mode: i32,
}

#[derive(Clone, Copy, Default)]
pub struct Step {
    pub kind: i32,
    pub nk: i32,
    pub matsel: i32,
    pub st0: i32,
    pub key: [usize; 5],
}

#[derive(Clone, Copy, Default)]
pub struct Side {
    pub ka: usize,
    pub kb: usize,
    pub st: usize,
}

/// The parsed element (libac4dec `ac4_element`).
#[derive(Clone)]
pub struct Element {
    pub mode: i32,
    pub acpl3: bool,
    pub acpl1: i32,
    pub has_aspx_cfg: bool,
    pub has_acpl_cfg: bool,
    pub aspx_cfg: AspxCfg,
    pub acpl_cfg: AcplCfg,
    pub acpl1_cfg: Acpl1Cfg,
    pub n_blocks: i32,
    pub blk_grp: [i32; 4],
    pub blk_two: [i32; 4],
    pub n_acpl1: i32,
    pub comp_present: bool,
    pub comp_sync: bool,
    pub comp_n: i32,
    pub comp_on: [i32; 5],
    pub comp_avg: i32,
    pub r_silent: bool,
    pub comp_c: i32,
    pub comp_var: bool,
    pub tail: i32,
    pub audio_size: usize,
    pub audio_start: usize,
    pub bits_end: usize,
    pub fr: [Framing; NCH],
    pub ch: Vec<Chan>,
    pub has_ch: [bool; NCH],
    pub st: [Stereo; MAX_ST],
    pub n_st: usize,
    pub n_steps: usize,
    pub steps: [Step; 4],
    pub n_side: usize,
    pub side: [Side; 2],
    pub order: [usize; NCH],
    pub n_order: usize,
}

#[derive(Clone, Copy, Default)]
struct Sect {
    cb: i32,
    s0: i32,
    s1: i32,
}

/// Tables B.8 - B.19: max_sfb_master at the largest signalled transform length -> the max_sfb of a block of
/// another length.
struct MsfbMaster {
    lmax: i32,
    n_rows: i32,
    len: [i32; 4],
    v: &'static [&'static [u8]],
}

const MM_2048: [&[u8]; 4] = [
    &[
        0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 11, 11, 12, 12, 13, 13, 14, 15, 15, 16,
        17, 18, 19, 19, 20, 21,
    ],
    &[
        0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 10, 10, 11, 12, 13,
        14, 15, 16, 17,
    ],
    &[
        0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 6, 6, 7, 7, 8,
        8, 8,
    ],
    &[
        0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 4, 4, 4,
        5, 5,
    ],
];
const MM_1024: [&[u8]; 3] = [
    &[
        0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 11, 12, 14, 15, 16, 17, 18, 19, 20, 21,
        22, 23, 24, 25, 26, 27,
    ],
    &[
        0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, 6, 7, 8, 8, 8, 9, 9, 10, 11, 11, 12, 12,
        13, 13, 14,
    ],
    &[
        0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 5, 5, 5, 6, 6, 6, 7, 7, 8, 8,
        8, 9,
    ],
];
const MM_512: [&[u8]; 2] = [
    &[
        0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
        14, 15, 16, 17, 17,
    ],
    &[
        0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10,
        11, 12,
    ],
];
const MM_256: [&[u8]; 1] = [&[0, 1, 1, 2, 2, 3, 3, 4, 5, 6, 6, 7, 8, 9, 9, 10]];
const MM_384: [&[u8]; 2] = [
    &[0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8],
    &[0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4],
];
const MM_192: [&[u8]; 1] = [&[0, 1, 1, 2, 2, 3, 3, 4]];

const MSFB_MASTER: [MsfbMaster; 12] = [
    MsfbMaster {
        lmax: 2048,
        n_rows: 32,
        len: [1024, 512, 256, 128],
        v: &MM_2048,
    },
    MsfbMaster {
        lmax: 1024,
        n_rows: 32,
        len: [512, 256, 128, 0],
        v: &MM_1024,
    },
    MsfbMaster {
        lmax: 512,
        n_rows: 32,
        len: [256, 128, 0, 0],
        v: &MM_512,
    },
    MsfbMaster {
        lmax: 256,
        n_rows: 16,
        len: [128, 0, 0, 0],
        v: &MM_256,
    },
    MsfbMaster {
        lmax: 1920,
        n_rows: 32,
        len: [960, 480, 240, 120],
        v: &MM_2048,
    },
    MsfbMaster {
        lmax: 960,
        n_rows: 32,
        len: [480, 240, 120, 0],
        v: &MM_1024,
    },
    MsfbMaster {
        lmax: 480,
        n_rows: 32,
        len: [240, 120, 0, 0],
        v: &MM_512,
    },
    MsfbMaster {
        lmax: 240,
        n_rows: 16,
        len: [120, 0, 0, 0],
        v: &MM_256,
    },
    MsfbMaster {
        lmax: 1536,
        n_rows: 32,
        len: [768, 384, 192, 96],
        v: &MM_2048,
    },
    MsfbMaster {
        lmax: 768,
        n_rows: 32,
        len: [384, 192, 96, 0],
        v: &MM_1024,
    },
    MsfbMaster {
        lmax: 384,
        n_rows: 16,
        len: [192, 96, 0, 0],
        v: &MM_384,
    },
    MsfbMaster {
        lmax: 192,
        n_rows: 8,
        len: [96, 0, 0, 0],
        v: &MM_192,
    },
];

const NPB: [i32; 4] = [15, 12, 9, 7];

mod framing;
pub use framing::*;
mod band_nonzero;
pub use band_nonzero::*;
mod parse_5x_lfe;
pub use parse_5x_lfe::*;
mod parse_ajoc;
pub use parse_ajoc::*;
