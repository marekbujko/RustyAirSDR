// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! The AC-4 table of contents (TS 103 190-2 6.2.1; bitstream_version 0 / 1: TS 103 190-1 4.2.3) and the
//! presentation choice (TS 103 190-2 4.8.2). Port of libac4dec `toc.c`. A read past the end fails with the reader's
//! eof code (toc.parse).

use crate::bits::{Bits, R};
use crate::render::RN_LFE;

pub const MAX_CMODES: usize = 32;
pub const MAX_PRES: usize = 8;
pub const MAX_PGROUPS: usize = 8;
pub const MAX_GROUPS: usize = 16;
pub const MAX_GSUBS: usize = 8;
pub const MAX_SIZES: usize = 32;

pub const OBJ_DYN: i8 = -1;
pub const OBJ_ISF: i8 = -2;

const PROT_PRIMARY: [i32; 4] = [-1, 8, 32, 128];
const PROT_SECOND: [i32; 4] = [0, 8, 32, 128];

#[derive(Clone, Copy)]
pub struct TocSub {
    /// 0 channel-coded, 1 A-JOC, 2 objects
    pub kind: i32,
    pub channel_mode: i64,
    pub ndot: i32,
    pub index: i64,
    pub sf_multiplier: i32,
    pub back4: i32,
    pub centre: i32,
    pub top: i32,
    pub lfe: i32,
    pub static_dmx: i32,
    pub n_dmx: i32,
    pub n_umx: i64,
    pub dmx_type: [i8; 16],
    pub umx_type: [i8; 64],
    pub n_objects: i32,
    pub objects: i32,
    pub dyn_lfe: i32,
    pub n_assign: i32,
    pub isf_cfg: i32,
    pub assign: [i8; 32],
    pub n_types: i32,
    pub oamd_offset: i32,
    pub types: [i8; 8],
    pub obj_bed: u32,
    pub sus_ver: i32,
}

#[derive(Clone)]
pub struct TocGroup {
    pub substreams_present: i32,
    pub hsf_ext: i32,
    pub channel_coded: i32,
    pub n_subs: usize,
    pub n_subs_all: i64,
    pub subs: [TocSub; MAX_GSUBS],
    pub has_oamd: i32,
    pub oamd_ndot: i32,
    pub n_obj: i32,
    pub oamd_index: i64,
    pub obj_type: [i8; 64],
    pub obj_lfe: [u8; 64],
    pub obj_ajoc: [u8; 64],
    pub bed_mask: u32,
    pub content_classifier: i32,
    pub language: String,
}

#[derive(Clone, Default)]
pub struct TocPres {
    pub config: i32,
    pub version: i32,
    pub md_compat: i32,
    pub presentation_id: i64,
    pub enabled: i32,
    pub n_groups: usize,
    pub groups: [i64; MAX_PGROUPS],
    pub pres_substream: i64,
    pub b_alternative: i32,
    pub b_pres_ndot: i32,
    pub n_sg: i64,
    pub v0: i32,
}

#[derive(Clone, Default)]
pub struct Toc {
    pub bitstream_version: i32,
    pub sequence_counter: i32,
    pub fs_index: i32,
    pub frame_rate_index: i32,
    pub rate_multi: i32,
    pub b_iframe_global: i32,
    pub n_presentations: i64,
    pub payload_base: i64,
    pub n_cmodes: i32,
    pub cmodes: [i64; MAX_CMODES],
    pub n_substreams: i64,
    pub n_sizes: i32,
    pub sizes: [i64; MAX_SIZES],
    pub sizes_sum: f64,
    pub sizes_min: i64,
    pub toc_bytes: usize,
    pub pres: Vec<TocPres>,
    pub n_groups_all: i64,
    pub groups: Vec<TocGroup>,
}

const ISF_N: [i32; 6] = [4, 8, 10, 14, 15, 30];
const BED_AJOC_N: [i32; 8] = [2, 3, 5, 7, 9, 7, 9, 11];
const NONSTD: [i8; 17] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15, 3];
const STD: [[i8; 2]; 10] = [
    [0, 1],
    [2, -9],
    [3, -9],
    [4, 5],
    [6, 7],
    [8, 9],
    [12, 13],
    [10, 11],
    [14, 15],
    [3, -9],
];

const OBJ_NONSTD: [i8; 17] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15, 3];
const OBJ_STD: [[i8; 2]; 10] = STD;

mod sub;
pub use sub::*;
mod info_ajoc;
use info_ajoc::*;
mod parse;
pub use parse::*;
