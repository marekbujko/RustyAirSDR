// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! OAMD and A-JOC side information (TS 103 190-2 6.2.3.4, 6.2.5, 6.2.8). Port of libac4dec `oamd.c`.

use crate::bits::{Bits, Huff, R, e};
use crate::render::RN_LFE;
use crate::toc::{OBJ_DYN, TocGroup, TocSub, oamd_common_data};

pub const AJOC_NU: usize = 64;
pub const AJOC_ND: usize = 7;
pub const OAMD_NB: usize = 7;

/// One object's state (oamd.ObjState).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obj {
    pub gain: f64,
    pub priority: f64,
    pub active: bool,
    pub px: i32,
    pub py: i32,
    pub pz: i32,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub zone_mask: i32,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct OamdTiming {
    pub has: bool,
    pub sample_offset: i32,
    pub n: i32,
    pub off: [i32; OAMD_NB],
    pub ramp: [i32; OAMD_NB],
}

/// The A-JOC / object substream's objects between frames.
#[derive(Clone)]
pub struct ObjState {
    pub init: bool,
    pub blocks: i32,
    pub n_dlg: i32,
    pub n_grp: i32,
    pub dmx: [Obj; 17],
    pub umx: Vec<Obj>,
    pub dt: OamdTiming,
    pub ut: OamdTiming,
    pub qd: Vec<[[u8; 23]; AJOC_ND]>,
    pub qw: Vec<[[u8; 23]; AJOC_ND]>,
    pub nd_: Vec<[u8; AJOC_ND]>,
    pub nw_: Vec<[u8; AJOC_ND]>,
}

/// One frame's A-JOC data and OAMD block updates.
#[derive(Clone)]
pub struct AjocFrame {
    pub nd: i32,
    pub en: [i32; AJOC_ND],
    pub ndp: i32,
    pub start: [i32; 3],
    pub ramp: [i32; 3],
    pub present: [u8; AJOC_NU],
    pub nb: [u8; AJOC_NU],
    pub qs: [u8; AJOC_NU],
    /// [data point][object][dry 0..6, wet 7..13][band]
    pub q: Vec<Vec<[[u8; 23]; 2 * AJOC_ND]>>,
    pub n_dev: i32,
    pub n_uev: i32,
    pub dev: [[i32; 2]; OAMD_NB],
    pub uev: [[i32; 2]; OAMD_NB],
    pub dblk: Vec<[Obj; 17]>,
    pub ublk: Vec<Vec<Obj>>,
}

mod obj;
use obj::*;
mod ajoc_side;
pub use ajoc_side::*;
