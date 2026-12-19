// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! Frames in, PCM out: the decoder (decoder.c of libac4dec).
//!
//! One frame per call; the output is that of the frame fed `lookahead` calls earlier, which is what the rules that
//! look ahead need:
//!
//! - parse: frame j when frame j + 1 has arrived (seq.outlier and the TOC-change rule look at the next frame's TOC)
//! - hold: L parsed frames before synthesis, so that audio_size.late can still conceal frames from before the first
//!   aspx_config when the I-frame that brings it arrives
//! - synthesis: IMDCT / overlap-add of frame j
//! - A-SPX: frame j once core frame j + 1 exists; the L/R and Ls/Rs pairs go through the QMF bank (577 samples later
//!   than C and LFE), with the burst guard and the aspx.level check
//! - guard: the output guard judges frame f with G frames after it
//!
//! lookahead N = L + G + 2, G = min(N - 2, 30).
//!
//! Any rule a frame breaks conceals it: every channel gets one zero window (the previous frame's overlap fades out),
//! its A-SPX high band is muted and the A-SPX framing state is held. The output length never changes.

use crate::acpl::Slot;
use crate::ajoc::{AjocFull, bed_of, obj_matrix, obj_matrix_ex};
use crate::asf::{
    self, ACPL1_5X, ACPL1_ICE, ACPL1_PAIR, Acpl1Cfg, AcplCfg, AspxCfg, Books, Element, NCH,
};
use crate::aspx::{
    self, Acpl1Q, AcplQState, AspxBooks, AspxGrp, AspxState, AspxTab, GRP_CONCEALED, GRP_DATA,
    GRP_NONE, MAX_NTS,
};
use crate::aspx_render::{AspxFrame, AspxPair, QRING, QmfTables};
use crate::bits::{Bits, Huff, R, e, np_sum, reason_name};
use crate::de::{DE_HOLD, DE_NONE, DeEntry, DeState, de_metadata};
use crate::filterbank::{FbState, FbTables, fb_block};
use crate::loudness::{
    DRC_AUTO, DRC_OFF, DrcConfig, LC_5X, LC_5X2, LC_5X4, LC_7X, LC_7X2, LC_7X4, LC_LORO, LC_LTRT,
    LC_N, Leveler, MAX_SG, Meta, full_scale, pres_metadata, v0_sub_metadata,
};
use crate::oamd::{
    AJOC_ND, AjocFrame, OAMD_NB, Obj, ObjState, ajoc_input_order, ajoc_tail, objs_tail,
};
use crate::rates::{frame_len_base, rate_ratio};
use crate::render::{
    self, Cdmx, RN_C, RN_L, RN_LB, RN_LFE, RN_LS, RN_LW, RN_R, RN_RB, RN_RS, RN_RW, RN_TBL, RN_TBR,
    RN_TFL, RN_TFR, RN_TSR,
};
use crate::resample::{RsFilter, RsState};
use crate::spectra::{SnfRng, matrix, noise_fill, packed_spectrum, ungroup, unmix, unmix_windows};
use crate::tables::{AC4T_AJOC_BOOKS, AC4T_MISC_BOOKS};
use crate::toc::{self, OBJ_DYN, Toc, TocSub};
use crate::{DEFAULT_FRAME, MAX_CHANNELS, MAX_FRAME, MAX_WIN};

/// Library version of the reference this port follows.
pub const VERSION: &str = "0.3.1";
/// Samples per frame before a stream's rate is known (29.97 fps, 48 kHz).
pub const FRAME_DEFAULT: usize = DEFAULT_FRAME;
/// Most samples one frame can give at the external rate.
pub const MAX_OUT: usize = 2050;
pub const MIN_LOOKAHEAD: i32 = 8;
pub const DEFAULT_LOOKAHEAD: i32 = 180;
/// Most substreams mixed.
pub const MIX_MAX: usize = 4;

pub const ELEMENT_AUTO: i32 = 0;
/// 5_X channel element (5.1)
pub const ELEMENT_5X: i32 = 1;
/// channel_pair_element (stereo)
pub const ELEMENT_PAIR: i32 = 2;
/// single_channel_element (C)
pub const ELEMENT_MONO: i32 = 3;
/// 3_0_channel_element (L R C)
pub const ELEMENT_3_0: i32 = 4;
/// 5_X without LFE (L R C Ls Rs)
pub const ELEMENT_5_0: i32 = 5;
/// 7_X_channel_element
pub const ELEMENT_7X: i32 = 6;
/// immersive_channel_element (7.0.4 / 7.1.4)
pub const ELEMENT_ICE: i32 = 7;
/// an A-JOC / object substream
pub const ELEMENT_AJOC: i32 = 8;

pub const LAYOUT_NATIVE: i32 = 0;
pub const LAYOUT_2_0: i32 = 1;
pub const LAYOUT_5_1: i32 = 2;
pub const LAYOUT_5_1_2: i32 = 3;
pub const LAYOUT_5_1_4: i32 = 4;
pub const LAYOUT_7_1: i32 = 5;
pub const LAYOUT_7_1_2: i32 = 6;
pub const LAYOUT_7_1_4: i32 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Status {
    /// decoded
    #[default]
    Ok,
    /// broke a bitstream rule or a level check fired
    Concealed,
    /// could not be decoded and nothing to conceal from: silence
    Bad,
}

/// One output frame.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub status: Status,
    /// short reason code when not OK
    pub reason: Option<&'static str>,
    /// which input frame this is (0, 1, ...)
    pub index: i64,
    pub n_channels: usize,
    pub n_samples: usize,
    /// planar, decoder scale; pcm[c][..n_samples]
    pub pcm: Vec<Vec<f64>>,
    /// -1 if the TOC did not parse
    pub sequence_counter: i32,
    pub iframe: bool,
    pub seq_jump: bool,
    pub sample_rate: i32,
}

/// Decoder statistics (ac4dec_stats).
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub n_frames: i64,
    pub n_out: i64,
    pub n_ok: i64,
    pub n_concealed: i64,
    pub n_bad: i64,
    pub n_seq_jumps: i64,
    pub n_guard: i64,
    pub n_aspx_level: i64,
    pub n_burst: i64,
    pub n_late: i64,
    pub element: i32,
    pub acpl3: bool,
    pub frame_len: i32,
    pub out_rate: i32,
    pub aspx: bool,
}

/// A presentation of one TOC (ac4dec_presentation).
#[derive(Clone, Debug, Default)]
pub struct Presentation {
    pub index: i32,
    pub presentation_id: i64,
    pub config: i32,
    pub enabled: bool,
    pub md_compat: i32,
    pub version: i32,
    pub language: String,
    pub content: &'static str,
    pub channel_mode: i32,
    pub decodable: bool,
    pub object_coded: bool,
    pub is_default: bool,
}

const MIN_FRAME_BYTES: usize = 4;
const MAX_FRAME_BYTES: usize = 65536;
const RELEARN: i32 = 3;
const LATE_MAJORITY: f64 = 0.9;
const MAX_PENDING: usize = 4096;
const FRAME: usize = MAX_FRAME;
const HF_DELAY: usize = 577;

const MAX_HF_RATIO: f64 = 16.0;
const HF_MIN_FRAC: f64 = 0.03;
const HF_TAIL: i32 = 2;
const G_RATIO: f64 = 3.0;
const G_RELEASE: f64 = 0.9999;
const G_INIT_RELEASE: f64 = 0.9995;
const G_UP: f64 = 2.0;
const G_FLOOR_FRAC: f64 = 0.05;
const G_INIT_FRAC: f64 = 0.75;
const G_WARM: usize = 30;
const G_KTH: usize = 5;
const G_L: usize = 6;
const G_S: usize = 4;
const G_SPREAD: f64 = 4.0;
const G_NEAR: usize = 3;
const G_NEAR_RATIO: f64 = 2.0;
const G_RAMP: usize = 256;
const G_TP_WIN: usize = 3;
const G_TP_MARGIN_DB: f64 = 20.0;
const G_TP_NEAR_DB: f64 = 12.0;
const G_TP_STEP: f64 = 0.25;

const CH_L: usize = 0;
const CH_R: usize = 1;
const CH_C: usize = 2;
const CH_LFE: usize = 3;
const CH_LS: usize = 4;
const CH_RS: usize = 5;
const CH_X1: usize = 6;
const CH_X2: usize = 7;
const CH_LB: usize = 8;
const CH_RB: usize = 9;
const CH_TBL: usize = 10;
const CH_TBR: usize = 11;
const NOUT: usize = MAX_CHANNELS;
const NPAIR: usize = 4;

#[derive(Clone, Copy, Default, PartialEq)]
struct TocShape {
    bv: i32,
    fs: i32,
    fri: i32,
    n_pres: i64,
    n_cmodes: i32,
    cmodes: [i64; toc::MAX_CMODES],
    n_sub: i64,
}

#[derive(Clone, Copy, Default)]
struct Relearn {
    valid: bool,
    reason: u8,
    shape: TocShape,
    mode: i32,
    n: i32,
}

/// A frame between parse and synthesis (without its windows).
#[derive(Clone, Copy, Default)]
struct RecInfo {
    index: i64,
    code: u8,
    unknown: bool,
    seq: i32,
    iframe: bool,
    seq_jump: bool,
    mask: u32,
    nwin: [i32; NCH],
    wlen: [[i32; MAX_WIN]; NCH],
    af: [AspxFrame; NPAIR],
    meta: Meta,
    de: DeEntry,
    has_obj: bool,
}

struct Rec {
    i: RecInfo,
    /// NCH x FRAME
    win: Vec<f64>,
}

/// A frame from before the first aspx_config (audio_size.late).
struct Pending {
    index: i64,
    sub: Vec<u8>,
    bits: usize,
    start: usize,
    size: usize,
    ifr: bool,
    acpl3: bool,
    n_acpl1: i32,
    n_blocks: i32,
    blk_grp: [i32; 4],
    blk_two: [i32; 4],
}

/// An output frame waiting for the guard.
#[derive(Clone)]
struct OutF {
    index: i64,
    code: u8,
    unknown: bool,
    seq: i32,
    iframe: bool,
    seq_jump: bool,
    forced: bool,
    aspx_flag: bool,
    tp_fired: bool,
    pk: f64,
    ok: bool,
    n: usize,
    meta: Meta,
    has_obj: bool,
    n_dev: i32,
    dev: [[i32; 2]; OAMD_NB],
    dblk: Vec<[Obj; 17]>,
    pcm: Vec<Vec<f64>>,
}

#[derive(Clone, Copy, Default)]
struct Guard {
    floor: f64,
    init: f64,
    rf: f64,
    seeded: bool,
    last: [f64; NOUT],
    has_last: bool,
    muted: bool,
    forced_hist: [bool; G_NEAR],
    tp_hist: [f64; G_TP_WIN],
    tp_has: [bool; G_TP_WIN],
    n_tp: usize,
    tp_off: f64,
    n_hist: usize,
    n_fired: i64,
    n_sustained: i64,
    n_truepk: i64,
}

const CONTENT: [&str; 8] = [
    "complete main",
    "music and effects",
    "visually impaired",
    "hearing impaired",
    "dialogue",
    "commentary",
    "emergency",
    "voice over",
];

/// The AC-4 decoder (struct ac4dec).
pub struct Decoder {
    cfg: Config,
    n_la: i32,
    l: i32,
    g: i32,
    element: i32,
    n_ch: usize,
    ch_mode: i32,
    ice_back4: i32,
    ice_top: i32,
    ice_known: bool,
    ajoc_info: TocSub,
    ajoc_known: bool,
    obj: ObjState,
    obj_bak: ObjState,
    ajoc_huff: Vec<Huff>,
    ajf: Vec<AjocFrame>,
    ajoc_full: bool,
    ajx: Option<Box<AjocFull>>,
    ajout: Vec<Vec<f64>>,
    ajin_r: Vec<Vec<Slot>>,
    ajin_i: Vec<Vec<Slot>>,
    or_init: bool,
    or_n: i32,
    or_k: i32,
    lc_has: [bool; LC_N],
    lc: [f64; LC_N],
    is_dmx: bool,
    or_cur: Vec<f64>,
    or_start: Vec<f64>,
    or_tgt: Vec<f64>,
    out_ch: [usize; NOUT],
    n_lay: usize,
    rmat: Vec<f64>,
    cdmx_held: Cdmx,
    el_mask: u32,
    pair_ch: [[usize; 2]; NPAIR],
    rate_known: bool,
    fs: i32,
    fri: i32,
    fl: i32,
    nats: i32,
    rs_fixed: bool,
    rs_up: i32,
    rs_down: i32,
    out_rate: i32,
    drc_hcb: Huff,
    de_hcb: [Huff; 4],
    de_state: DeState,
    drc_state: DrcConfig,
    lev: Option<Box<Leveler>>,
    books: Books,
    abk: AspxBooks,
    fbt: FbTables,
    rsf: Option<RsFilter>,
    qmf: QmfTables,
    el: Box<Element>,
    spec: Vec<Vec<f64>>,
    spec_n: [usize; NCH],
    tmp: Vec<f64>,

    // ---- stream state
    acpl3: bool,
    acpl1: i32,
    have_shape: bool,
    shape: TocShape,
    mode: i32,
    seq_prev: i32,
    relearn: Relearn,
    has_cfg: bool,
    acfg: AspxCfg,
    tab: AspxTab,
    has_pcfg: bool,
    pcfg: AcplCfg,
    fstate: AspxState,
    aq: AcplQState,
    aq1: [Acpl1Q; 4],
    has_pcfg1: bool,
    pcfg1: Acpl1Cfg,
    pend: Vec<Pending>,
    late_done: bool,

    // ---- input
    raw: Vec<u8>,
    raw_null: bool,
    has_raw: bool,
    n_in: i64,
    n_parsed: i64,

    // ---- held records
    recs: Vec<Rec>,
    rec_cap: usize,
    rec_first: i64,
    rec_n: usize,

    // ---- synthesis + A-SPX
    fb: Vec<FbState>,
    n_synth: i64,
    core: Vec<Vec<f64>>,
    core_prev: Vec<Vec<f64>>,
    core_tail: Vec<Vec<f64>>,
    prev_info: RecInfo,
    pair: Vec<AspxPair>,
    pair_active: [bool; NPAIR],
    syn_tab: [AspxTab; NPAIR],
    has_syn_tab: [bool; NPAIR],
    pair_start: [i64; NPAIR],
    path_on: [bool; NPAIR],
    finished: bool,
    hf: Vec<[Vec<f64>; 2]>,
    reorder: Vec<Vec<f64>>,
    dcore: Vec<[Vec<f64>; 2]>,

    // ---- guard
    ring: Vec<OutF>,
    ring_cap: usize,
    ring_n: usize,
    ring_first: i64,
    guard: Guard,

    // ---- output
    rs: Vec<RsState>,
    cur: OutF,
    flushing: bool,

    // ---- stats
    st: Stats,
    sus0: bool,
    v0: bool,
    // ---- mixing
    mix_decided: bool,
    mix_n: usize,
    mix_version: i32,
    objmix: bool,
    lay_slot: [usize; NOUT],
    mix_gprev: Vec<Vec<[f64; NOUT]>>,
    mix_gn: [usize; MIX_MAX],
    mix_ghas: [bool; MIX_MAX],
    kid: Vec<Decoder>,
    kid_out: Vec<Frame>,
    kid_have: Vec<bool>,
    mix_type: [i32; MIX_MAX],
    mix_sg: [usize; MIX_MAX],
    mix_n_sg: usize,
    mix_sgdb: [f64; MAX_SG],
    mix_has_assoc: bool,
    mix_has_sc: [bool; 4],
    mix_sc: [f64; 4],
    reasons: [i64; e::COUNT as usize],
}

struct ParseVars {
    resume: i32,
    seq: i32,
}

mod config;
pub use config::*;
mod frame;
pub use frame::*;
mod need_mask;
use need_mask::*;
mod assemble;
mod guard_one;
mod joint_steps;
mod late_closure;
mod mix_decide;
mod obj_render_frame;
mod parse_body;
mod setup;
use mix_decide::*;
