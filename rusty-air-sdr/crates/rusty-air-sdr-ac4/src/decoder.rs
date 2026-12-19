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

/// Decoder settings (ac4dec_config). `Config::default()` = automatic element, every channel, external rate,
/// default lookahead, guard on.
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub element: i32,
    /// 0 = every channel of the element; 2 = L, R only
    pub channels: i32,
    /// false = the external rate (48 / 44.1 kHz) through the stream's resampler; true = frame_len_base samples per frame
    pub internal_rate: bool,
    /// frames of delay, 0 = DEFAULT_LOOKAHEAD
    pub lookahead: i32,
    pub no_guard: bool,
    /// 0 = automatic; n > 0 = the n-th presentation of the TOC
    pub presentation: i32,
    /// n > 0: the presentation whose presentation_id is n - 1
    pub presentation_id: i64,
    /// preferred language (BCP 47), "" = none
    pub language: String,
    /// loudness normalisation and DRC: pcm then in units of full scale
    pub loudness: bool,
    pub target_level: f64,
    /// 0 = the stream's DRC mode for target_level, -1 = off, n > 0 = DRC mode ID n - 1
    pub drc: i32,
    /// 7_X: 5 - 10; ICE: 11 or 12; 0 = from the stream
    pub ch_mode: i32,
    /// dialogue enhancement gain in dB, 0 = off
    pub de_level: f64,
    /// which channel-coded substream of the presentation (0 = the main one)
    pub substream: i32,
    /// the main substream only
    pub no_mix: bool,
    /// associated audio gain, dB <= 0
    pub assoc_gain: f64,
    /// output layout (LAYOUT_*), 0 = the decoded channels
    pub layout: i32,
    /// ICE: the channels the substream signals present (bit 4 set: valid)
    pub present: i32,
    /// AJOC: true = core decoding (downmix objects rendered)
    pub ajoc_core: bool,
    /// layout 2.0: 0 LoRo, 1 LtRt, 2 LtRt PLII, 3 the stream's preferred
    pub stereo_dmx: i32,
}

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

impl Frame {
    fn clear(&mut self) {
        self.status = Status::Ok;
        self.reason = None;
        self.index = -1;
        self.n_channels = 0;
        self.n_samples = 0;
        for c in self.pcm.iter_mut() {
            c.clear();
        }
        self.sequence_counter = -1;
        self.iframe = false;
        self.seq_jump = false;
        self.sample_rate = 0;
    }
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

pub fn reason(code: u8) -> &'static str {
    reason_name(code)
}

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

impl OutF {
    fn new() -> OutF {
        OutF {
            index: 0,
            code: 0,
            unknown: false,
            seq: 0,
            iframe: false,
            seq_jump: false,
            forced: false,
            aspx_flag: false,
            tp_fired: false,
            pk: 0.0,
            ok: false,
            n: 0,
            meta: Meta::default(),
            has_obj: false,
            n_dev: 0,
            dev: [[0; 2]; OAMD_NB],
            dblk: vec![[Obj::zeroed(); 17]; OAMD_NB],
            pcm: vec![vec![0.0; FRAME]; NOUT],
        }
    }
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

// ------------------------------------------------------------ helpers
fn seq_continues(cur: i32, prev: i32) -> bool {
    if prev < 0 {
        return true;
    }
    if cur == prev + 1 {
        return true;
    }
    if cur == 1 && prev == 1020 {
        return true;
    }
    if cur != 0 && prev == 0 {
        return true;
    }
    false
}

fn seq_next(c: i32) -> i32 {
    if c < 0 {
        return -1;
    }
    if c == 1020 { 1 } else { c + 1 }
}

fn seq_prev_of(c: i32) -> i32 {
    if c < 0 {
        return -1;
    }
    if c <= 1 { 1020 } else { c - 1 }
}

/// robust.peek_counter: -1 when not peekable
fn peek_counter(f: Option<&[u8]>) -> i32 {
    let Some(f) = f else { return -1 };
    if f.len() < 2 {
        return -1;
    }
    let v = ((f[0] as u32) << 8) | f[1] as u32;
    if (v >> 14) == 3 {
        return -1;
    }
    ((v >> 4) & 0x3FF) as i32
}

fn shape_of(t: &Toc) -> TocShape {
    let mut s = TocShape {
        bv: t.bitstream_version,
        fs: t.fs_index,
        fri: t.frame_rate_index,
        n_pres: t.n_presentations,
        n_cmodes: t.n_cmodes,
        n_sub: t.n_substreams,
        ..Default::default()
    };
    let n = (t.n_cmodes.max(0) as usize).min(toc::MAX_CMODES);
    s.cmodes[..n].copy_from_slice(&t.cmodes[..n]);
    s
}

fn shape_eq_tail(a: &TocShape, b: &TocShape) -> bool {
    if a.n_pres != b.n_pres || a.n_cmodes != b.n_cmodes || a.n_sub != b.n_sub {
        return false;
    }
    let n = (a.n_cmodes.max(0) as usize).min(toc::MAX_CMODES);
    a.cmodes[..n] == b.cmodes[..n]
}

fn shape_eq(a: &TocShape, b: &TocShape) -> bool {
    a.bv == b.bv && a.fs == b.fs && a.fri == b.fri && shape_eq_tail(a, b)
}

fn relearn_accept(r: &mut Relearn, reason: u8, s: &TocShape, mode: i32, at_iframe: bool) -> bool {
    if r.valid && r.reason == reason && r.mode == mode && shape_eq(&r.shape, s) {
        r.n += 1;
    } else {
        r.valid = true;
        r.reason = reason;
        r.shape = *s;
        r.mode = mode;
        r.n = 1;
    }
    if at_iframe || r.n >= RELEARN {
        r.valid = false;
        r.n = 0;
        return true;
    }
    false
}

/// the presentation this decoder takes (TS 103 190-2 4.8.2)
fn choose_pres(c: &Config, t: &Toc) -> i32 {
    toc::choose(t, c.presentation - 1, c.presentation_id - 1, &c.language)
}

/// the cfg.substream-th channel-coded substream of the chosen presentation
fn chosen_sub(c: &Config, t: &Toc) -> Option<TocSub> {
    let k = c.substream.max(0) as usize;
    let v = toc::audio_substreams(t, choose_pres(c, t), MIX_MAX);
    v.get(k).map(|x| x.0)
}

fn element_of_toc(c: &Config, t: &Toc) -> i32 {
    let Some(s) = chosen_sub(c, t) else {
        return ELEMENT_AUTO;
    };
    if s.kind == 1 || s.kind == 2 {
        return ELEMENT_AJOC;
    }
    let cm = s.channel_mode;
    match cm {
        0 => return ELEMENT_MONO,
        1 => return ELEMENT_PAIR,
        2 => return ELEMENT_3_0,
        3 => return ELEMENT_5_0,
        4 => return ELEMENT_5X,
        _ => {}
    }
    if (5..=10).contains(&cm) {
        // presentation_version 2 with a 7.x mode: a channel_pair_element
        let pi = choose_pres(c, t);
        if pi >= 0 && (pi as usize) < t.n_pres() && t.pres[pi as usize].version == 2 {
            return ELEMENT_PAIR;
        }
        return ELEMENT_7X;
    }
    if (11..=14).contains(&cm) {
        return ELEMENT_ICE;
    }
    ELEMENT_AUTO
}

fn ch_mode_of_toc(c: &Config, t: &Toc) -> i32 {
    match chosen_sub(c, t) {
        Some(s) if (5..=14).contains(&s.channel_mode) => s.channel_mode as i32,
        _ => 0,
    }
}

/// parse a TOC without side effects
fn toc_try(data: Option<&[u8]>) -> Option<Toc> {
    let data = data?;
    if data.is_empty() {
        return None;
    }
    let mut b = Bits::new(data, e::TOC_PARSE);
    let mut t = Toc::default();
    toc::parse(&mut b, &mut t).ok()?;
    Some(t)
}

fn toc_probe(data: &[u8]) -> Option<Toc> {
    if data.len() > MAX_FRAME_BYTES {
        return None;
    }
    toc_try(Some(data))
}

/// The element of a stream from one frame's TOC (automatic presentation).
pub fn probe(data: &[u8]) -> i32 {
    probe_config(None, data)
}

/// The element of the presentation cfg chooses.
pub fn probe_config(cfg: Option<&Config>, data: &[u8]) -> i32 {
    let c = cfg.cloned().unwrap_or_default();
    match toc_probe(data) {
        Some(t) => element_of_toc(&c, &t),
        None => ELEMENT_AUTO,
    }
}

/// The 7_X / ICE channel mode of a frame's chosen audio substream, or 0.
pub fn probe_ch_mode(cfg: Option<&Config>, data: &[u8]) -> i32 {
    let c = cfg.cloned().unwrap_or_default();
    let Some(t) = toc_probe(data) else { return 0 };
    if element_of_toc(&c, &t) != ELEMENT_7X && element_of_toc(&c, &t) != ELEMENT_ICE {
        return 0;
    }
    ch_mode_of_toc(&c, &t)
}

/// The immersive presence flags of a frame's chosen audio substream (see Config::present), or 0.
pub fn probe_present(cfg: Option<&Config>, data: &[u8]) -> i32 {
    let c = cfg.cloned().unwrap_or_default();
    let Some(t) = toc_probe(data) else { return 0 };
    match chosen_sub(&c, &t) {
        Some(s) if (11..=14).contains(&s.channel_mode) => {
            16 | (if s.back4 != 0 { 1 } else { 0 })
                | (if s.centre != 0 { 2 } else { 0 })
                | (s.top << 2)
        }
        _ => 0,
    }
}

/// The rate signalling of one frame's TOC: (fs_index, frame_rate_index).
pub fn probe_rate(data: &[u8]) -> Option<(i32, i32)> {
    toc_probe(data).map(|t| (t.fs_index, t.frame_rate_index))
}

/// Tables 83, 84 for a rate: (frame_len, up, down, out_rate, fps).
pub fn rate_info(fs_index: i32, frame_rate_index: i32) -> Option<(i32, i32, i32, i32, f64)> {
    const FPS: [f64; 14] = [
        24000.0 / 1001.0,
        24.0,
        25.0,
        30000.0 / 1001.0,
        30.0,
        48000.0 / 1001.0,
        48.0,
        50.0,
        60000.0 / 1001.0,
        60.0,
        100.0,
        120000.0 / 1001.0,
        120.0,
        48000.0 / 2048.0,
    ];
    let fl = frame_len_base(fs_index, frame_rate_index);
    if fl == 0 {
        return None;
    }
    let (u, dn) = rate_ratio(fs_index, frame_rate_index);
    Some((
        fl,
        u,
        dn,
        if fs_index == 0 { 44100 } else { 48000 },
        FPS[frame_rate_index as usize],
    ))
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

/// The presentations of one frame's TOC, or None when it does not parse.
pub fn presentations(data: &[u8]) -> Option<Vec<Presentation>> {
    let t = toc_probe(data)?;
    let c = Config::default();
    let chosen = choose_pres(&c, &t);
    let mut out = Vec::new();
    for pi in 0..t.n_pres() {
        let p = &t.pres[pi];
        let s = toc::audio_substream(&t, pi as i32);
        let mut o = Presentation {
            index: pi as i32,
            presentation_id: p.presentation_id,
            config: p.config,
            enabled: p.enabled != 0,
            md_compat: p.md_compat,
            version: p.version,
            channel_mode: s.map(|s| s.channel_mode as i32).unwrap_or(-1),
            decodable: s.is_some(),
            is_default: pi as i32 == chosen,
            content: "",
            ..Default::default()
        };
        for k in 0..p.n_groups {
            let gi = p.groups[k];
            if gi < 0 || gi as usize >= t.n_groups() {
                continue;
            }
            let g = &t.groups[gi as usize];
            if o.language.is_empty() && !g.language.is_empty() {
                o.language = g.language.clone();
            }
            if o.content.is_empty() && g.content_classifier >= 0 {
                o.content = CONTENT[(g.content_classifier & 7) as usize];
            }
            for j in 0..g.n_subs {
                if g.subs[j].kind != 0 {
                    o.object_coded = true;
                }
            }
        }
        out.push(o);
    }
    Some(out)
}

/// The level the output guard is scaled to, per element.
pub fn ref_peak(e: i32) -> f64 {
    if e == ELEMENT_PAIR || e == ELEMENT_MONO {
        2.0e5
    } else {
        9.0e5
    }
}

/// elements.ice_channels: L R C [LFE] Ls Rs [Lb Rb] [Tfl Tfr] [Tbl Tbr]
fn ice_slots(ch_mode: i32, back4: i32, top: i32, slot: &mut [usize]) -> usize {
    let mut n = 0;
    let mut put = |s: usize| {
        slot[n] = s;
        n += 1;
    };
    put(CH_L);
    put(CH_R);
    put(CH_C);
    if ch_mode == 12 || ch_mode == 14 {
        put(CH_LFE);
    }
    put(CH_LS);
    put(CH_RS);
    if back4 != 0 {
        put(CH_LB);
        put(CH_RB);
    }
    if top == 1 || top == 3 {
        put(CH_X1);
        put(CH_X2);
    }
    if top == 2 || top == 3 {
        put(CH_TBL);
        put(CH_TBR);
    }
    n
}

/// the element's output channels (slots, in output order) -> count
fn element_slots(element: i32, ch_mode: i32, slot: &mut [usize]) -> usize {
    const S51: [usize; 6] = [CH_L, CH_R, CH_C, CH_LFE, CH_LS, CH_RS];
    const S50: [usize; 5] = [CH_L, CH_R, CH_C, CH_LS, CH_RS];
    const S71: [usize; 8] = [CH_L, CH_R, CH_C, CH_LFE, CH_LS, CH_RS, CH_X1, CH_X2];
    const S70: [usize; 7] = [CH_L, CH_R, CH_C, CH_LS, CH_RS, CH_X1, CH_X2];
    let src: &[usize] = match element {
        ELEMENT_PAIR => &S51[..2],
        ELEMENT_MONO => &S51[2..3],
        ELEMENT_3_0 => &S51[..3],
        ELEMENT_5_0 => &S50,
        ELEMENT_7X => {
            if ch_mode % 2 == 0 {
                &S71
            } else {
                &S70
            }
        }
        ELEMENT_ICE => return ice_slots(ch_mode, 1, 3, slot),
        _ => &S51,
    };
    slot[..src.len()].copy_from_slice(src);
    src.len()
}

/// a layout's channels as decoder slots, by name
fn lay_slots(lay: i32, slot: &mut [usize]) -> usize {
    let ids = render::layout_ids(lay);
    let n = render::layout_channels(lay);
    for i in 0..n {
        slot[i] = match ids[i] {
            RN_L => CH_L,
            RN_R => CH_R,
            RN_C => CH_C,
            RN_LFE => CH_LFE,
            RN_LS => CH_LS,
            RN_RS => CH_RS,
            RN_LB => CH_LB,
            RN_RB => CH_RB,
            RN_TBL => CH_TBL,
            RN_TBR => CH_TBR,
            RN_TFR | RN_TSR | RN_RW => CH_X2,
            _ => CH_X1,
        };
    }
    n
}

fn element_of_cm(cm: i64, version: i32) -> i32 {
    match cm {
        0 => return ELEMENT_MONO,
        1 => return ELEMENT_PAIR,
        2 => return ELEMENT_3_0,
        3 => return ELEMENT_5_0,
        4 => return ELEMENT_5X,
        _ => {}
    }
    if (5..=10).contains(&cm) {
        return if version == 2 {
            ELEMENT_PAIR
        } else {
            ELEMENT_7X
        };
    }
    if (11..=14).contains(&cm) {
        return ELEMENT_ICE;
    }
    ELEMENT_AUTO
}

/// companding_control, per channel (stream.py)
fn set_comp(f: &mut AspxFrame, g: usize, e: &Element, acpl1: i32) {
    for ch in 0..2 {
        let cd = &mut f.g.c[ch];
        let mut i = if g == 0 {
            if ch == 0 || acpl1 == ACPL1_PAIR { 0 } else { 1 }
        } else if g == 1 {
            3 + ch as i32
        } else {
            e.comp_c
        };
        if e.comp_var {
            i = if g == 0 {
                ch as i32
            } else if g == 1 {
                2 + ch as i32
            } else {
                e.comp_c
            };
        }
        cd.comp_set = 1;
        cd.comp_sync = e.comp_sync as i32;
        cd.comp_avg = e.comp_avg;
        cd.comp_on = if e.comp_sync {
            e.comp_on[0]
        } else if i < e.comp_n {
            e.comp_on[i as usize]
        } else {
            0
        };
    }
}

/// every pair group of a record: A-SPX, A-CPL and 1ch A-CPL kinds
fn af_kinds(r: &mut RecInfo, kind: i32) {
    for p in 0..NPAIR {
        r.af[p].kind = kind;
        r.af[p].acpl.kind = kind;
        r.af[p].acpl1_kind = kind;
    }
}

/// the channels of the mask the element does not code: one silent long block
fn silent_mask(e: &Element, mask: u32) -> u32 {
    let mut m = 0;
    if e.acpl1 == ACPL1_PAIR && e.r_silent {
        m = 1 << CH_R;
    } else if e.acpl1 == ACPL1_5X && e.n_side == 0 {
        m = (1 << CH_LS) | (1 << CH_RS);
    }
    m & mask
}

/// the tracks to dequantise
fn need_mask(e: &Element, mask: u32) -> u32 {
    let mut m = mask;
    for i in 0..e.n_steps {
        let mut km = 0u32;
        for j in 0..e.steps[i].nk as usize {
            km |= 1 << e.steps[i].key[j];
        }
        if km & mask != 0 {
            m |= km;
        }
    }
    for i in 0..e.n_side {
        let km = (1u32 << e.side[i].ka) | (1u32 << e.side[i].kb);
        if km & m != 0 {
            m |= km;
        }
    }
    m
}

/// substream idx of a frame (its bytes; None when outside the table)
fn sub_bytes<'a>(t: &Toc, data: &'a [u8], idx: i64) -> Option<&'a [u8]> {
    if idx < 0 || idx >= t.n_sizes as i64 || idx as usize >= toc::MAX_SIZES {
        return None;
    }
    let len = data.len();
    let mut o = t.toc_bytes.wrapping_add(t.payload_base as usize);
    for i in 0..idx as usize {
        o = o.wrapping_add(t.sizes[i] as usize);
    }
    if o > len {
        o = len;
    }
    let sl = (t.sizes[idx as usize] as usize).min(len - o);
    Some(&data[o..o + sl])
}

fn np_frame_stats(x: &[f64], sq: &mut [f64]) -> (f64, f64) {
    let n = x.len();
    let mut m = 0.0f64;
    let mut nan = false;
    for i in 0..n {
        let a = x[i].abs();
        sq[i] = x[i] * x[i];
        if a.is_nan() {
            nan = true;
        } else if a > m {
            m = a;
        }
    }
    let rms = (np_sum(&sq[..n]) / n as f64).sqrt();
    (rms, if nan { f64::NAN } else { m })
}

fn mix_db(x: f64) -> f64 {
    if x.is_infinite() && x < 0.0 {
        0.0
    } else {
        10f64.powf(x / 20.0)
    }
}

/// mix.pan_gains over the element's loudspeakers (slot mask)
fn pan_gains(angle: f64, mask: u32, g: &mut [f64; NOUT]) {
    const SL: [usize; 5] = [CH_LS, CH_L, CH_C, CH_R, CH_RS];
    const AZ: [f64; 5] = [-110.0, -30.0, 0.0, 30.0, 110.0];
    let mut sp = [0usize; 6];
    let mut az = [0.0f64; 6];
    let mut n = 0;
    g.iter_mut().for_each(|v| *v = 0.0);
    for i in 0..5 {
        if mask & (1 << SL[i]) != 0 {
            sp[n] = SL[i];
            az[n] = AZ[i];
            n += 1;
        }
    }
    if n == 0 {
        return;
    }
    if n == 1 {
        g[sp[0]] = 1.0;
        return;
    }
    let a = (angle + 180.0) % 360.0 - 180.0;
    sp[n] = sp[0];
    az[n] = az[0] + 360.0;
    for i in 0..n {
        let x = if a >= az[i] { a } else { a + 360.0 };
        if az[i] <= x && x <= az[i + 1] {
            let t = if az[i + 1] > az[i] {
                (x - az[i]) / (az[i + 1] - az[i])
            } else {
                0.0
            };
            g[sp[i]] = 1.0 - t;
            g[sp[i + 1]] += t;
            return;
        }
    }
    g[sp[0]] = 1.0;
}

/// two different rows of a Vec<Vec<f64>>, both mutable
fn two_mut<T>(v: &mut [T], a: usize, b: usize) -> (&mut T, &mut T) {
    assert!(a != b);
    if a < b {
        let (x, y) = v.split_at_mut(b);
        (&mut x[a], &mut y[0])
    } else {
        let (x, y) = v.split_at_mut(a);
        (&mut y[0], &mut x[b])
    }
}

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

fn huff(b: &crate::tables::Book) -> Huff {
    Huff::build(b).expect("AC-4 table")
}

impl Decoder {
    /// A decoder, or None for a bad config.
    pub fn new(cfg: &Config) -> Option<Decoder> {
        let mut c = cfg.clone();
        if c.channels < 0 || c.channels > NOUT as i32 {
            return None;
        }
        if c.element < ELEMENT_AUTO || c.element > ELEMENT_AJOC {
            return None;
        }
        if c.ch_mode != 0 && (c.ch_mode < 5 || c.ch_mode > 14) {
            return None;
        }
        if c.layout < 0 || c.layout > LAYOUT_7_1_4 || c.stereo_dmx < 0 || c.stereo_dmx > 3 {
            return None;
        }
        if c.element != ELEMENT_AUTO && c.element != ELEMENT_AJOC && c.channels != 0 {
            let mut slot = [0usize; NOUT];
            let cm = if c.ch_mode != 0 { c.ch_mode } else { 12 };
            let n = if c.element == ELEMENT_ICE {
                if c.present & 16 != 0 {
                    ice_slots(cm, c.present & 1, (c.present >> 2) & 3, &mut slot)
                } else {
                    ice_slots(cm, 1, 3, &mut slot)
                }
            } else {
                element_slots(
                    c.element,
                    if c.ch_mode != 0 { c.ch_mode } else { 6 },
                    &mut slot,
                )
            } as i32;
            if c.channels != n && !(c.channels == 2 && n > 2 && c.element != ELEMENT_MONO) {
                return None;
            }
        }
        if c.lookahead == 0 {
            c.lookahead = DEFAULT_LOOKAHEAD;
        }
        if c.lookahead < MIN_LOOKAHEAD || c.lookahead > 100000 {
            return None;
        }
        let n_la = c.lookahead;
        let g = if n_la - 2 < G_WARM as i32 {
            n_la - 2
        } else {
            G_WARM as i32
        };
        let l = n_la - 2 - g;
        let rec_cap = (l + 2) as usize;
        let ring_cap = (g + 3) as usize;
        let mut d = Decoder {
            cfg: c.clone(),
            n_la,
            l,
            g,
            element: 0,
            n_ch: 0,
            ch_mode: 0,
            ice_back4: 0,
            ice_top: 0,
            ice_known: false,
            ajoc_info: TocSub::default(),
            ajoc_known: false,
            obj: ObjState::default(),
            obj_bak: ObjState::default(),
            ajoc_huff: AC4T_AJOC_BOOKS.iter().map(huff).collect(),
            ajf: Vec::new(),
            ajoc_full: false,
            ajx: None,
            ajout: vec![vec![0.0; FRAME]; NOUT],
            ajin_r: vec![vec![[0.0; 64]; MAX_NTS]; AJOC_ND],
            ajin_i: vec![vec![[0.0; 64]; MAX_NTS]; AJOC_ND],
            or_init: false,
            or_n: 0,
            or_k: 0,
            lc_has: [false; LC_N],
            lc: [0.0; LC_N],
            is_dmx: false,
            or_cur: vec![0.0; NOUT * NOUT],
            or_start: vec![0.0; NOUT * NOUT],
            or_tgt: vec![0.0; NOUT * NOUT],
            out_ch: [0; NOUT],
            n_lay: 0,
            rmat: vec![0.0; NOUT * NOUT],
            cdmx_held: Cdmx::default(),
            el_mask: 0,
            pair_ch: [[0; 2]; NPAIR],
            rate_known: false,
            fs: -1,
            fri: -1,
            fl: DEFAULT_FRAME as i32,
            nats: DEFAULT_FRAME as i32 / 128,
            rs_fixed: false,
            rs_up: 0,
            rs_down: 0,
            out_rate: 0,
            drc_hcb: huff(&AC4T_MISC_BOOKS[0]),
            de_hcb: [
                huff(&AC4T_MISC_BOOKS[1]),
                huff(&AC4T_MISC_BOOKS[2]),
                huff(&AC4T_MISC_BOOKS[3]),
                huff(&AC4T_MISC_BOOKS[4]),
            ],
            de_state: DeState::default(),
            drc_state: DrcConfig::default(),
            lev: None,
            books: Books::new(DEFAULT_FRAME as i32),
            abk: AspxBooks::new(),
            fbt: FbTables::new(),
            rsf: Some(RsFilter::new()),
            qmf: QmfTables::new(),
            el: Box::new(Element::default()),
            spec: vec![vec![0.0; FRAME]; NCH],
            spec_n: [0; NCH],
            tmp: vec![0.0; 4 * FRAME],
            acpl3: false,
            acpl1: 0,
            have_shape: false,
            shape: TocShape::default(),
            mode: -1,
            seq_prev: -1,
            relearn: Relearn::default(),
            has_cfg: false,
            acfg: AspxCfg::default(),
            tab: AspxTab::default(),
            has_pcfg: false,
            pcfg: AcplCfg::default(),
            fstate: AspxState::default(),
            aq: AcplQState::default(),
            aq1: [Acpl1Q::default(); 4],
            has_pcfg1: false,
            pcfg1: Acpl1Cfg::default(),
            pend: Vec::new(),
            late_done: false,
            raw: Vec::new(),
            raw_null: false,
            has_raw: false,
            n_in: 0,
            n_parsed: 0,
            recs: (0..rec_cap)
                .map(|_| Rec {
                    i: RecInfo::default(),
                    win: vec![0.0; NCH * FRAME],
                })
                .collect(),
            rec_cap,
            rec_first: 0,
            rec_n: 0,
            fb: (0..NCH).map(|_| FbState::default()).collect(),
            n_synth: 0,
            core: vec![vec![0.0; FRAME]; NCH],
            core_prev: vec![vec![0.0; FRAME]; NCH],
            core_tail: vec![vec![0.0; HF_DELAY]; NCH],
            prev_info: RecInfo::default(),
            pair: (0..NPAIR)
                .map(|_| AspxPair::new(DEFAULT_FRAME as i32))
                .collect(),
            pair_active: [false; NPAIR],
            syn_tab: [AspxTab::default(); NPAIR],
            has_syn_tab: [false; NPAIR],
            pair_start: [0; NPAIR],
            path_on: [false; NPAIR],
            finished: false,
            hf: (0..NPAIR)
                .map(|_| [vec![0.0; FRAME], vec![0.0; FRAME]])
                .collect(),
            reorder: vec![vec![0.0; FRAME]; NOUT],
            dcore: (0..NPAIR)
                .map(|_| [vec![0.0; FRAME], vec![0.0; FRAME]])
                .collect(),
            ring: (0..ring_cap).map(|_| OutF::new()).collect(),
            ring_cap,
            ring_n: 0,
            ring_first: 0,
            guard: Guard::default(),
            rs: (0..NOUT).map(|_| RsState::default()).collect(),
            cur: OutF::new(),
            flushing: false,
            st: Stats::default(),
            sus0: false,
            v0: false,
            mix_decided: false,
            mix_n: 0,
            mix_version: 0,
            objmix: false,
            lay_slot: [0; NOUT],
            mix_gprev: vec![vec![[0.0; NOUT]; NOUT]; MIX_MAX],
            mix_gn: [0; MIX_MAX],
            mix_ghas: [false; MIX_MAX],
            kid: Vec::new(),
            kid_out: Vec::new(),
            kid_have: Vec::new(),
            mix_type: [0; MIX_MAX],
            mix_sg: [0; MIX_MAX],
            mix_n_sg: 0,
            mix_sgdb: [0.0; MAX_SG],
            mix_has_assoc: false,
            mix_has_sc: [false; 4],
            mix_sc: [0.0; 4],
            reasons: [0; e::COUNT as usize],
        };
        if c.element != ELEMENT_AUTO {
            d.set_element(c.element);
        } else {
            d.n_ch = if c.channels != 0 {
                c.channels as usize
            } else {
                2
            };
        }
        if d.element == 0 {
            d.n_lay = if c.layout != 0 {
                render::layout_channels(c.layout)
            } else {
                d.n_ch
            };
        }
        d.stream_reset();
        Some(d)
    }

    /// The channels the decoder gives out (0 while the element is not known).
    pub fn channels(&self) -> usize {
        if self.element != 0 { self.n_lay } else { 0 }
    }

    /// The decoder's delay in frames (the lookahead).
    pub fn delay(&self) -> i32 {
        self.n_la
    }

    /// The resolved element (ELEMENT_*), 0 while not known.
    pub fn element(&self) -> i32 {
        self.element
    }

    pub fn stats(&self) -> Stats {
        let mut s = self.st.clone();
        s.element = self.element;
        s.acpl3 = self.acpl3;
        s.frame_len = if self.rate_known { self.fl } else { 0 };
        s.out_rate = if self.rate_known {
            if self.fs == 0 { 44100 } else { 48000 }
        } else {
            0
        };
        s.aspx = (self.path_on[0] || self.path_on[1] || self.path_on[2]) && self.has_cfg;
        s
    }

    /// The reasons counted so far, in code order: (name, count).
    pub fn reasons(&self) -> Vec<(&'static str, i64)> {
        (1..e::COUNT)
            .filter(|&c| self.reasons[c as usize] != 0)
            .map(|c| (reason_name(c), self.reasons[c as usize]))
            .collect()
    }

    /// the render ids of the decoded output channels
    fn render_ids(&self, ids: &mut [i32]) {
        for k in 0..self.n_ch {
            let sl = self.out_ch[k];
            ids[k] = match sl {
                CH_L => RN_L,
                CH_R => RN_R,
                CH_C => RN_C,
                CH_LFE => RN_LFE,
                CH_LS => RN_LS,
                CH_RS => RN_RS,
                CH_LB => RN_LB,
                CH_RB => RN_RB,
                CH_TBL => RN_TBL,
                CH_TBR => RN_TBR,
                CH_X1 | CH_X2 => {
                    let r = sl == CH_X2;
                    if self.element == ELEMENT_ICE
                        || (self.element == ELEMENT_7X && self.ch_mode >= 9)
                    {
                        if r { RN_TFR } else { RN_TFL }
                    } else if self.element == ELEMENT_7X && self.ch_mode >= 7 {
                        if r { RN_RW } else { RN_LW }
                    } else if r {
                        RN_RB
                    } else {
                        RN_LB
                    }
                }
                _ => -1,
            };
        }
    }

    fn ajoc_layout(&self) -> i32 {
        if self.cfg.layout != 0 {
            return self.cfg.layout;
        }
        if self.cfg.channels == 2 {
            LAYOUT_2_0
        } else {
            LAYOUT_5_1
        }
    }

    /// decoder.ObjectRenderer._matrix: the downmix objects (states st, or None) to the layout -> m (n_lay x n_ch)
    fn obj_matrix(&self, st: Option<&[Obj]>, m: &mut [f64]) {
        let ai = &self.ajoc_info;
        let lay = self.ajoc_layout();
        let lfe = ai.lfe as usize;
        let mut ids = [0i32; NOUT];
        let mut pos = [0usize; AJOC_ND];
        let mut slot_obj = [0i32; NOUT];
        let mut ty = [0i8; NOUT];
        let mut ss = [Obj::zeroed(); NOUT];
        let n = self.n_ch;
        self.render_ids(&mut ids);
        if self.ajoc_known && ai.kind == 2 {
            let mut nl = 0;
            for q in 0..ai.n_types.max(0) as usize {
                if ai.types[q] as i32 == RN_LFE {
                    slot_obj[nl] = q as i32;
                    nl += 1;
                }
            }
            for q in 0..ai.n_types.max(0) as usize {
                if ai.types[q] as i32 != RN_LFE {
                    slot_obj[nl] = q as i32;
                    nl += 1;
                }
            }
            for j in 0..n {
                let k = if j < nl { slot_obj[j] } else { -1 };
                ty[j] = if k >= 0 {
                    ai.types[k as usize]
                } else {
                    OBJ_DYN
                };
                match st {
                    Some(st) if k >= 0 => ss[j] = st[k as usize],
                    _ => ss[j] = Obj::default(),
                }
            }
            obj_matrix_ex(
                &ty[..n],
                st.map(|_| &ss[..n]),
                lay,
                bed_of(ai.obj_bed),
                ai.isf_cfg,
                m,
            );
            return;
        }
        if !self.ajoc_known || ai.static_dmx != 0 {
            render::render_matrix(&ids[..n], lay, None, m);
            return;
        }
        for j in 0..n {
            slot_obj[j] = j as i32;
        }
        ajoc_input_order(n - lfe, &mut pos);
        for j in 0..n - lfe {
            slot_obj[pos[j] + lfe] = (j + lfe) as i32;
        }
        for j in 0..n {
            let k = slot_obj[j] as usize;
            ty[j] = if lfe != 0 {
                if k == 0 {
                    RN_LFE as i8
                } else {
                    ai.dmx_type[k - 1]
                }
            } else {
                ai.dmx_type[k]
            };
            if let Some(st) = st {
                ss[j] = st[k];
            }
        }
        obj_matrix(&ty[..n], st.map(|_| &ss[..n]), lay, m);
    }

    /// objrender.SampleRamp.event
    fn or_event(&mut self, st: Option<&[Obj]>, n: i32) {
        let nm = self.n_lay * self.n_ch;
        let mut tgt = std::mem::take(&mut self.or_tgt);
        self.obj_matrix(st, &mut tgt);
        self.or_tgt = tgt;
        if !self.or_init || n <= 0 {
            self.or_cur[..nm].copy_from_slice(&self.or_tgt[..nm]);
            self.or_n = 0;
            self.or_k = 0;
            self.or_init = true;
            return;
        }
        for i in 0..nm {
            self.or_start[i] = self.or_cur[i];
        }
        self.or_n = n;
        self.or_k = 0;
    }

    /// objrender.SampleRamp.apply on samples [i0, i1) of pcm into tmp
    fn or_apply(&mut self, pcm: &[Vec<f64>], i0: usize, i1: usize, tmp: &mut [Vec<f64>]) {
        let no = self.n_lay;
        let nc = self.n_ch;
        let nm = no * nc;
        let mut i = i0;
        let mut m = [0.0f64; NOUT * NOUT];
        while i < i1 {
            if self.or_k < self.or_n {
                let mm = if ((i1 - i) as i32) < self.or_n - self.or_k {
                    (i1 - i) as i32
                } else {
                    self.or_n - self.or_k
                };
                for j in 0..mm as usize {
                    let t = self.or_k as f64 / self.or_n as f64;
                    for q in 0..nm {
                        m[q] = self.or_start[q] + (self.or_tgt[q] - self.or_start[q]) * t;
                    }
                    for c in 0..no {
                        let mut acc = 0.0;
                        for k in 0..nc {
                            acc += m[c * nc + k] * pcm[k][i + j];
                        }
                        tmp[c][i + j] = acc;
                    }
                    self.or_k += 1;
                }
                if self.or_k >= self.or_n {
                    self.or_cur[..nm].copy_from_slice(&self.or_tgt[..nm]);
                } else {
                    let t = self.or_k as f64 / self.or_n as f64;
                    for q in 0..nm {
                        self.or_cur[q] = self.or_start[q] + (self.or_tgt[q] - self.or_start[q]) * t;
                    }
                }
                i += mm as usize;
            } else {
                for c in 0..no {
                    for j in i..i1 {
                        let mut acc = 0.0;
                        for k in 0..nc {
                            acc += pcm[k][j] * self.or_cur[c * nc + k];
                        }
                        tmp[c][j] = acc;
                    }
                }
                break;
            }
        }
    }

    /// decoder.ObjectRenderer.process for one frame (core decoding): self.cur -> tmp
    fn obj_render_frame(&mut self, o: &OutF, tmp: &mut [Vec<f64>]) {
        let n = o.n;
        let mut pos = 0usize;
        let mut ord = [0usize; OAMD_NB];
        if !self.or_init {
            self.or_event(None, 0);
        }
        if o.has_obj && self.ajoc_known && self.ajoc_info.static_dmx == 0 {
            let mut sm = [0usize; OAMD_NB];
            let ne = o.n_dev.max(0) as usize;
            for k in 0..ne {
                let s = o.dev[k][0].max(0) as usize;
                sm[k] = s.min(n);
                ord[k] = k;
            }
            for k in 1..ne {
                let mut i = k;
                while i > 0 && sm[ord[i - 1]] > sm[ord[i]] {
                    ord.swap(i, i - 1);
                    i -= 1;
                }
            }
            for k in 0..ne {
                let at = sm[ord[k]];
                if at > pos {
                    self.or_apply(&o.pcm, pos, at, tmp);
                    pos = at;
                }
                self.or_event(Some(&o.dblk[ord[k]]), o.dev[ord[k]][1]);
            }
        }
        if n > pos {
            self.or_apply(&o.pcm, pos, n, tmp);
        }
    }

    fn render_update(&mut self) {
        let mut ids = [0i32; NOUT];
        if self.element == ELEMENT_AJOC || self.cfg.layout == 0 {
            return;
        }
        self.render_ids(&mut ids);
        let n = self.n_ch;
        render::render_matrix_dmx(
            &ids[..n],
            self.cfg.layout,
            if self.cdmx_held.present {
                Some(&self.cdmx_held)
            } else {
                None
            },
            self.cfg.stereo_dmx,
            &mut self.rmat,
        );
        let lo = render::layout_ids(self.cfg.layout);
        let nl = render::layout_channels(self.cfg.layout);
        self.is_dmx = false;
        for k in 0..n {
            let mut hit = ids[k] == RN_LFE;
            let mut j = 0;
            while j < nl && !hit {
                hit = lo[j] == ids[k];
                j += 1;
            }
            if !hit {
                self.is_dmx = true;
            }
        }
    }

    fn set_element(&mut self, element: i32) {
        let mut slot = [0usize; NOUT];
        let mut n: usize;
        self.element = element;
        if element == ELEMENT_7X && self.ch_mode == 0 {
            self.ch_mode = if self.cfg.ch_mode != 0 {
                self.cfg.ch_mode
            } else {
                6
            };
        }
        if element == ELEMENT_ICE && self.ch_mode == 0 {
            self.ch_mode = if self.cfg.ch_mode != 0 {
                self.cfg.ch_mode
            } else {
                12
            };
        }
        if element == ELEMENT_AJOC {
            const SL: [&[usize]; 8] = [
                &[],
                &[CH_C],
                &[CH_L, CH_R],
                &[CH_L, CH_R, CH_C],
                &[CH_L, CH_R, CH_LS, CH_RS],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_C],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_X1, CH_X2],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_X1, CH_X2, CH_C],
            ];
            let ai = self.ajoc_info;
            let nd = if self.ajoc_known { ai.n_dmx } else { 5 };
            n = 0;
            let mut put = |s: usize, n: &mut usize| {
                slot[*n] = s;
                *n += 1;
            };
            if self.ajoc_known && ai.kind == 2 {
                const OB: [&[usize]; 6] = [
                    &[],
                    &[CH_C],
                    &[CH_L, CH_R],
                    &[CH_L, CH_R, CH_C],
                    &[],
                    &[CH_L, CH_R, CH_C, CH_LS, CH_RS],
                ];
                if ai.lfe != 0 {
                    put(CH_LFE, &mut n);
                }
                if ai.n_objects >= 0 && ai.n_objects < 6 {
                    for &s in OB[ai.n_objects as usize] {
                        put(s, &mut n);
                    }
                }
            } else if !self.ajoc_known || ai.static_dmx != 0 {
                put(CH_L, &mut n);
                put(CH_R, &mut n);
                put(CH_C, &mut n);
                if !self.ajoc_known || ai.lfe != 0 {
                    put(CH_LFE, &mut n);
                }
                put(CH_LS, &mut n);
                put(CH_RS, &mut n);
            } else {
                if ai.lfe != 0 {
                    put(CH_LFE, &mut n);
                }
                let row = SL[if nd < 8 { nd.max(0) as usize } else { 7 }];
                let mut i = 0;
                while (i as i32) < nd && i < 7 {
                    put(row[i], &mut n);
                    i += 1;
                }
            }
            self.el_mask = 0;
            for i in 0..n {
                self.el_mask |= 1 << slot[i];
            }
        } else if element == ELEMENT_ICE {
            let pr = self.cfg.present;
            if pr & 16 != 0 {
                self.ice_back4 = pr & 1;
                self.ice_top = (pr >> 2) & 3;
            } else if !self.ice_known {
                self.ice_back4 = 1;
                self.ice_top = 3;
            }
            n = ice_slots(self.ch_mode, self.ice_back4, self.ice_top, &mut slot);
            self.el_mask = (1 << CH_L)
                | (1 << CH_R)
                | (1 << CH_C)
                | (1 << CH_LS)
                | (1 << CH_RS)
                | (1 << CH_X1)
                | (1 << CH_X2);
            if self.ch_mode == 12 || self.ch_mode == 14 {
                self.el_mask |= 1 << CH_LFE;
            }
        } else {
            n = element_slots(element, self.ch_mode, &mut slot);
            self.el_mask = 0;
            for i in 0..n {
                self.el_mask |= 1 << slot[i];
            }
        }
        if self.cfg.channels == 2 && n > 2 && (self.el_mask & 3) == 3 && element != ELEMENT_AJOC {
            n = 2;
            slot[0] = CH_L;
            slot[1] = CH_R;
        }
        self.n_ch = n;
        for i in 0..NOUT {
            self.out_ch[i] = if i < n { slot[i] } else { i };
        }
        self.n_lay = if self.cfg.layout != 0 {
            render::layout_channels(self.cfg.layout)
        } else {
            n
        };
        if element == ELEMENT_AJOC {
            self.n_lay = render::layout_channels(self.ajoc_layout());
        }
        self.ajoc_full = false;
        if element == ELEMENT_AJOC
            && self.ajoc_known
            && !self.cfg.ajoc_core
            && self.ajoc_info.kind == 1
        {
            self.ajoc_full = true;
            if self.ajx.is_none() {
                self.ajx = Some(Box::new(AjocFull::new(&self.ajoc_info, self.ajoc_layout())));
            }
            self.n_ch = self.n_lay;
            let lay = self.ajoc_layout();
            lay_slots(lay, &mut self.out_ch);
        }
        if element == ELEMENT_AJOC && self.ajf.is_empty() {
            self.ajf = (0..self.rec_cap + 2)
                .map(|_| AjocFrame::default())
                .collect();
        }
        self.render_update();
        self.pair_ch = [[CH_L, CH_R], [CH_LS, CH_RS], [CH_C, CH_C], [CH_X1, CH_X2]];
        if element == ELEMENT_7X && (self.ch_mode == 7 || self.ch_mode == 8) {
            self.pair_ch[1] = [CH_X1, CH_X2];
            self.pair_ch[3] = [CH_LS, CH_RS];
        }
        let rf = ref_peak(element);
        self.guard.floor = G_FLOOR_FRAC * rf;
        self.guard.init = G_INIT_FRAC * rf;
    }

    /// adopt the stream's rate: frame length, num_aspx_timeslots, the filterbank and the pairs' time grid
    fn set_rate(&mut self, fs: i32, fri: i32) {
        let fl = frame_len_base(fs, fri);
        self.rate_known = true;
        self.fs = fs;
        self.fri = fri;
        self.books.fl = fl;
        self.nats = if fl >= 1536 { fl / 128 } else { fl / 64 };
        if fl != self.fl {
            self.fl = fl;
            for k in 0..NCH {
                self.fb[k].clear();
                self.fb[k].n_full = fl;
            }
            for k in 0..NPAIR {
                self.pair[k].init(fl);
                self.pair_active[k] = false;
            }
            if let Some(x) = self.ajx.as_mut() {
                x.reset();
            }
            // frames concealed before the rate was known and not synthesised yet take the stream's frame length
            for j in self.rec_first..self.rec_first + self.rec_n as i64 {
                let r = &mut self.recs[(j % self.rec_cap as i64) as usize];
                if r.i.code != 0 {
                    for k in 0..NCH {
                        r.i.nwin[k] = 1;
                        r.i.wlen[k][0] = fl;
                        r.win[k * FRAME..(k + 1) * FRAME]
                            .iter_mut()
                            .for_each(|v| *v = 0.0);
                    }
                }
            }
        }
    }

    /// which channels a frame synthesises
    fn chan_mask(&self, acpl3: bool) -> u32 {
        if self.element == ELEMENT_AJOC {
            return self.el_mask;
        }
        if self.element == ELEMENT_PAIR || self.n_ch == 2 {
            return (1 << CH_L) | (1 << CH_R);
        }
        if acpl3 {
            return (1 << CH_L) | (1 << CH_R) | (1 << CH_LFE);
        }
        self.el_mask
    }

    /// everything that belongs to one stream (not the config or tables)
    fn stream_reset(&mut self) {
        self.pend.clear();
        self.rate_known = false;
        self.rs_fixed = false;
        self.cdmx_held = Cdmx::default();
        self.obj = ObjState::default();
        self.or_init = false;
        self.fs = -1;
        self.fri = -1;
        self.fl = DEFAULT_FRAME as i32;
        self.books.fl = DEFAULT_FRAME as i32;
        self.nats = DEFAULT_FRAME as i32 / 128;
        self.has_syn_tab = [false; NPAIR];
        self.acpl3 = false;
        self.acpl1 = 0;
        self.has_pcfg1 = false;
        self.aq1 = [Acpl1Q::default(); 4];
        self.have_shape = false;
        self.mode = -1;
        self.seq_prev = -1;
        self.relearn = Relearn::default();
        self.has_cfg = false;
        self.has_pcfg = false;
        self.fstate = AspxState::default();
        self.aq = AcplQState::default();
        self.late_done = false;
        self.has_raw = false;
        self.n_in = 0;
        self.n_parsed = 0;
        self.rec_first = 0;
        self.rec_n = 0;
        for f in self.fb.iter_mut() {
            f.clear();
            f.n_full = DEFAULT_FRAME as i32;
        }
        self.n_synth = 0;
        for k in 0..NCH {
            self.core_prev[k].iter_mut().for_each(|v| *v = 0.0);
            self.core_tail[k].iter_mut().for_each(|v| *v = 0.0);
        }
        for i in 0..NPAIR {
            self.pair[i].reset();
            self.pair_active[i] = false;
            self.path_on[i] = false;
            self.pair_start[i] = 0;
        }
        self.finished = false;
        self.ring_n = 0;
        self.ring_first = 0;
        let (fl, ini) = (self.guard.floor, self.guard.init);
        self.guard = Guard::default();
        self.guard.floor = fl;
        self.guard.init = ini;
        if self.element != 0 {
            self.set_element(self.element);
        }
        for r in self.rs.iter_mut() {
            *r = RsState::default();
        }
        self.flushing = false;
    }

    // ------------------------------------------------------------ records
    fn rec_slot(&self, index: i64) -> Option<usize> {
        let k = index - self.rec_first;
        if k < 0 || k >= self.rec_n as i64 {
            return None;
        }
        Some((index % self.rec_cap as i64) as usize)
    }

    fn rec_new(&mut self, index: i64) -> usize {
        let s = (index % self.rec_cap as i64) as usize;
        let r = &mut self.recs[s].i;
        *r = RecInfo::default();
        r.index = index;
        r.seq = -1;
        if self.rec_n == 0 {
            self.rec_first = index;
        }
        self.rec_n += 1;
        s
    }

    /// a concealed frame: one zero window per channel, A-SPX muted
    fn rec_conceal(&mut self, s: usize, code: u8) {
        let mask = self.chan_mask(self.acpl3);
        let fl = self.fl as usize;
        let r = &mut self.recs[s];
        r.i.code = code;
        r.i.mask = mask;
        for k in 0..NCH {
            r.i.nwin[k] = 1;
            r.i.wlen[k][0] = fl as i32;
            r.win[k * FRAME..k * FRAME + fl]
                .iter_mut()
                .for_each(|v| *v = 0.0);
        }
        af_kinds(&mut r.i, GRP_CONCEALED);
        r.i.has_obj = false;
        for k in 0..NPAIR {
            r.i.af[k].has_tab = false;
        }
        r.i.de.kind = DE_HOLD;
        r.i.seq_jump = false;
    }

    // ------------------------------------------------------------ late
    fn add_pending(&mut self, index: i64, sub: &[u8], ifr: bool) {
        if self.pend.len() >= MAX_PENDING {
            return;
        }
        let e = &self.el;
        self.pend.push(Pending {
            index,
            sub: sub.to_vec(),
            bits: e.bits_end,
            start: e.audio_start,
            size: e.audio_size,
            ifr,
            acpl3: e.acpl3,
            n_acpl1: e.n_acpl1,
            n_blocks: e.n_blocks,
            blk_grp: e.blk_grp,
            blk_two: e.blk_two,
        });
    }

    /// one frame of the late check: Some(true) closes, Some(false) not, None not judged
    fn late_one(&self, pd: &Pending, st: &mut AspxState) -> Option<bool> {
        let mut b = Bits::new(&pd.sub, e::ASPX_PARSE);
        b.p = pd.bits;
        let r: R<Option<bool>> = (|| {
            let mut g = AspxGrp::default();
            for i in 0..pd.n_blocks.max(0) as usize {
                aspx::aspx_data(
                    &mut b,
                    &self.abk,
                    &self.acfg,
                    self.nats,
                    pd.ifr,
                    pd.blk_two[i] != 0,
                    st,
                    pd.blk_grp[i] as usize,
                    &mut g,
                    None,
                )?;
            }
            if pd.acpl3 || pd.n_acpl1 != 0 {
                if if pd.acpl3 {
                    !self.has_pcfg
                } else {
                    !self.has_pcfg1
                } {
                    return Ok(None);
                }
                b.eof_code = e::ACPL_PARSE;
                if pd.acpl3 {
                    aspx::acpl_data_2ch(&mut b, &self.abk, &self.pcfg, None, None)?;
                }
                for _ in 0..pd.n_acpl1.max(0) {
                    aspx::acpl_data_1ch(&mut b, &self.abk, &self.pcfg1, None, None)?;
                }
            }
            let stop = pd.start + 8 * pd.size;
            Ok(Some(b.p <= stop && b.p + 7 >= stop))
        })();
        r.unwrap_or(Some(false))
    }

    /// Ac4Stream._late_closure, run when the first aspx_config is accepted
    fn late_closure(&mut self) {
        let pend = std::mem::take(&mut self.pend);
        let mut ver = vec![-1i8; pend.len()];
        let fresh = |x: &[i32; 4]| AspxState {
            xover: *x,
            ..Default::default()
        };
        let mut st = fresh(&self.fstate.xover);
        let (mut n_ver, mut n_ok) = (0i32, 0i32);
        for i in 0..pend.len() {
            ver[i] = -1;
            st.missing = false;
            let Some(ok) = self.late_one(&pend[i], &mut st) else {
                continue;
            };
            if !st.missing {
                ver[i] = ok as i8;
                n_ver += 1;
                n_ok += ok as i32;
            }
            if !ok {
                st = fresh(&self.fstate.xover);
            }
        }
        if n_ver != 0 && !((n_ok as f64) < LATE_MAJORITY * n_ver as f64) {
            for i in 0..pend.len() {
                if ver[i] != 0 {
                    continue;
                }
                let Some(s) = self.rec_slot(pend[i].index) else {
                    continue;
                };
                if self.recs[s].i.code != 0 {
                    continue;
                }
                let brk = self.recs[s].i.seq_jump;
                self.rec_conceal(s, e::AUDIO_LATE);
                self.recs[s].i.seq_jump = brk;
            }
        }
    }

    // ------------------------------------------------------------ parse
    /// Parse and check frame data into record s; nx = the next frame.
    fn parse_frame(&mut self, data: Option<&[u8]>, nx: Option<&[u8]>, has_next: bool, s: usize) {
        let fstate0 = self.fstate;
        let aq0 = self.aq;
        let aq10 = self.aq1;
        if self.element == ELEMENT_AJOC {
            self.obj_bak = self.obj.clone();
        }
        let mut pv = ParseVars {
            resume: -1,
            seq: -1,
        };
        let res = self.parse_body(data, nx, has_next, s, &mut pv);
        let Err(code) = res else { return };
        // fail
        self.fstate = fstate0;
        if self.element == ELEMENT_AJOC {
            std::mem::swap(&mut self.obj, &mut self.obj_bak);
        }
        self.aq = aq0;
        self.aq1 = aq10;
        let idx = self.recs[s].i.index;
        if self.pend.last().is_some_and(|p| p.index == idx) {
            self.pend.pop();
        }
        self.rec_conceal(s, code);
        let nxt = if has_next { peek_counter(nx) } else { -1 };
        if pv.resume >= 0 {
            self.seq_prev = pv.resume;
        } else if pv.seq >= 0 && nxt >= 0 && seq_continues(nxt, pv.seq) {
            self.seq_prev = pv.seq;
        } else if self.seq_prev >= 0 {
            self.seq_prev = seq_next(self.seq_prev);
        }
    }

    fn parse_body(
        &mut self,
        data: Option<&[u8]>,
        nx: Option<&[u8]>,
        has_next: bool,
        s: usize,
        pv: &mut ParseVars,
    ) -> Result<(), u8> {
        let mut changed: u8 = 0;
        let Some(data) = data.filter(|d| d.len() >= MIN_FRAME_BYTES && d.len() <= MAX_FRAME_BYTES)
        else {
            return Err(e::MP4_SIZE);
        };
        let len = data.len();
        let Some(t) = toc_try(Some(data)) else {
            return Err(e::TOC_PARSE);
        };
        self.recs[s].i.seq = t.sequence_counter;
        self.recs[s].i.iframe = t.b_iframe_global != 0;
        if frame_len_base(t.fs_index, t.frame_rate_index) == 0 || t.rate_multi != 0 {
            return Err(e::TOC_UNSUPPORTED);
        }
        if !self.rate_known {
            if has_next {
                match toc_try(nx) {
                    Some(tn)
                        if tn.fs_index == t.fs_index
                            && tn.frame_rate_index == t.frame_rate_index => {}
                    _ => return Err(e::TOC_RATE),
                }
            }
            self.set_rate(t.fs_index, t.frame_rate_index);
        } else if t.fs_index != self.fs || t.frame_rate_index != self.fri {
            return Err(e::TOC_RATE);
        }
        if t.sequence_counter > 1020 {
            return Err(e::TOC_SEQ_RANGE);
        }
        if t.n_sizes < (if t.bitstream_version >= 2 { 2 } else { 1 })
            || t.n_sizes as i64 != t.n_substreams
            || t.toc_bytes as f64 + t.payload_base as f64 + t.sizes_sum > len as f64
            || t.sizes_min < 1
        {
            return Err(e::TOC_SIZES);
        }
        let sh = shape_of(&t);
        if self.have_shape {
            if sh.bv != self.shape.bv {
                changed = e::TOC_VERSION;
            } else if sh.fs != self.shape.fs || sh.fri != self.shape.fri {
                changed = e::TOC_RATE;
            } else if !shape_eq_tail(&sh, &self.shape) {
                changed = e::TOC_SHAPE;
            }
        }
        let seq = t.sequence_counter;
        pv.seq = seq;
        let brk = !seq_continues(seq, self.seq_prev);
        if brk && seq != 0 && has_next {
            let nxt = peek_counter(nx);
            let prev = self.seq_prev;
            if nxt >= 0
                && !seq_continues(nxt, seq)
                && (seq_continues(nxt, prev) || nxt == seq_next(seq_next(prev)))
            {
                pv.resume = seq_prev_of(nxt);
                return Err(e::SEQ_OUTLIER);
            }
        }
        // the audio substream of the chosen presentation
        let Some(cs) = chosen_sub(&self.cfg, &t) else {
            return Err(e::TOC_PRESENTATION);
        };
        let mut o = t.toc_bytes.wrapping_add(t.payload_base as usize);
        for i in 0..cs.index.max(0) as usize {
            o = o.wrapping_add(t.sizes[i] as usize);
        }
        if o > len {
            o = len;
        }
        let sub_len = (t.sizes[cs.index as usize] as usize).min(len - o);
        let sub = &data[o..o + sub_len];
        let ifr = cs.ndot != 0;
        if self.element == ELEMENT_AJOC && !self.ajoc_known {
            if cs.kind != 1 && cs.kind != 2 {
                return Err(e::ELEMENT_PARSE);
            }
            self.ajoc_info = cs;
            self.ajoc_known = true;
            self.set_element(self.element);
        }
        if cs.sf_multiplier >= 0 {
            return Err(e::TOC_UNSUPPORTED);
        }
        let mut b = Bits::new(sub, e::ELEMENT_PARSE);
        {
            let el = &mut *self.el;
            let bk = &self.books;
            match self.element {
                ELEMENT_PAIR => asf::parse_pair(&mut b, bk, ifr, el, None)?,
                ELEMENT_MONO => asf::parse_mono(&mut b, bk, ifr, el, None)?,
                ELEMENT_3_0 => asf::parse_3_0(&mut b, bk, ifr, el, None)?,
                ELEMENT_5_0 => asf::parse_5x_lfe(&mut b, bk, ifr, false, el, None)?,
                ELEMENT_7X => asf::parse_7x(&mut b, bk, ifr, self.ch_mode, el)?,
                ELEMENT_ICE => asf::parse_ice(&mut b, bk, ifr, self.ch_mode, el)?,
                ELEMENT_AJOC => {
                    if !self.ajoc_known {
                        return Err(e::ELEMENT_PARSE);
                    }
                    let ai = &self.ajoc_info;
                    if ai.kind == 2 {
                        asf::parse_objs(&mut b, bk, ifr, ai.n_objects, ai.lfe != 0, el)?;
                    } else {
                        asf::parse_ajoc(
                            &mut b,
                            bk,
                            ifr,
                            ai.lfe != 0,
                            ai.static_dmx != 0,
                            ai.n_dmx,
                            ai.n_umx,
                            el,
                        )?;
                    }
                }
                _ => asf::parse_5x(&mut b, bk, ifr, el)?,
            }
        }
        if changed == 0 && self.mode >= 0 && self.el.mode != self.mode {
            changed = e::ELEMENT_MODE;
        }
        let mut tab_new = AspxTab::default();
        let cfg: Option<AspxCfg> = if self.el.has_aspx_cfg {
            match aspx::aspx_tables(&self.el.aspx_cfg, 0) {
                Some(tb) => tab_new = tb,
                None => return Err(e::ASPX_CONFIG),
            }
            Some(self.el.aspx_cfg)
        } else if self.has_cfg {
            Some(self.acfg)
        } else {
            None
        };
        let acpl3 = self.el.acpl3;
        let acpl1 = self.el.acpl1;
        let has_aspx = self.el.n_blocks > 0;
        let mut end = self.el.bits_end;
        let mut gtab = [AspxTab::default(); NPAIR];
        af_kinds(&mut self.recs[s].i, GRP_NONE);
        if let (Some(cfg), true) = (cfg.as_ref(), has_aspx) {
            let e_ = &*self.el;
            let pc = if e_.has_acpl_cfg {
                Some(e_.acpl_cfg)
            } else if self.has_pcfg {
                Some(self.pcfg)
            } else {
                None
            };
            let pc1 = if e_.has_acpl_cfg {
                Some(e_.acpl1_cfg)
            } else if self.has_pcfg1 {
                Some(self.pcfg1)
            } else {
                None
            };
            let r = &mut self.recs[s].i;
            b.p = e_.bits_end;
            b.eof_code = e::ASPX_PARSE;
            for i in 0..e_.n_blocks.max(0) as usize {
                let g = e_.blk_grp[i] as usize;
                aspx::aspx_data(
                    &mut b,
                    &self.abk,
                    cfg,
                    self.nats,
                    ifr,
                    e_.blk_two[i] != 0,
                    &mut self.fstate,
                    g,
                    &mut r.af[g].g,
                    Some(&mut gtab[g]),
                )?;
                if e_.blk_two[i] == 0 {
                    r.af[g].g.c[1] = r.af[g].g.c[0];
                }
                r.af[g].kind = GRP_DATA;
                if e_.comp_present {
                    set_comp(&mut r.af[g], g, e_, acpl1);
                }
            }
            end = b.p;
            if let (true, Some(pc)) = (acpl3, pc.as_ref()) {
                b.eof_code = e::ACPL_PARSE;
                aspx::acpl_data_2ch(
                    &mut b,
                    &self.abk,
                    pc,
                    Some(&mut self.aq),
                    Some(&mut r.af[0].acpl),
                )?;
                end = b.p;
            }
            if let (true, Some(pc1)) = (acpl1 != 0, pc1.as_ref()) {
                b.eof_code = e::ACPL_PARSE;
                for i in 0..e_.n_acpl1.max(0) as usize {
                    let pg = if acpl1 == ACPL1_ICE {
                        if i < 2 { 1 } else { 3 }
                    } else {
                        0
                    };
                    aspx::acpl_data_1ch(
                        &mut b,
                        &self.abk,
                        pc1,
                        Some(&mut self.aq1[i]),
                        Some(&mut r.af[pg].acpl1[i & 1]),
                    )?;
                    r.af[pg].acpl1_kind = GRP_DATA;
                }
                end = b.p;
            }
        }
        let mut complete = (cfg.is_some() || !has_aspx)
            && (!(acpl3 || acpl1 != 0)
                || self.el.has_acpl_cfg
                || if acpl3 { self.has_pcfg } else { self.has_pcfg1 });
        self.recs[s].i.has_obj = false;
        let ajf_cap = self.ajf.len();
        if self.el.tail == 2 {
            // the objects' metadata: the group's oamd_substream
            let pi = choose_pres(&self.cfg, &t);
            let ss = toc::audio_substreams(&t, pi, MIX_MAX);
            let k = self.cfg.substream.max(0) as usize;
            if k >= ss.len() || ajf_cap == 0 {
                return Err(e::ELEMENT_PARSE);
            }
            let g = &t.groups[ss[k].1 as usize];
            let oi = if g.has_oamd != 0 { g.oamd_index } else { -1 };
            if oi < 0 || oi >= t.n_sizes as i64 || oi as usize >= toc::MAX_SIZES {
                return Err(e::ELEMENT_PARSE);
            }
            let ob_d = sub_bytes(&t, data, oi).unwrap_or(&[]);
            let mut ob = Bits::new(ob_d, e::ELEMENT_PARSE);
            let slot = (self.recs[s].i.index % ajf_cap as i64) as usize;
            objs_tail(
                &mut ob,
                g,
                &ss[k].0,
                g.oamd_ndot != 0,
                t.pres[pi as usize].b_alternative != 0,
                &mut self.obj,
                &mut self.ajf[slot],
            )?;
            self.recs[s].i.has_obj = true;
        } else if self.el.tail != 0 && (cfg.is_some() || !has_aspx) {
            b.p = end;
            b.eof_code = e::ELEMENT_PARSE;
            if ajf_cap == 0 {
                return Err(e::INTERNAL);
            }
            let slot = (self.recs[s].i.index % ajf_cap as i64) as usize;
            ajoc_tail(
                &mut b,
                &self.ajoc_huff,
                &self.ajoc_info,
                ifr,
                &mut self.obj,
                &mut self.ajf[slot],
            )?;
            end = b.p;
            self.recs[s].i.has_obj = true;
        } else if self.el.tail == 1 {
            complete = false;
        }
        // audio_size closure
        {
            let e_ = &*self.el;
            let stop = e_.audio_start + 8 * e_.audio_size;
            if e_.audio_size > sub_len || stop > 8 * sub_len {
                return Err(e::AUDIO_OVERRUN);
            }
            if end > stop {
                return Err(e::AUDIO_CLOSURE);
            }
            if complete && stop - end > 7 {
                return Err(e::AUDIO_CLOSURE);
            }
        }
        if cfg.is_none() && has_aspx && self.el.tail == 0 {
            let idx = self.recs[s].i.index;
            self.add_pending(idx, sub, ifr);
        }
        // dequantise (with the level check)
        let mask = self.chan_mask(acpl3);
        self.recs[s].i.mask = mask;
        let silent = silent_mask(&self.el, mask);
        let need = need_mask(&self.el, mask) & !silent;
        for k in 0..NCH {
            if need & (1 << k) != 0 && self.el.has_ch[k] {
                self.spec_n[k] =
                    packed_spectrum(&self.el.fr[k], &self.el.ch[k], &mut self.spec[k])?;
            }
        }
        // spectral noise fill: one generator per frame, reset from sequence_counter
        {
            let mut rng = SnfRng::default();
            rng.reset(t.sequence_counter);
            let e_ = &*self.el;
            for i in 0..e_.n_order {
                let k = e_.order[i];
                if need & (1 << k) != 0 && e_.has_ch[k] {
                    noise_fill(
                        &e_.fr[k],
                        &e_.ch[k],
                        Some(&mut self.spec[k]),
                        self.spec_n[k] as i32,
                        &mut rng,
                    )?;
                } else {
                    noise_fill(&e_.fr[k], &e_.ch[k], None, 0, &mut rng)?;
                }
            }
        }
        if changed != 0 {
            let mut at_i = ifr;
            if ifr && changed != e::ELEMENT_MODE && has_next {
                at_i = match toc_try(nx) {
                    Some(tn) => shape_eq(&shape_of(&tn), &sh),
                    None => false,
                };
            }
            if !relearn_accept(&mut self.relearn, changed, &sh, self.el.mode, at_i) {
                return Err(changed);
            }
            self.shape = sh;
            self.have_shape = true;
        } else {
            self.relearn.valid = false;
            self.relearn.n = 0;
        }
        // ---- accepted: commit
        let mut first_cfg = false;
        if self.el.has_aspx_cfg {
            first_cfg = !self.has_cfg;
            self.acfg = self.el.aspx_cfg;
            self.tab = tab_new;
            self.has_cfg = true;
        }
        if self.el.has_acpl_cfg && acpl3 {
            self.pcfg = self.el.acpl_cfg;
            self.has_pcfg = true;
        }
        if self.el.has_acpl_cfg && acpl1 != 0 {
            self.pcfg1 = self.el.acpl1_cfg;
            self.has_pcfg1 = true;
        }
        if !self.have_shape {
            self.shape = sh;
            self.have_shape = true;
        }
        self.mode = self.el.mode;
        if acpl3 {
            self.acpl3 = true;
        }
        if acpl1 != 0 {
            self.acpl1 = acpl1;
        }
        for k in 0..NCH {
            if silent & (1 << k) != 0 {
                self.spec_n[k] = 0;
            }
        }
        // stereo processing, ungroup
        if acpl1 == ACPL1_PAIR {
            if (mask & 3) == 3 && silent & (1 << CH_R) == 0 {
                let mut nl = self.spec_n[CH_L];
                let nr = self.spec_n[CH_R];
                if nl != nr {
                    let nm = nl.max(nr);
                    self.spec[CH_L][nl..nm].iter_mut().for_each(|v| *v = 0.0);
                    self.spec[CH_R][nr..nm].iter_mut().for_each(|v| *v = 0.0);
                    self.spec_n[CH_L] = nm;
                    self.spec_n[CH_R] = nm;
                    nl = nm;
                }
                let (a, bb) = two_mut(&mut self.spec, CH_L, CH_R);
                unmix(a, bb, nl, &self.el.st[0], &self.el.fr[CH_L]);
            }
        } else {
            let e_ = &*self.el;
            for i in 0..e_.n_steps {
                let nk = e_.steps[i].nk as usize;
                let mut n = 0usize;
                let mut all = true;
                for j in 0..nk {
                    let k = e_.steps[i].key[j];
                    if need & (1 << k) == 0 {
                        all = false;
                    }
                    if self.spec_n[k] > n {
                        n = self.spec_n[k];
                    }
                }
                if !all {
                    continue;
                }
                for j in 0..nk {
                    let k = e_.steps[i].key[j];
                    let sn = self.spec_n[k];
                    self.spec[k][sn..n].iter_mut().for_each(|v| *v = 0.0);
                    self.spec_n[k] = n;
                }
                let mut tr: Vec<Vec<f64>> = (0..nk)
                    .map(|j| std::mem::take(&mut self.spec[e_.steps[i].key[j]]))
                    .collect();
                matrix(
                    &mut tr,
                    n,
                    e_.steps[i].kind,
                    e_.steps[i].matsel,
                    &e_.st[e_.steps[i].st0 as usize..],
                    &e_.fr[e_.steps[i].key[0]],
                );
                for (j, v) in tr.into_iter().enumerate() {
                    self.spec[e_.steps[i].key[j]] = v;
                }
            }
        }
        let fl = self.fl;
        {
            let r = &mut self.recs[s];
            let e_ = &*self.el;
            for k in 0..NCH {
                if (mask | need) & (1 << k) == 0 {
                    continue;
                }
                if silent & (1 << k) != 0 {
                    r.i.nwin[k] = 1;
                    r.i.wlen[k][0] = fl;
                    r.win[k * FRAME..k * FRAME + fl as usize]
                        .iter_mut()
                        .for_each(|v| *v = 0.0);
                    continue;
                }
                let fr = &e_.fr[k];
                ungroup(
                    &self.spec[k],
                    self.spec_n[k],
                    fr,
                    &mut r.win[k * FRAME..(k + 1) * FRAME],
                    &mut r.i.wlen[k],
                );
                r.i.nwin[k] = fr.num_windows;
                let sum: i32 = r.i.wlen[k][..fr.num_windows.max(0) as usize].iter().sum();
                if sum != fl {
                    return Err(e::INTERNAL);
                }
            }
            // ASPX_ACPL_1 in 5_X: each side track with its A / B track, per window
            for k in 0..e_.n_side {
                let (ka, kb) = (e_.side[k].ka, e_.side[k].kb);
                if need & (1 << ka) != 0 && need & (1 << kb) != 0 {
                    let lens = r.i.wlen[ka];
                    let nwin = r.i.nwin[ka] as usize;
                    let (wa, wb) = win_pair(&mut r.win, ka, kb);
                    unmix_windows(wa, wb, &lens, nwin, &e_.st[e_.side[k].st], &e_.fr[ka]);
                }
            }
            let cfg = cfg.as_ref();
            for k in 0..NPAIR {
                if r.i.af[k].kind == GRP_DATA {
                    let c = cfg.expect("A-SPX data without a configuration");
                    r.i.af[k].has_tab = true;
                    r.i.af[k].tab = gtab[k];
                    r.i.af[k].preflat = c.preflat;
                    r.i.af[k].interpolation = c.interpolation;
                }
            }
            if mask & (1 << CH_LS) == 0 {
                r.i.af[1].kind = GRP_NONE;
            }
            if mask & (1 << CH_C) == 0 {
                r.i.af[2].kind = GRP_NONE;
            }
        }
        // loudness / DRC metadata of the presentation substream
        self.read_meta(&t, data, sub, ifr, s);
        // dialogue enhancement data of the audio substream's metadata()
        self.recs[s].i.de.kind = DE_NONE;
        if self.cfg.de_level != 0.0 && !self.v0 && !self.sus0 && self.element != ELEMENT_AJOC {
            const CM: [i32; 8] = [4, 4, 1, 0, 2, 3, 6, 12];
            let cm = if self.element == ELEMENT_7X || self.element == ELEMENT_ICE {
                self.ch_mode
            } else {
                CM[self.element as usize]
            };
            let bks = [
                &self.de_hcb[0],
                &self.de_hcb[1],
                &self.de_hcb[2],
                &self.de_hcb[3],
            ];
            let pos = self.el.audio_start + 8 * self.el.audio_size;
            self.recs[s].i.de = de_metadata(sub, pos, cm, ifr, &mut self.de_state, &bks);
        }
        self.recs[s].i.code = 0;
        self.recs[s].i.seq_jump = brk;
        if brk {
            self.st.n_seq_jumps += 1;
        }
        self.seq_prev = seq;
        if first_cfg && !self.late_done {
            self.late_done = true;
            if !self.pend.is_empty() {
                self.late_closure();
            }
        }
        Ok(())
    }

    /// stream.py _pres_metadata / _v0_metadata into record s
    fn read_meta(&mut self, t: &Toc, data: &[u8], sub: &[u8], ifr: bool, s: usize) {
        let pi = choose_pres(&self.cfg, t);
        let cs = chosen_sub(&self.cfg, t);
        let pp = if pi >= 0 && (pi as usize) < t.n_pres() {
            Some(&t.pres[pi as usize])
        } else {
            None
        };
        self.recs[s].i.meta.valid = false;
        self.v0 = pp.is_some_and(|p| p.v0 != 0);
        self.sus0 = cs.is_some_and(|c| c.kind == 0 && c.sus_ver == 0);
        let (Some(pp), Some(cs)) = (pp, cs) else {
            return;
        };
        let fl = self.fl;
        if pp.v0 != 0 {
            const CM: [i32; 8] = [4, 4, 1, 0, 2, 3, 6, 12];
            let ss = toc::audio_substreams(t, pi, 8);
            let (mut as_, mut ds_) = (None::<usize>, None::<usize>);
            for (j, x) in ss.iter().enumerate() {
                let ty = toc::substream_type(t, pi, x.1);
                if ty == 2 && as_.is_none() {
                    as_ = Some(j);
                }
                if ty == 1 && ds_.is_none() {
                    ds_ = Some(j);
                }
            }
            // identity of substreams by their position in the TOC (the C compares pointers)
            let same = |a: Option<usize>, x: &TocSub| {
                a.is_some_and(|j| ss[j].0.index == x.index && ss[j].0.kind == x.kind)
            };
            let dn = if as_.is_some() {
                as_
            } else if (pp.config == 0 || pp.config == 3) && ds_.is_some() {
                ds_
            } else {
                None
            };
            let r = match dn {
                None => {
                    let cm = if self.element == ELEMENT_7X || self.element == ELEMENT_ICE {
                        self.ch_mode
                    } else if self.element < 8 {
                        CM[self.element as usize]
                    } else {
                        cs.channel_mode as i32
                    };
                    v0_sub_metadata(
                        sub,
                        cm,
                        ifr,
                        same(as_, &cs),
                        same(ds_, &cs),
                        true,
                        &mut self.drc_state,
                        &self.drc_hcb,
                        fl,
                    )
                }
                Some(j) => {
                    let dsub = ss[j].0;
                    match sub_bytes(t, data, dsub.index) {
                        None => None,
                        Some(dp) => v0_sub_metadata(
                            dp,
                            dsub.channel_mode as i32,
                            dsub.ndot != 0,
                            Some(j) == as_,
                            Some(j) == ds_,
                            true,
                            &mut self.drc_state,
                            &self.drc_hcb,
                            fl,
                        ),
                    }
                }
            };
            match r {
                Some((m, _)) => self.recs[s].i.meta = m,
                None => self.recs[s].i.meta.valid = false,
            }
        } else if pp.pres_substream >= 0
            && pp.pres_substream < t.n_substreams
            && pp.pres_substream < t.n_sizes as i64
        {
            let len = data.len();
            let mut po = t.toc_bytes.wrapping_add(t.payload_base as usize);
            for i in 0..pp.pres_substream as usize {
                po = po.wrapping_add(t.sizes[i] as usize);
            }
            if po > len {
                po = len;
            }
            let pl = (t.sizes[pp.pres_substream as usize] as usize).min(len - po);
            // metadata.pres_modes_of: the presentation's channel modes for custom_dmx_data
            let mut pm = [-1i32, 0, 0, 0, 0];
            let ss = toc::audio_substreams(t, pi, 8);
            for (q, _) in ss.iter() {
                if q.kind != 0 {
                    continue;
                }
                if q.channel_mode > pm[0] as i64 {
                    pm[0] = q.channel_mode as i32;
                }
                if (11..=14).contains(&q.channel_mode) {
                    if q.back4 != 0 {
                        pm[2] = 1;
                    }
                    if q.top == 3 {
                        pm[3] = 2;
                    } else if (q.top == 1 || q.top == 2) && pm[3] < 1 {
                        pm[3] = 1;
                    }
                }
            }
            if ss.is_empty() && cs.kind == 0 {
                pm[0] = cs.channel_mode as i32;
                if (11..=14).contains(&pm[0]) {
                    pm[2] = cs.back4;
                    pm[3] = if cs.top == 3 {
                        2
                    } else if cs.top != 0 {
                        1
                    } else {
                        0
                    };
                }
            }
            pm[1] = if pm[0] == 11 || pm[0] == 13 {
                5
            } else if pm[0] == 12 || pm[0] == 14 {
                6
            } else {
                -1
            };
            pm[4] = (pm[0] == 4
                || pm[0] == 6
                || pm[0] == 8
                || pm[0] == 10
                || pm[0] == 12
                || pm[0] == 14) as i32;
            let have_pm = pm[0] >= 0;
            let r = pres_metadata(
                &data[po..po + pl],
                pp.b_alternative != 0,
                pp.b_pres_ndot != 0,
                t.n_substreams,
                &mut self.drc_state,
                &self.drc_hcb,
                cs.channel_mode as i32,
                fl,
                pp.n_sg,
                if have_pm { Some(&pm) } else { None },
            );
            match r {
                Some(m) => self.recs[s].i.meta = m,
                None => self.recs[s].i.meta = Meta::default(),
            }
        }
    }

    /// parse the held raw frame (its successor nx, or none) into a record
    fn parse_held(&mut self, nx: Option<&[u8]>, has_next: bool) {
        let index = self.n_parsed;
        self.n_parsed += 1;
        let s = self.rec_new(index);
        let raw = std::mem::take(&mut self.raw);
        let data = if self.raw_null { None } else { Some(&raw[..]) };
        if self.element == 0 {
            let tt = data
                .filter(|d| !d.is_empty() && d.len() <= MAX_FRAME_BYTES)
                .and_then(|d| toc_try(Some(d)));
            let el = tt
                .as_ref()
                .map(|t| element_of_toc(&self.cfg, t))
                .unwrap_or(ELEMENT_AUTO);
            if let Some(tt) = tt.as_ref() {
                if (el == ELEMENT_7X || el == ELEMENT_ICE) && self.cfg.ch_mode == 0 {
                    self.ch_mode = ch_mode_of_toc(&self.cfg, tt);
                }
                if el == ELEMENT_ICE {
                    if let Some(cs) = chosen_sub(&self.cfg, tt) {
                        self.ice_back4 = cs.back4;
                        self.ice_top = cs.top;
                        self.ice_known = true;
                    }
                }
                if el == ELEMENT_AJOC {
                    if let Some(cs) = chosen_sub(&self.cfg, tt) {
                        self.ajoc_info = cs;
                        self.ajoc_known = true;
                    }
                }
            }
            if el != ELEMENT_AUTO {
                self.set_element(el);
            }
        }
        if self.element == 0 {
            // nothing known yet: silence, timeline kept
            self.rec_conceal(s, e::UNKNOWN_ELEMENT);
            let r = &mut self.recs[s].i;
            r.unknown = true;
            r.mask = 0;
            af_kinds(r, GRP_NONE);
        } else {
            self.parse_frame(data, nx, has_next, s);
        }
        self.raw = raw;
    }

    // ------------------------------------------------------------ A-SPX stage
    fn pair_capable(&self, p: usize) -> bool {
        if self.mode < 0 {
            return false;
        }
        if self.element == ELEMENT_PAIR {
            return p == 0 && self.mode >= 1;
        }
        if p == 0 {
            return self.el_mask & 1 != 0;
        }
        if p == 1 && self.acpl1 != 0 && self.acpl1 != ACPL1_ICE {
            return false;
        }
        if self.element == ELEMENT_AJOC {
            return (self.el_mask >> self.pair_ch[p][0]) & 1 != 0;
        }
        if self.acpl3 || self.n_ch <= 2 {
            return false;
        }
        (self.el_mask >> self.pair_ch[p][0]) & 1 != 0
    }

    /// assemble output frame (n_synth - 1) into the guard ring
    fn assemble(&mut self, have: &[bool; NPAIR]) {
        let fl = self.fl as usize;
        let oi = ((self.ring_first + self.ring_n as i64) % self.ring_cap as i64) as usize;
        let ri = self.prev_info;
        if self.ring_n == 0 {
            self.ring_first = ri.index;
        }
        self.ring_n += 1;
        let ajf_cap = self.ajf.len();
        let mut bad_any = false;
        {
            let o = &mut self.ring[oi];
            o.index = ri.index;
            o.code = ri.code;
            o.unknown = ri.unknown;
            o.seq = ri.seq;
            o.iframe = ri.iframe;
            o.seq_jump = ri.seq_jump;
            o.meta = ri.meta;
            o.has_obj = ri.has_obj && ajf_cap != 0;
            if o.has_obj {
                let fr = &self.ajf[(ri.index % ajf_cap as i64) as usize];
                o.n_dev = fr.n_dev;
                o.dev = fr.dev;
                o.dblk.copy_from_slice(&fr.dblk);
            }
            o.forced = ri.code != 0;
            o.aspx_flag = false;
            // every channel 577 samples late: the delay line, unless its pair is on the QMF path
            let mut x = [0.0f64; HF_DELAY + FRAME];
            for k in 0..NCH {
                x[..HF_DELAY].copy_from_slice(&self.core_tail[k]);
                x[HF_DELAY..HF_DELAY + fl].copy_from_slice(&self.core_prev[k][..fl]);
                o.pcm[k][..fl].copy_from_slice(&x[..fl]);
                self.core_tail[k].copy_from_slice(&x[fl..fl + HF_DELAY]);
            }
            for k in NCH..NOUT {
                o.pcm[k].iter_mut().for_each(|v| *v = 0.0);
            }
            let mut sq = [0.0f64; FRAME];
            for p in 0..NPAIR {
                if !self.path_on[p] && self.pair_active[p] && have[p] {
                    self.path_on[p] = true;
                }
                if !self.path_on[p] || !have[p] {
                    continue;
                }
                let (over, bad) = bursts(
                    fl,
                    self.element,
                    &mut self.pair[p].hot_left,
                    &mut self.st.n_burst,
                    &mut self.hf[p],
                    &self.dcore[p],
                    &mut sq,
                );
                if over {
                    o.aspx_flag = true;
                }
                if bad {
                    bad_any = true;
                }
                let pr = &self.pair[p];
                let y: &[Vec<f64>; 2] = if pr.de_on == 1 && !bad {
                    &pr.deout
                } else {
                    &self.hf[p]
                };
                o.pcm[self.pair_ch[p][0]].copy_from_slice(&y[0][..FRAME]);
                o.pcm[self.pair_ch[p][1]].copy_from_slice(&y[1][..FRAME]);
                if p == 0 && pr.acpl_on != 0 {
                    const CH5: [usize; 5] = [CH_L, CH_R, CH_C, CH_LS, CH_RS];
                    let on = pr.acpl_on;
                    if on == 2 && bad {
                        let (a, b) = two_mut(&mut o.pcm, CH_R, CH_L);
                        a.copy_from_slice(b);
                    }
                    for c in 0..5 {
                        if (on == 2 && c >= 2) || (on == 3 && c == 2) {
                            continue;
                        }
                        if bad && c < 2 {
                            continue;
                        }
                        if bad {
                            o.pcm[CH5[c]].iter_mut().for_each(|v| *v = 0.0);
                        } else {
                            o.pcm[CH5[c]].copy_from_slice(&pr.upout[c][..FRAME]);
                        }
                    }
                }
                if pr.acpl_on == 4 {
                    let sl = [
                        self.pair_ch[p][0],
                        if p == 1 { CH_LB } else { CH_TBL },
                        self.pair_ch[p][1],
                        if p == 1 { CH_RB } else { CH_TBR },
                    ];
                    for c in 0..4 {
                        if bad && (c == 1 || c == 3) {
                            o.pcm[sl[c]].iter_mut().for_each(|v| *v = 0.0);
                        } else if bad {
                            for i in 0..fl {
                                o.pcm[sl[c]][i] *= 2.0;
                            }
                        } else {
                            o.pcm[sl[c]].copy_from_slice(&pr.upout[c][..FRAME]);
                        }
                    }
                }
            }
        }
        let mut ordered = false;
        if self.ajoc_full && self.ajx.is_some() {
            // A-JOC full decoding: the downmix tracks' A-SPX output, in A-JOC input order, to the layout
            const SL: [&[usize]; 8] = [
                &[0],
                &[CH_C],
                &[CH_L, CH_R],
                &[CH_L, CH_R, CH_C],
                &[CH_L, CH_R, CH_LS, CH_RS],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_C],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_X1, CH_X2],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_X1, CH_X2, CH_C],
            ];
            const S5: [usize; 5] = [CH_L, CH_R, CH_C, CH_LS, CH_RS];
            let ajx = self.ajx.as_mut().unwrap();
            let pos: Vec<usize> = ajx.in_pos().to_vec();
            let n_in = ajx.n_in();
            let nts = self.pair[0].nts.max(0) as usize;
            let nd = if self.ajoc_info.n_dmx < 8 {
                self.ajoc_info.n_dmx.max(0) as usize
            } else {
                7
            };
            let mut got = [false; AJOC_ND];
            for i in 0..n_in {
                let sl = if self.ajoc_info.static_dmx != 0 {
                    S5[pos[i]]
                } else {
                    SL[nd][pos[i]]
                };
                for p in 0..NPAIR {
                    let h = if self.pair_ch[p][1] == sl {
                        1
                    } else if self.pair_ch[p][0] == sl {
                        0
                    } else {
                        continue;
                    };
                    if !self.path_on[p] || !have[p] {
                        continue;
                    }
                    let ts0 = (self.pair[p].n_in - if self.finished { 1 } else { 2 }) * nts as i64;
                    for t in 0..nts {
                        let q = ((ts0 + t as i64) % QRING) as usize;
                        let (re, im) = self.pair[p].qslot(h, q);
                        self.ajin_r[i][t] = *re;
                        self.ajin_i[i][t] = *im;
                    }
                    got[i] = true;
                }
            }
            let mut xr: [Option<&[Slot]>; AJOC_ND] = [None; AJOC_ND];
            let mut xi: [Option<&[Slot]>; AJOC_ND] = [None; AJOC_ND];
            for i in 0..n_in {
                if got[i] {
                    xr[i] = Some(&self.ajin_r[i][..]);
                    xi[i] = Some(&self.ajin_i[i][..]);
                }
            }
            let o = &mut self.ring[oi];
            let fr = if o.has_obj {
                Some(&self.ajf[(ri.index % ajf_cap as i64) as usize])
            } else {
                None
            };
            let lfe: Vec<f64> = o.pcm[CH_LFE].clone();
            ajx.frame(
                &self.qmf,
                &xr,
                &xi,
                nts,
                self.pair[0].tso.max(0) as usize,
                fr,
                if self.ajoc_info.lfe != 0 {
                    Some(&lfe[..])
                } else {
                    None
                },
                &mut self.ajout,
            );
            for c in 0..self.n_lay {
                if bad_any {
                    o.pcm[c].iter_mut().for_each(|v| *v = 0.0);
                } else {
                    o.pcm[c].copy_from_slice(&self.ajout[c][..FRAME]);
                }
            }
            ordered = true;
        }
        let o = &mut self.ring[oi];
        if !ordered {
            if self.element == ELEMENT_ICE {
                // Pseudocode 2: z0, z2, z4 = 2 x (L, R, C); the core decoding mode's gain 2 elsewhere without upmix
                let up = self.pair[1].acpl_on == 4 || self.pair[3].acpl_on == 4;
                for k in 0..NCH {
                    if k == CH_LFE {
                        continue;
                    }
                    if k == CH_L || k == CH_R || k == CH_C || (!up && self.n_ch > 2) {
                        for i in 0..fl {
                            o.pcm[k][i] *= 2.0;
                        }
                    }
                }
            }
            // the output channels in order (output c is slot out_ch[c])
            let need_copy = (0..self.n_ch).any(|k| self.out_ch[k] < k);
            if need_copy {
                for k in 0..self.n_ch {
                    self.reorder[k].copy_from_slice(&o.pcm[self.out_ch[k]]);
                }
                for k in 0..self.n_ch {
                    o.pcm[k].copy_from_slice(&self.reorder[k]);
                }
            } else {
                for k in 0..self.n_ch {
                    if self.out_ch[k] != k {
                        let (a, b) = two_mut(&mut o.pcm, k, self.out_ch[k]);
                        a.copy_from_slice(b);
                    }
                }
            }
        }
        // channels a frame does not have are silent
        for k in self.n_ch..NOUT {
            o.pcm[k].iter_mut().for_each(|v| *v = 0.0);
        }
        o.n = fl;
        o.pk = frame_peak(&o.pcm, self.n_ch, fl);
        o.ok = !o.forced && o.pk.is_finite();
    }

    /// synthesise the oldest held record
    fn synth_one(&mut self) {
        let s = (self.rec_first % self.rec_cap as i64) as usize;
        let fl = self.fl as usize;
        let mut have = [false; NPAIR];
        // IMDCT / overlap-add
        {
            let r = &self.recs[s];
            for k in 0..NCH {
                if r.i.mask & (1 << k) == 0 {
                    self.core[k].iter_mut().for_each(|v| *v = 0.0);
                    continue;
                }
                let mut pos = 0usize;
                for w in 0..r.i.nwin[k].max(0) as usize {
                    let n = r.i.wlen[k][w];
                    fb_block(
                        &self.fbt,
                        &mut self.fb[k],
                        &r.win[k * FRAME + pos..],
                        n,
                        &mut self.core[k][pos..],
                        &mut self.tmp,
                    );
                    pos += n.max(0) as usize;
                }
                for i in 0..fl {
                    if !self.core[k][i].is_finite() {
                        self.core[k][i] = 0.0;
                    }
                }
            }
        }
        // A-SPX: concealed frames take the tables of the pair's last frame with data, or the configuration's
        for p in 0..NPAIR {
            {
                let f = &mut self.recs[s].i.af[p];
                if f.kind == GRP_CONCEALED {
                    f.has_tab = self.has_cfg;
                    if self.has_cfg {
                        f.tab = if self.has_syn_tab[p] {
                            self.syn_tab[p]
                        } else {
                            self.tab
                        };
                    }
                } else if f.kind == GRP_DATA {
                    self.syn_tab[p] = f.tab;
                    self.has_syn_tab[p] = true;
                }
            }
            if !self.pair_active[p] && self.pair_capable(p) {
                self.pair_active[p] = true;
                self.pair_start[p] = self.recs[s].i.index;
                let pr = &mut self.pair[p];
                if p == 0 && self.acpl3 && self.n_ch == 6 && self.element == ELEMENT_5X {
                    pr.acpl_on = 1;
                }
                if p == 0 && self.acpl1 == ACPL1_PAIR {
                    pr.acpl_on = 2;
                }
                if p == 0 && self.acpl1 == ACPL1_5X && self.n_ch == 6 && self.element == ELEMENT_5X
                {
                    pr.acpl_on = 3;
                }
                if (p == 1 || p == 3) && self.acpl1 == ACPL1_ICE && self.n_ch > 2 {
                    pr.acpl_on = 4;
                    pr.acpl_dec = if p == 1 { 0 } else { 1 };
                }
                if self.cfg.de_level != 0.0 {
                    pr.de_level = self.cfg.de_level;
                    if p == 0 && pr.acpl_on != 0 {
                        pr.de_on = 2;
                    } else if self.pair_ch[p][0] <= CH_C && self.pair_ch[p][1] <= CH_C {
                        pr.de_on = 1;
                        pr.de_ch = [self.pair_ch[p][0] as i32, self.pair_ch[p][1] as i32];
                    }
                }
            }
            if self.pair_active[p] {
                let mut x1 = self.pair_ch[p][1];
                if p == 0 && self.acpl1 == ACPL1_PAIR {
                    x1 = CH_L;
                }
                let x0 = self.pair_ch[p][0];
                if p == 0 && self.pair[0].acpl_on >= 2 {
                    let on2 = self.pair[0].acpl_on == 2;
                    let res: [Option<&[f64]>; 2] = if on2 {
                        [Some(&self.core[CH_R][..]), None]
                    } else {
                        [Some(&self.core[CH_LS][..]), Some(&self.core[CH_RS][..])]
                    };
                    self.pair[0].residual(&self.qmf, res);
                }
                let r = &mut self.recs[s].i;
                r.af[p].de = r.de;
                have[p] = self.pair[p].push(
                    &self.qmf,
                    [&self.core[x0][..], &self.core[x1][..]],
                    &r.af[p],
                    &mut self.hf[p],
                    &mut self.dcore[p],
                );
            }
        }
        if self.n_synth >= 1 {
            self.assemble(&have);
        }
        for k in 0..NCH {
            self.core_prev[k].copy_from_slice(&self.core[k]);
        }
        self.prev_info = self.recs[s].i;
        self.n_synth += 1;
        self.rec_first += 1;
        self.rec_n -= 1;
    }

    /// end of stream: the last frame
    fn finish(&mut self) {
        let mut have = [false; NPAIR];
        if self.finished {
            return;
        }
        self.finished = true;
        if self.n_synth < 1 {
            return;
        }
        for p in 0..NPAIR {
            if self.pair_active[p] {
                have[p] = self.pair[p].finish(&self.qmf, &mut self.hf[p], &mut self.dcore[p]);
            }
        }
        self.assemble(&have);
    }

    // ------------------------------------------------------------ guard
    fn ring_at(&self, f: usize) -> &OutF {
        &self.ring[((self.ring_first + f as i64) % self.ring_cap as i64) as usize]
    }

    fn sustained(&self, f: usize, rf: f64) -> bool {
        let o = self.ring_at(f);
        let thr = if rf > o.pk / G_SPREAD {
            rf
        } else {
            o.pk / G_SPREAD
        };
        if f + G_L >= self.ring_n {
            return false;
        }
        let mut n = 0;
        for i in 1..=G_L {
            let a = self.ring_at(f + i);
            if a.pk > thr && a.ok {
                n += 1;
            }
        }
        n >= G_S
    }

    /// robust.OutputGuard.process for the oldest frame in the ring
    fn guard_one(&mut self) -> bool {
        let oi = (self.ring_first % self.ring_cap as i64) as usize;
        let mut near = false;
        let mut have = false;
        let mut tmax = 0.0f64;
        if !self.guard.seeded {
            let mut w: Vec<f64> = Vec::with_capacity(G_WARM);
            let mut i = 0;
            while i < self.ring_n && i < G_WARM {
                let a = self.ring_at(i);
                if a.ok {
                    w.push(a.pk);
                }
                i += 1;
            }
            w.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
            let n = w.len();
            self.guard.rf = if n != 0 { w[n.min(G_KTH) - 1] } else { 0.0 };
            if self.guard.rf < self.guard.floor {
                self.guard.rf = self.guard.floor;
            }
            self.guard.seeded = true;
        }
        let g = self.guard;
        let mut lv = g.rf;
        if g.init > lv {
            lv = g.init;
        }
        if g.floor > lv {
            lv = g.floor;
        }
        let rf = lv;
        self.guard.init *= G_INIT_RELEASE;
        for i in 0..g.n_hist {
            if g.forced_hist[i] {
                near = true;
            }
        }
        let mut i = 0;
        while i <= G_NEAR && i < self.ring_n {
            if self.ring_at(i).forced {
                near = true;
            }
            i += 1;
        }
        for i in 0..g.n_tp {
            if g.tp_has[i] && (!have || g.tp_hist[i] > tmax) {
                tmax = g.tp_hist[i];
                have = true;
            }
        }
        let mut i = 0;
        while i <= G_TP_WIN && i < self.ring_n {
            let a = self.ring_at(i);
            if a.meta.valid && a.meta.has_truepk && (!have || a.meta.truepk > tmax) {
                tmax = a.meta.truepk;
                have = true;
            }
            i += 1;
        }
        let (opk, ook, oforced) = {
            let o = &self.ring[oi];
            (o.pk, o.ok, o.forced)
        };
        let mut loud = if near {
            let m = if g.rf > g.floor { g.rf } else { g.floor };
            opk > G_NEAR_RATIO * m && (!have || opk > tp_limit(&self.guard, tmax, G_TP_NEAR_DB))
        } else {
            opk > G_RATIO * rf
        };
        if loud && ook && !near && self.sustained(0, rf) {
            loud = false;
            self.guard.n_sustained += 1;
        }
        let mut tp_fired = false;
        if !loud && have && opk > tp_limit(&self.guard, tmax, G_TP_MARGIN_DB) {
            loud = true;
            tp_fired = true;
            self.guard.n_truepk += 1;
        }
        let gd = &mut self.guard;
        let o = &mut self.ring[oi];
        o.tp_fired = tp_fired;
        if gd.n_tp < G_TP_WIN {
            gd.n_tp += 1;
        } else {
            gd.tp_hist.copy_within(1.., 0);
            gd.tp_has.copy_within(1.., 0);
        }
        gd.tp_has[gd.n_tp - 1] = o.meta.valid && o.meta.has_truepk;
        gd.tp_hist[gd.n_tp - 1] = o.meta.truepk;
        let nch = self.n_ch;
        if loud {
            gd.n_fired += 1;
            for c in 0..nch {
                o.pcm[c].iter_mut().for_each(|v| *v = 0.0);
            }
            if !gd.muted && gd.has_last {
                for c in 0..nch {
                    for i in 0..G_RAMP {
                        let down = if i == G_RAMP - 1 {
                            0.0
                        } else {
                            i as f64 * (-1.0 / (G_RAMP - 1) as f64) + 1.0
                        };
                        o.pcm[c][i] = gd.last[c] * down;
                    }
                }
            }
            gd.muted = true;
        } else {
            let mut rise = 0.0;
            if gd.muted {
                for c in 0..nch {
                    for i in 0..G_RAMP {
                        o.pcm[c][i] *= i as f64 * (1.0 / G_RAMP as f64);
                    }
                }
                gd.muted = false;
            }
            if ook && !near {
                rise = if opk < G_UP * gd.rf {
                    opk
                } else {
                    G_UP * gd.rf
                };
            }
            if ook && !near && have && opk > 0.0 {
                // the stream's level against its truepk: a median tracker
                let r = 20.0 * (opk / full_scale()).log10() - tmax;
                if r > gd.tp_off {
                    gd.tp_off += G_TP_STEP;
                } else if r < gd.tp_off {
                    gd.tp_off -= G_TP_STEP;
                }
            }
            let mut nr = gd.rf * G_RELEASE;
            if rise > nr {
                nr = rise;
            }
            if gd.floor > nr {
                nr = gd.floor;
            }
            gd.rf = nr;
        }
        for c in 0..nch {
            gd.last[c] = o.pcm[c][o.n - 1];
        }
        gd.has_last = true;
        let fh = oforced || (loud && !near);
        if gd.n_hist < G_NEAR {
            gd.forced_hist[gd.n_hist] = fh;
            gd.n_hist += 1;
        } else {
            gd.forced_hist.copy_within(1.., 0);
            gd.forced_hist[G_NEAR - 1] = fh;
        }
        loud
    }

    /// judge and give out the oldest ring frame
    fn emit(&mut self, out: &mut Frame) {
        let fired = if !self.cfg.no_guard {
            self.guard_one()
        } else {
            let oi = (self.ring_first % self.ring_cap as i64) as usize;
            let o = &mut self.ring[oi];
            for k in 0..self.n_ch {
                for i in 0..o.n {
                    if !o.pcm[k][i].is_finite() {
                        o.pcm[k][i] = 0.0;
                    }
                }
            }
            false
        };
        let oi = (self.ring_first % self.ring_cap as i64) as usize;
        std::mem::swap(&mut self.cur, &mut self.ring[oi]);
        self.ring_first += 1;
        self.ring_n -= 1;
        let mut o = std::mem::replace(&mut self.cur, OutF::empty());
        let mut code = o.code;
        if code == 0 && fired {
            code = if o.tp_fired {
                e::GUARD_TRUEPK
            } else {
                e::GUARD_LEVEL
            };
        } else if code == 0 && o.aspx_flag {
            code = e::ASPX_LEVEL;
        }
        out.clear();
        out.index = o.index;
        out.sequence_counter = o.seq;
        out.iframe = o.iframe;
        out.seq_jump = o.seq_jump;
        self.st.n_out += 1;
        if o.unknown {
            out.status = Status::Bad;
            out.reason = Some(reason_name(e::UNKNOWN_ELEMENT));
            self.st.n_bad += 1;
            self.st.n_concealed += 1;
            self.reasons[e::UNKNOWN_ELEMENT as usize] += 1;
        } else if code != 0 {
            out.status = Status::Concealed;
            out.reason = Some(reason_name(code));
            self.st.n_concealed += 1;
            self.reasons[if code > 0 && code < e::COUNT {
                code
            } else {
                e::INTERNAL
            } as usize] += 1;
            if code == e::GUARD_LEVEL || code == e::GUARD_TRUEPK {
                self.st.n_guard += 1;
            } else if code == e::ASPX_LEVEL {
                self.st.n_aspx_level += 1;
            } else {
                self.st.n_bad += 1;
            }
            if code == e::AUDIO_LATE {
                self.st.n_late += 1;
            }
        } else {
            out.status = Status::Ok;
            self.st.n_ok += 1;
        }
        let mut tmp = std::mem::take(&mut self.reorder);
        if !self.kid.is_empty() && self.objmix && self.element == ELEMENT_AJOC && !self.ajoc_full {
            // an object main substream is rendered by its own decoder, then mixed on the layout's channels
            self.obj_render_frame(&o, &mut tmp);
            for c in 0..self.n_lay {
                o.pcm[c].copy_from_slice(&tmp[c]);
            }
        }
        if !self.kid.is_empty() {
            self.mix_frame(&mut o, out);
        }
        if !self.rs_fixed {
            let (mut up, mut dn) = (1001, 960);
            if self.rate_known {
                (up, dn) = rate_ratio(self.fs, self.fri);
            }
            self.rsf = RsFilter::new_ratio(up, dn);
            self.out_rate = if self.rate_known && self.fs == 0 {
                44100
            } else {
                48000
            };
            self.rs_up = up;
            self.rs_down = dn;
            self.rs_fixed = true;
        }
        if self.cfg.loudness {
            let objk = self.objmix && !self.kid.is_empty();
            if self.lev.is_none() {
                let drc = if self.cfg.drc == 0 {
                    DRC_AUTO
                } else if self.cfg.drc < 0 {
                    DRC_OFF
                } else {
                    self.cfg.drc - 1
                };
                let rate = self.out_rate as f64 * self.rs_down as f64 / self.rs_up as f64;
                let lev = if objk {
                    let sl: Vec<i32> = self.lay_slot[..self.n_lay]
                        .iter()
                        .map(|&x| x as i32)
                        .collect();
                    Leveler::new(self.n_lay, &sl, false, self.cfg.target_level, drc, rate)
                } else {
                    let sl: Vec<i32> = self.out_ch[..self.n_ch].iter().map(|&x| x as i32).collect();
                    Leveler::new(
                        self.n_ch,
                        &sl,
                        self.element == ELEMENT_7X && self.ch_mode <= 6,
                        self.cfg.target_level,
                        drc,
                        rate,
                    )
                };
                self.lev = Some(Box::new(lev));
            }
            let nk = if objk { self.n_lay } else { self.n_ch };
            let n = o.n;
            let md = if o.meta.valid { Some(o.meta) } else { None };
            let mut pp: Vec<&mut [f64]> = o.pcm.iter_mut().take(nk).map(|v| &mut v[..]).collect();
            if let Some(l) = self.lev.as_mut() {
                l.frame(md.as_ref(), &mut pp, n);
            }
        }
        if self.element == ELEMENT_AJOC && !self.ajoc_full && !(self.objmix && !self.kid.is_empty())
        {
            // ObjectRenderer (core decoding): the frame's downmix objects' block updates
            self.obj_render_frame(&o, &mut tmp);
            for c in 0..self.n_lay {
                o.pcm[c].copy_from_slice(&tmp[c]);
            }
        } else if self.cfg.layout != 0 && self.element != ELEMENT_AJOC {
            // render.Renderer: the frame's custom downmix data held, then the matrix
            let mut lg = 1.0f64;
            if o.meta.has_lc {
                for c in 0..LC_N {
                    if o.meta.lc_has[c] {
                        self.lc_has[c] = true;
                        self.lc[c] = o.meta.lc[c];
                    }
                }
            }
            if o.meta.cdmx.present {
                render::cdmx_hold(&mut self.cdmx_held, &o.meta.cdmx);
                self.render_update();
            }
            if self.is_dmx {
                const LC: [usize; 8] = [0, 0, LC_5X, LC_5X2, LC_5X4, LC_7X, LC_7X2, LC_7X4];
                let lk = if self.cfg.layout == LAYOUT_2_0 {
                    let held = if self.cdmx_held.present {
                        Some(&self.cdmx_held)
                    } else {
                        None
                    };
                    if render::stereo_method(self.cfg.stereo_dmx, held) == 0 {
                        LC_LORO
                    } else {
                        LC_LTRT
                    }
                } else {
                    LC[self.cfg.layout as usize]
                };
                if self.lc_has[lk] {
                    lg = 10f64.powf(self.lc[lk] / 20.0);
                }
            }
            let nc = self.n_ch;
            for c in 0..self.n_lay {
                tmp[c].iter_mut().for_each(|v| *v = 0.0);
                for j in 0..nc {
                    let g = if lg == 1.0 {
                        self.rmat[c * nc + j]
                    } else {
                        self.rmat[c * nc + j] * lg
                    };
                    for i in 0..o.n {
                        tmp[c][i] += o.pcm[j][i] * g;
                    }
                }
            }
            for c in 0..self.n_lay {
                o.pcm[c].copy_from_slice(&tmp[c]);
            }
        }
        self.reorder = tmp;
        out.n_channels = self.n_lay;
        if out.pcm.len() < self.n_lay {
            out.pcm.resize_with(self.n_lay, Vec::new);
        }
        if self.cfg.internal_rate {
            for k in 0..self.n_lay {
                out.pcm[k].clear();
                out.pcm[k].extend_from_slice(&o.pcm[k][..o.n]);
            }
            out.n_samples = o.n;
            out.sample_rate = (self.out_rate as f64 * self.rs_down as f64 / self.rs_up as f64 + 0.5)
                .floor() as i32;
        } else if let Some(f) = self.rsf.as_ref() {
            out.sample_rate = self.out_rate;
            let mut nout = 0;
            for k in 0..self.n_lay {
                out.pcm[k].clear();
                nout = self.rs[k].push(f, &o.pcm[k][..o.n], &mut out.pcm[k]);
            }
            out.n_samples = nout;
        } else {
            for k in 0..self.n_lay {
                out.pcm[k].clear();
            }
            out.n_samples = 0;
        }
        self.cur = o;
    }

    // ------------------------------------------------------------ API
    fn hold_raw(&mut self, data: Option<&[u8]>) {
        self.raw.clear();
        if let Some(d) = data {
            self.raw.extend_from_slice(d);
        }
        self.raw_null = data.is_none();
        self.has_raw = true;
    }

    /// Feed one frame (None: a lost frame). Never fails on bad data. Returns true when `out` holds the output frame
    /// of the frame fed `delay()` calls earlier, false while the delay line fills.
    pub fn decode_frame(&mut self, data: Option<&[u8]>, out: &mut Frame) -> bool {
        out.clear();
        if self.flushing {
            self.stream_reset();
        }
        let data = data.map(|d| &d[..d.len().min(MAX_FRAME_BYTES + 1)]);
        self.st.n_frames += 1;
        self.n_in += 1;
        if !self.mix_decided && !self.cfg.no_mix && self.cfg.substream == 0 {
            self.mix_decide(data);
        }
        for k in 0..self.kid.len() {
            self.kid_have[k] = self.kid[k].decode_frame(data, &mut self.kid_out[k]);
        }
        if self.has_raw {
            self.parse_held(data, true);
        }
        self.hold_raw(data);
        while self.rec_n as i32 > self.l {
            self.synth_one();
        }
        if self.ring_n as i32 > self.g {
            self.emit(out);
            return true;
        }
        false
    }

    /// End of stream: true with the next frame still inside the decoder in `out`, false when none is left. Call
    /// until it returns false. A frame fed after that starts a new stream (stats kept).
    pub fn flush(&mut self, out: &mut Frame) -> bool {
        out.clear();
        self.flushing = true;
        loop {
            let upstream = self.has_raw || self.rec_n > 0 || !self.finished;
            if self.ring_n > 0 && (self.ring_n as i32 > self.g || !upstream) {
                for k in 0..self.kid.len() {
                    self.kid_have[k] = self.kid[k].flush(&mut self.kid_out[k]);
                }
                self.emit(out);
                return true;
            }
            if self.has_raw {
                self.parse_held(None, false);
                self.has_raw = false;
            } else if self.rec_n > 0 {
                self.synth_one();
            } else if !self.finished {
                self.finish();
            } else {
                return false;
            }
        }
    }

    // ------------------------------------------------------------ mixing
    /// mix.probe / MixDecoder: at the first frame whose TOC parses, open a decoder for every other channel-coded
    /// substream of the presentation and bring it up to the frames fed so far (as lost frames)
    fn mix_decide(&mut self, data: Option<&[u8]>) {
        let Some(t) = toc_try(data) else { return };
        self.mix_decided = true;
        let pi = choose_pres(&self.cfg, &t);
        let s = toc::audio_substreams(&t, pi, MIX_MAX);
        let n = s.len();
        if n < 2 {
            return;
        }
        let mut order: Vec<i64> = Vec::new();
        for k in 0..n {
            if !order.contains(&s[k].1) {
                order.push(s[k].1);
            }
        }
        let mut kmain = 0;
        for k in (0..n).rev() {
            if toc::substream_type(&t, pi, s[k].1) == 0 {
                kmain = k;
            }
        }
        let version = t.pres[pi as usize].version;
        self.mix_version = version;
        self.cfg.substream = kmain as i32;
        self.mix_n = 0;
        let mut obj_lay;
        {
            let m = &s[kmain].0;
            obj_lay = if self.cfg.layout != 0 {
                self.cfg.layout
            } else {
                LAYOUT_5_1
            };
            if m.kind == 0 {
                let el = element_of_cm(m.channel_mode, version);
                if el == ELEMENT_PAIR {
                    obj_lay = LAYOUT_2_0;
                } else if el == ELEMENT_5X {
                    obj_lay = LAYOUT_5_1;
                } else if el == ELEMENT_7X && m.channel_mode == 6 {
                    obj_lay = LAYOUT_7_1;
                } else if el == ELEMENT_ICE
                    && (m.channel_mode == 12 || m.channel_mode == 14)
                    && m.centre != 0
                    && m.top == 3
                {
                    obj_lay = if m.back4 != 0 {
                        LAYOUT_7_1_4
                    } else {
                        LAYOUT_5_1_4
                    };
                }
            } else {
                self.cfg.ajoc_core = true;
                self.objmix = true;
                let lay = self.ajoc_layout();
                lay_slots(lay, &mut self.lay_slot);
            }
        }
        for k in 0..n {
            let slot = if k == kmain { 0 } else { self.kid.len() + 1 };
            self.mix_type[slot] = toc::substream_type(&t, pi, s[k].1);
            for (i, g) in order.iter().enumerate() {
                if *g == s[k].1 {
                    self.mix_sg[slot] = i;
                }
            }
            if slot > 0 {
                let sk = &s[k].0;
                let mut c = self.cfg.clone();
                c.element = if sk.kind != 0 {
                    ELEMENT_AJOC
                } else {
                    element_of_cm(sk.channel_mode, version)
                };
                c.ch_mode = if c.element == ELEMENT_7X || c.element == ELEMENT_ICE {
                    sk.channel_mode as i32
                } else {
                    0
                };
                c.present = if c.element == ELEMENT_ICE {
                    16 | (if sk.back4 != 0 { 1 } else { 0 })
                        | (if sk.centre != 0 { 2 } else { 0 })
                        | (sk.top << 2)
                } else {
                    0
                };
                c.layout = if c.element == ELEMENT_AJOC {
                    obj_lay
                } else {
                    0
                };
                c.ajoc_core = true;
                c.channels = 0;
                c.internal_rate = true;
                c.loudness = false;
                c.substream = k as i32;
                c.no_mix = true;
                let kd = if c.element == ELEMENT_AUTO {
                    None
                } else {
                    Decoder::new(&c)
                };
                let Some(mut kd) = kd else {
                    // not decodable: the main substream only
                    self.kid.clear();
                    self.kid_out.clear();
                    self.kid_have.clear();
                    self.cfg.substream = 0;
                    return;
                };
                let mut ko = Frame::default();
                for _ in 0..self.n_in - 1 {
                    kd.decode_frame(None, &mut ko);
                }
                self.kid.push(kd);
                self.kid_out.push(ko);
                self.kid_have.push(false);
            }
        }
        self.mix_n = n;
        self.mix_n_sg = order.len().min(MAX_SG);
    }

    /// MixDecoder.gains + decode_pass for one output frame: o.pcm becomes the mix
    fn mix_frame(&mut self, o: &mut OutF, out: &mut Frame) {
        let mut y = vec![vec![0.0f64; FRAME]; NOUT];
        let mut has_assoc = false;
        let mut conc = 0usize;
        let m = o.meta;
        let nd = if self.objmix { self.n_lay } else { self.n_ch };
        let dslot: [usize; NOUT] = if self.objmix {
            self.lay_slot
        } else {
            self.out_ch
        };
        let mut dmask = 0u32;
        for c in 0..nd {
            dmask |= 1 << dslot[c];
        }
        if m.valid {
            if m.sg_state == 2 {
                for i in 0..self.mix_n_sg {
                    self.mix_sgdb[i] = if (i as i32) < m.n_sg { m.sg[i] } else { 0.0 };
                }
            }
            if m.has_assoc {
                self.mix_has_assoc = true;
                self.mix_sc = m.sc;
                self.mix_has_sc = m.has_sc;
            }
        }
        for s in 0..self.mix_n {
            if self.mix_type[s] == 2 {
                has_assoc = true;
            }
        }
        let n = o.n;
        for s in 0..self.mix_n {
            let mut gm = [[0.0f64; NOUT]; NOUT];
            let n_src: usize;
            let mut src_slot = [0usize; NOUT];
            if s == 0 {
                n_src = nd;
                src_slot[..n_src].copy_from_slice(&dslot[..n_src]);
            } else {
                let k = &self.kid[s - 1];
                let ko = &self.kid_out[s - 1];
                if !self.kid_have[s - 1] || ko.index != o.index {
                    continue;
                }
                if ko.status != Status::Ok {
                    conc = s;
                }
                n_src = ko.n_channels;
                src_slot[..n_src].copy_from_slice(&k.out_ch[..n_src]);
                if k.element == ELEMENT_AJOC && !k.ajoc_full {
                    lay_slots(k.ajoc_layout(), &mut src_slot);
                }
            }
            if n_src == 1
                && src_slot[0] == CH_C
                && ((self.mix_type[s] == 2 && self.mix_has_assoc && self.mix_has_sc[3])
                    || dmask & (1 << CH_C) == 0)
            {
                let mut pg = [0.0f64; NOUT];
                let ang = if self.mix_type[s] == 2 && self.mix_has_assoc && self.mix_has_sc[3] {
                    self.mix_sc[3]
                } else {
                    0.0
                };
                pan_gains(ang, dmask, &mut pg);
                for c in 0..nd {
                    gm[c][0] = pg[dslot[c]];
                }
            } else {
                for c in 0..nd {
                    for j in 0..n_src {
                        if src_slot[j] == dslot[c] {
                            gm[c][j] = 1.0;
                        }
                    }
                }
            }
            {
                let g = mix_db(self.mix_sgdb[self.mix_sg[s]]);
                for c in 0..nd {
                    for j in 0..n_src {
                        gm[c][j] *= g;
                    }
                }
                if self.mix_type[s] == 2 {
                    let ga = mix_db(if self.cfg.assoc_gain < 0.0 {
                        self.cfg.assoc_gain
                    } else {
                        0.0
                    });
                    for c in 0..nd {
                        for j in 0..n_src {
                            gm[c][j] *= ga;
                        }
                    }
                }
            }
            if self.mix_has_assoc && has_assoc && (self.mix_type[s] == 0 || self.mix_type[s] == 1) {
                // 4.8.3.17: centre (sc[1]), then L / R (sc[2]), then every channel (sc[0], scale_main)
                for i in [1usize, 2, 0] {
                    if !self.mix_has_sc[i] {
                        continue;
                    }
                    let g = mix_db(self.mix_sc[i]);
                    for c in 0..nd {
                        let sl = dslot[c];
                        if i == 0
                            || (i == 2 && (sl == CH_L || sl == CH_R))
                            || (i == 1 && sl == CH_C)
                        {
                            for j in 0..n_src {
                                gm[c][j] *= g;
                            }
                        }
                    }
                }
            }
            if self.mix_version >= 1 {
                for c in 0..nd {
                    for j in 0..n_src {
                        gm[c][j] /= self.mix_n as f64;
                    }
                }
            }
            let src: Vec<&[f64]> = if s == 0 {
                o.pcm[..n_src].iter().map(|v| &v[..]).collect()
            } else {
                self.kid_out[s - 1].pcm[..n_src]
                    .iter()
                    .map(|v| &v[..])
                    .collect()
            };
            // a changed matrix crossfades over the frame
            let mut same = self.mix_gn[s] == n_src;
            for c in 0..nd {
                if !same {
                    break;
                }
                for j in 0..n_src {
                    if gm[c][j] != self.mix_gprev[s][c][j] {
                        same = false;
                    }
                }
            }
            if !self.mix_ghas[s] || same || self.mix_gn[s] != n_src {
                for c in 0..nd {
                    for j in 0..n_src {
                        if gm[c][j] != 0.0 {
                            for i in 0..n {
                                y[c][i] += src[j][i] * gm[c][j];
                            }
                        }
                    }
                }
            } else {
                for c in 0..nd {
                    for j in 0..n_src {
                        let p = if j < self.mix_gn[s] {
                            self.mix_gprev[s][c][j]
                        } else {
                            0.0
                        };
                        if gm[c][j] == 0.0 && p == 0.0 {
                            continue;
                        }
                        for i in 0..n {
                            let w = (i as f64 + 0.5) / n as f64;
                            y[c][i] += src[j][i] * (p + (gm[c][j] - p) * w);
                        }
                    }
                }
            }
            for c in 0..NOUT {
                self.mix_gprev[s][c] = gm[c];
            }
            self.mix_gn[s] = n_src;
            self.mix_ghas[s] = true;
        }
        for c in 0..nd {
            o.pcm[c][..n].copy_from_slice(&y[c][..n]);
        }
        if conc != 0 && out.status == Status::Ok {
            out.status = Status::Concealed;
            out.reason = self.kid_out[conc - 1].reason;
            self.st.n_ok -= 1;
            self.st.n_concealed += 1;
        }
    }
}

struct ParseVars {
    resume: i32,
    seq: i32,
}

fn tp_limit(g: &Guard, t: f64, margin: f64) -> f64 {
    let off = if g.tp_off < 0.0 { g.tp_off } else { 0.0 };
    full_scale() * 10f64.powf((t + off + margin) / 20.0)
}

/// frame peak over the output channels (np max: NaN propagates; then non-finite -> inf)
fn frame_peak(pcm: &[Vec<f64>], n_ch: usize, fl: usize) -> f64 {
    let mut m = 0.0f64;
    for c in 0..n_ch {
        for i in 0..fl {
            let a = pcm[c][i].abs();
            if !(a <= m) {
                if a.is_nan() {
                    return f64::INFINITY;
                }
                m = a;
            }
        }
    }
    if m.is_finite() { m } else { f64::INFINITY }
}

/// core_for_bursts for one frame of one pair: the burst guard and the aspx.level check -> (aspx.level, plays core)
fn bursts(
    fl: usize,
    element: i32,
    hot_left: &mut i32,
    n_burst: &mut i64,
    y: &mut [Vec<f64>; 2],
    dc: &[Vec<f64>; 2],
    sq: &mut [f64],
) -> (bool, bool) {
    let limit = 2.0 * full_scale();
    let floor_ = HF_MIN_FRAC * ref_peak(element);
    let mut pk = 0.0f64;
    let mut over = false;
    for c in 0..2 {
        let (rh, hm) = np_frame_stats(&y[c][..fl], sq);
        let (rc, _) = np_frame_stats(&dc[c][..fl], sq);
        pk = if c == 0 {
            hm
        } else if pk.is_nan() {
            pk
        } else if hm.is_nan() {
            hm
        } else if hm > pk {
            hm
        } else {
            pk
        };
        if !(rh <= MAX_HF_RATIO * rc) && !(hm <= floor_) {
            over = true;
        }
    }
    let hot = pk > limit || over;
    let mut bad = false;
    if hot {
        bad = true;
        *hot_left = HF_TAIL;
    } else if *hot_left != 0 {
        bad = true;
        *hot_left -= 1;
    }
    if bad {
        *n_burst += 1;
        for c in 0..2 {
            y[c][..fl].copy_from_slice(&dc[c][..fl]);
        }
    }
    (over, bad)
}

/// the windows of tracks a and b of a record's window buffer, both mutable
fn win_pair(win: &mut [f64], a: usize, b: usize) -> (&mut [f64], &mut [f64]) {
    let (x, y) = two_mut_chunks(win, a, b);
    (x, y)
}

fn two_mut_chunks(win: &mut [f64], a: usize, b: usize) -> (&mut [f64], &mut [f64]) {
    assert!(a != b);
    let mut it = win.chunks_mut(FRAME);
    let mut ra = None;
    let mut rb = None;
    for (i, c) in it.by_ref().enumerate() {
        if i == a {
            ra = Some(c);
        } else if i == b {
            rb = Some(c);
        }
    }
    (ra.unwrap(), rb.unwrap())
}

impl OutF {
    fn empty() -> OutF {
        OutF {
            index: 0,
            code: 0,
            unknown: false,
            seq: 0,
            iframe: false,
            seq_jump: false,
            forced: false,
            aspx_flag: false,
            tp_fired: false,
            pk: 0.0,
            ok: false,
            n: 0,
            meta: Meta::default(),
            has_obj: false,
            n_dev: 0,
            dev: [[0; 2]; OAMD_NB],
            dblk: Vec::new(),
            pcm: Vec::new(),
        }
    }
}
