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
pub const fn obj_isf_i(i: i32) -> i8 {
    (-10 - i) as i8
}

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

impl Default for TocSub {
    fn default() -> Self {
        TocSub {
            kind: 0,
            channel_mode: 0,
            ndot: 0,
            index: 0,
            sf_multiplier: 0,
            back4: 0,
            centre: 0,
            top: 0,
            lfe: 0,
            static_dmx: 0,
            n_dmx: 0,
            n_umx: 0,
            dmx_type: [0; 16],
            umx_type: [0; 64],
            n_objects: 0,
            objects: 0,
            dyn_lfe: 0,
            n_assign: 0,
            isf_cfg: 0,
            assign: [0; 32],
            n_types: 0,
            oamd_offset: 0,
            types: [0; 8],
            obj_bed: 0,
            sus_ver: 0,
        }
    }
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

impl Default for TocGroup {
    fn default() -> Self {
        TocGroup {
            substreams_present: 0,
            hsf_ext: 0,
            channel_coded: 0,
            n_subs: 0,
            n_subs_all: 0,
            subs: [TocSub::default(); MAX_GSUBS],
            has_oamd: 0,
            oamd_ndot: 0,
            n_obj: 0,
            oamd_index: 0,
            obj_type: [0; 64],
            obj_lfe: [0; 64],
            obj_ajoc: [0; 64],
            bed_mask: 0,
            content_classifier: 0,
            language: String::new(),
        }
    }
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

impl TocPres {
    fn new() -> TocPres {
        TocPres {
            config: -1,
            presentation_id: -1,
            pres_substream: -1,
            enabled: 1,
            md_compat: -1,
            ..Default::default()
        }
    }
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

impl Toc {
    pub fn n_pres(&self) -> usize {
        self.pres.len()
    }
    pub fn n_groups(&self) -> usize {
        self.groups.len()
    }
}

/// channel_mode -> ch_mode (TS 103 190-2 Table 56).
pub fn channel_mode(b: &mut Bits) -> R<i64> {
    if b.bit()? == 0 {
        return Ok(0);
    }
    if b.bit()? == 0 {
        return Ok(1);
    }
    let two = b.u(2)?;
    if two != 3 {
        return Ok(match two {
            0 => 2,
            1 => 3,
            _ => 4,
        });
    }
    let tail = b.u(3)?;
    if tail <= 5 {
        return Ok(5 + tail as i64);
    }
    if tail == 6 {
        return Ok(11 + b.bit()? as i64);
    }
    let last = b.u(2)?;
    if last != 3 {
        return Ok(13 + last as i64);
    }
    Ok(16 + b.vb(2)? as i64)
}

fn content_type(b: &mut Bits, g: &mut TocGroup) -> R<()> {
    g.content_classifier = b.ui(3)?;
    if b.flag()? {
        if b.flag()? {
            b.bit()?;
            b.u(16)?;
            g.language = "~".into();
        } else {
            let n = b.u(6)?;
            let mut s = String::new();
            for i in 0..n {
                let c = b.u(8)?;
                if i < 15 {
                    s.push(if (32..127).contains(&c) {
                        c as u8 as char
                    } else {
                        '?'
                    });
                }
            }
            g.language = s;
        }
    }
    Ok(())
}

fn emdf_info(b: &mut Bits) -> R<()> {
    if b.u(2)? == 3 {
        b.vb(2)?;
    }
    if b.u(3)? == 7 {
        b.vb(3)?;
    }
    if b.flag()? && b.u(2)? == 3 {
        b.vb(2)?;
    }
    let prim = b.u(2)? as usize;
    let sec = b.u(2)? as usize;
    if PROT_PRIMARY[prim] < 0 {
        return Err(b.eof_code);
    }
    b.skip(PROT_PRIMARY[prim] as usize)?;
    if PROT_SECOND[sec] != 0 {
        b.skip(PROT_SECOND[sec] as usize)?;
    }
    Ok(())
}

fn frame_rate_multiply_info(b: &mut Bits, fri: i32) -> R<i32> {
    let mut frf = 1;
    if (2..=4).contains(&fri) {
        if b.flag()? {
            frf = if b.flag()? { 4 } else { 2 };
        }
    } else if fri == 0 || fri == 1 || (7..=9).contains(&fri) {
        if b.flag()? {
            frf = 2;
        }
    }
    Ok(frf)
}

fn frame_rate_fractions_info(b: &mut Bits, fri: i32, frf: i32) -> R<i32> {
    if (5..=9).contains(&fri) && frf == 1 {
        if b.flag()? {
            return Ok(2);
        }
    } else if (10..=12).contains(&fri) && b.flag()? {
        return Ok(if b.flag()? { 4 } else { 2 });
    }
    Ok(1)
}

fn sgi_specifier_t(b: &mut Bits, t: Option<&mut Toc>, frf: i32) -> R<i64> {
    if let Some(t) = t {
        if t.bitstream_version == 1 {
            let gi = t.n_groups_all;
            let g = substream_group_info(b, frf, t)?;
            if t.groups.len() < MAX_GROUPS {
                t.groups.push(g);
            }
            t.n_groups_all += 1;
            return Ok(gi);
        }
    }
    let mut g = b.u(3)? as u64;
    if g == 7 {
        g += b.vb(2)?;
    }
    Ok(g as i64)
}

fn substream_index(b: &mut Bits) -> R<i64> {
    let mut i = b.u(2)? as u64;
    if i == 3 {
        i += b.vb(2)?;
    }
    Ok(i.min(1_000_000) as i64)
}

fn presentation_config_ext_info(b: &mut Bits) -> R<()> {
    let mut n = b.u(5)? as u64;
    if b.flag()? {
        n += b.vb(2)? << 5;
    }
    if n > b.nbits as u64 {
        return Err(b.eof_code);
    }
    b.skip((8 * n) as usize)
}

/// 6.2.1.3; frf_out receives frame_rate_factor, multi is set when frame_rate_factor or the fraction is not 1.
fn presentation_v1_info_t(
    b: &mut Bits,
    fri: i32,
    frf_out: &mut i32,
    multi: &mut i32,
    p: &mut TocPres,
    max_group: &mut i64,
    mut t: Option<&mut Toc>,
) -> R<()> {
    let single = b.flag()?;
    let mut cfg: u64 = 0;
    *p = TocPres::new();
    if !single {
        cfg = b.u(3)? as u64;
        if cfg == 7 {
            cfg += b.vb(2)?;
        }
        p.config = cfg.min(1000) as i32;
    }
    while b.flag()? {
        p.version += 1;
    }
    let add_emdf;
    if !single && cfg == 6 {
        add_emdf = true;
    } else {
        let mut n_spec: u64 = 0;
        p.md_compat = b.ui(3)?;
        if b.flag()? {
            p.presentation_id = b.vb(2)? as i64;
        }
        let frf = frame_rate_multiply_info(b, fri)?;
        *frf_out = frf;
        if frame_rate_fractions_info(b, fri, frf)? != 1 || frf != 1 {
            *multi = 1;
        }
        emdf_info(b)?;
        if b.flag()? {
            p.enabled = b.bit()? as i32;
        }
        if single {
            n_spec = 1;
        } else {
            b.bit()?;
            match cfg {
                0..=2 => n_spec = 2,
                3 | 4 => n_spec = 3,
                5 => {
                    n_spec = b.u(2)? as u64 + 2;
                    if n_spec == 5 {
                        n_spec += b.vb(2)?;
                    }
                }
                _ => presentation_config_ext_info(b)?,
            }
        }
        const NSG: [i64; 5] = [2, 1, 2, 3, 2];
        p.n_sg = if single {
            1
        } else if cfg <= 4 {
            NSG[cfg as usize]
        } else if cfg == 5 {
            n_spec as i64
        } else {
            0
        };
        for _ in 0..n_spec {
            let g = sgi_specifier_t(b, t.as_deref_mut(), frf)?;
            if p.n_groups < MAX_PGROUPS {
                p.groups[p.n_groups] = g;
                p.n_groups += 1;
            }
            if g > *max_group {
                *max_group = g;
            }
        }
        b.bit()?;
        add_emdf = b.flag()?;
        p.b_alternative = b.bit()? as i32;
        p.b_pres_ndot = b.bit()? as i32;
        p.pres_substream = substream_index(b)?;
    }
    if add_emdf {
        let mut n = b.u(2)? as u64;
        if n == 0 {
            n = b.vb(2)? + 4;
        }
        for _ in 0..n {
            emdf_info(b)?;
        }
    }
    Ok(())
}

fn sub_tail(b: &mut Bits, present: bool, frf: i32, fs_index: i32, s: &mut TocSub) -> R<()> {
    s.sf_multiplier = -1;
    if fs_index == 1 && b.flag()? {
        s.sf_multiplier = b.bit()? as i32;
    }
    if b.flag()? && b.u(3)? == 7 {
        b.u(2)?;
    }
    if s.kind == 0 && (7..=10).contains(&s.channel_mode) {
        b.bit()?;
    }
    for i in 0..frf {
        let v = b.bit()? as i32;
        if i == 0 {
            s.ndot = v;
        }
    }
    s.index = if present { substream_index(b)? } else { -1 };
    Ok(())
}

fn note_cmode(t: &mut Toc, cm: i64) {
    if (t.n_cmodes as usize) < MAX_CMODES {
        t.cmodes[t.n_cmodes as usize] = cm;
    }
    if t.n_cmodes < 1 << 30 {
        t.n_cmodes += 1;
    }
}

fn info_chan(b: &mut Bits, present: bool, frf: i32, t: &mut Toc) -> R<TocSub> {
    let cm = channel_mode(b)?;
    let mut s = TocSub {
        kind: 0,
        channel_mode: cm,
        back4: 1,
        centre: 1,
        top: 3,
        ..Default::default()
    };
    note_cmode(t, cm);
    if (11..=14).contains(&cm) {
        s.back4 = b.bit()? as i32;
        s.centre = b.bit()? as i32;
        s.top = b.ui(2)?;
    }
    sub_tail(b, present, frf, t.fs_index, &mut s)?;
    Ok(s)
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

/// toc.obj_assignment: the type of each of n_signals signals (types: its length kept).
fn obj_assignment(b: &mut Bits, n_signals: i64, types: &mut [i8]) -> R<()> {
    const BED: [&[i8]; 8] = [
        &[0, 1],
        &[0, 1, 2],
        &[0, 1, 2, 4, 5],
        &[0, 1, 2, 4, 5, 12, 13],
        &[0, 1, 2, 4, 5, 8, 9, 10, 11],
        &[0, 1, 2, 4, 5, 6, 7],
        &[0, 1, 2, 4, 5, 6, 7, 12, 13],
        &[0, 1, 2, 4, 5, 6, 7, 8, 9, 10, 11],
    ];
    let max = types.len() as i64;
    let mut n: i64 = 0;
    let put = |types: &mut [i8], v: i8, n: &mut i64| {
        if *n < max {
            types[*n as usize] = v;
        }
        *n += 1;
    };
    if !b.flag()? {
        if b.flag()? {
            let c = b.ui(3)?;
            if c > 5 {
                return Err(b.eof_code);
            }
            for _ in 0..ISF_N[c as usize] {
                put(types, OBJ_ISF, &mut n);
            }
        } else if b.flag()? {
            let c = b.u(3)? as usize;
            for i in 0..BED_AJOC_N[c] as usize {
                put(types, BED[c][i], &mut n);
            }
        } else if b.flag()? {
            if b.flag()? {
                let fl = b.u(17)?;
                for i in 0..17 {
                    if (fl >> (16 - i)) & 1 != 0 && i != 3 && i != 16 {
                        put(types, NONSTD[i as usize], &mut n);
                    }
                }
            } else {
                let fl = b.u(10)?;
                for i in 0..10 {
                    if (fl >> (9 - i)) & 1 != 0 && i != 2 && i != 9 {
                        put(types, STD[i as usize][0], &mut n);
                        if STD[i as usize][1] >= 0 {
                            put(types, STD[i as usize][1], &mut n);
                        }
                    }
                }
            }
        } else {
            let mut n_bed = 1;
            if n_signals > 1 {
                let mut nb = 0;
                while (1i64 << nb) < n_signals {
                    nb += 1;
                }
                n_bed = b.u(nb)? as i64 + 1;
            }
            for _ in 0..n_bed {
                let v = b.u(4)?;
                if v != 3 {
                    put(types, NONSTD[v as usize], &mut n);
                }
            }
        }
    }
    while n < n_signals && n < max {
        types[n as usize] = OBJ_DYN;
        n += 1;
    }
    Ok(())
}

pub(crate) fn oamd_common_data(b: &mut Bits) -> R<()> {
    if b.bit()? == 0 {
        b.u(5)?;
    }
    b.bit()?;
    if b.flag()? {
        let mut n = b.u(1)? as u64 + 1;
        if n == 2 {
            n += b.vb(2)?;
        }
        if n > b.nbits as u64 {
            return Err(b.eof_code);
        }
        b.skip((8 * n) as usize)?;
    }
    Ok(())
}

fn info_ajoc(b: &mut Bits, present: bool, frf: i32, t: &Toc) -> R<TocSub> {
    let mut s = TocSub {
        kind: 1,
        channel_mode: -1,
        ..Default::default()
    };
    s.lfe = b.bit()? as i32;
    s.static_dmx = b.bit()? as i32;
    if s.static_dmx == 0 {
        let n = b.u(4)? as i64 + 1;
        s.n_dmx = n as i32;
        obj_assignment(b, n, &mut s.dmx_type)?;
    } else {
        s.n_dmx = 5;
        s.dmx_type[..5].copy_from_slice(&[0, 1, 2, 4, 5]);
    }
    if b.flag()? {
        oamd_common_data(b)?;
    }
    let mut n = b.u(4)? as u64 + 1;
    if n == 16 {
        n += b.vb(3)?;
    }
    s.n_umx = n.min(1000) as i64;
    let nu = s.n_umx;
    obj_assignment(b, nu, &mut s.umx_type)?;
    sub_tail(b, present, frf, t.fs_index, &mut s)?;
    Ok(s)
}

const OBJ_NONSTD: [i8; 17] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15, 3];
const OBJ_STD: [[i8; 2]; 10] = STD;

fn info_obj(b: &mut Bits, present: bool, frf: i32, t: &Toc) -> R<TocSub> {
    const NOBJ: [i32; 6] = [0, 1, 2, 3, 5, 7];
    const BED: [&[i8]; 8] = [
        &[0, 1],
        &[0, 1, 2],
        &[0, 1, 2, 3, 4, 5],
        &[0, 1, 2, 3, 4, 5, 12, 13],
        &[0, 1, 2, 3, 4, 5, 8, 9, 10, 11],
        &[0, 1, 2, 3, 4, 5, 6, 7],
        &[0, 1, 2, 3, 4, 5, 6, 7, 12, 13],
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
    ];
    let mut s = TocSub {
        kind: 2,
        channel_mode: -1,
        n_assign: -1,
        ..Default::default()
    };
    let code = b.ui(3)?;
    if code > 5 {
        return Err(b.eof_code);
    }
    s.n_objects = NOBJ[code as usize];
    if b.flag()? {
        s.objects = 0;
        s.dyn_lfe = b.bit()? as i32;
    } else if b.flag()? {
        s.objects = 1;
        if b.flag()? {
            s.n_assign = 0;
            let push = |s: &mut TocSub, v: i8| {
                s.assign[s.n_assign as usize] = v;
                s.n_assign += 1;
            };
            if b.flag()? {
                let c = b.u(3)? as usize;
                for &v in BED[c] {
                    push(&mut s, v);
                }
            } else if b.flag()? {
                let fl = b.u(17)?;
                for i in 0..17 {
                    if (fl >> (16 - i)) & 1 != 0 {
                        push(&mut s, OBJ_NONSTD[i as usize]);
                    }
                }
            } else {
                let fl = b.u(10)?;
                for i in 0..10 {
                    if (fl >> (9 - i)) & 1 != 0 {
                        push(&mut s, OBJ_STD[i as usize][0]);
                        if OBJ_STD[i as usize][1] >= 0 {
                            push(&mut s, OBJ_STD[i as usize][1]);
                        }
                    }
                }
            }
        }
    } else if b.flag()? {
        s.objects = 2;
        if b.flag()? {
            let c = b.ui(3)?;
            if c > 5 {
                return Err(b.eof_code);
            }
            s.isf_cfg = c;
            s.n_assign = ISF_N[c as usize];
            for i in 0..ISF_N[c as usize] {
                s.assign[i as usize] = obj_isf_i(i);
            }
        }
    } else {
        s.objects = 3;
        let n = b.u(4)? as usize;
        b.skip(8 * n)?;
    }
    sub_tail(b, present, frf, t.fs_index, &mut s)?;
    Ok(s)
}

/// toc.obj_split: each direct-coded substream's objects, the group's.
fn obj_split(g: &mut TocGroup) {
    let mut pend = [0i8; 32];
    let mut np = 0usize;
    let mut isf_cfg = 0;
    g.n_obj = 0;
    g.bed_mask = 0;
    for j in 0..g.n_subs {
        let s = &g.subs[j];
        if s.kind == 2 && s.objects == 1 {
            for i in 0..s.n_assign.max(0) as usize {
                g.bed_mask |= 1u32.wrapping_shl(s.assign[i] as u32);
            }
        }
    }
    fn puto(g: &mut TocGroup, t: i8, l: u8, a: u8) {
        if g.n_obj < 64 {
            let i = g.n_obj as usize;
            g.obj_type[i] = t;
            g.obj_lfe[i] = l;
            g.obj_ajoc[i] = a;
        }
        g.n_obj += 1;
    }
    fn own(s: &mut TocSub, t: i8) {
        if s.n_types < 8 {
            s.types[s.n_types as usize] = t;
        }
        s.n_types += 1;
    }
    for j in 0..g.n_subs {
        let mut s = g.subs[j];
        let n = s.n_objects;
        let mut k = 0;
        if s.kind == 1 {
            let m = s.n_umx + if s.lfe != 0 { 1 } else { 0 };
            for _ in 0..m {
                puto(g, OBJ_DYN, 0, 1);
            }
            continue;
        }
        if s.kind != 2 {
            continue;
        }
        s.n_types = 0;
        if s.objects == 0 {
            if s.dyn_lfe != 0 {
                own(&mut s, RN_LFE as i8);
            }
            for _ in 0..n {
                own(&mut s, OBJ_DYN);
            }
        } else if s.objects == 1 || s.objects == 2 {
            let mut rest = [0i8; 32];
            let mut nr = 0;
            let mut lfe_taken = false;
            if s.n_assign >= 0 {
                np = s.n_assign as usize;
                pend[..np].copy_from_slice(&s.assign[..np]);
                if s.objects == 2 {
                    isf_cfg = s.isf_cfg;
                }
            }
            for &t in pend.iter().take(np) {
                let is_lfe = t as i32 == RN_LFE as i32;
                if is_lfe && !lfe_taken {
                    own(&mut s, t);
                    lfe_taken = true;
                } else if !is_lfe && k < n {
                    own(&mut s, t);
                    k += 1;
                } else {
                    rest[nr] = t;
                    nr += 1;
                }
            }
            pend[..nr].copy_from_slice(&rest[..nr]);
            np = nr;
            while k < n {
                own(&mut s, OBJ_DYN);
                k += 1;
            }
            if s.objects == 2 {
                s.isf_cfg = isf_cfg;
            }
        } else {
            for _ in 0..n {
                own(&mut s, OBJ_DYN);
            }
        }
        if s.n_types > 8 {
            s.n_types = 8;
        }
        s.lfe = 0;
        for i in 0..s.n_types as usize {
            if s.types[i] as i32 == RN_LFE as i32 {
                s.lfe = 1;
            }
        }
        s.oamd_offset = g.n_obj;
        s.obj_bed = g.bed_mask;
        for i in 0..s.n_types as usize {
            let t = s.types[i];
            puto(
                g,
                if t <= obj_isf_i(0) { OBJ_ISF } else { t },
                (t as i32 == RN_LFE as i32) as u8,
                0,
            );
        }
        g.subs[j] = s;
    }
}

fn substream_group_info(b: &mut Bits, frf: i32, t: &mut Toc) -> R<TocGroup> {
    let present = b.flag()?;
    let hsf = b.flag()?;
    let single = b.flag()?;
    let mut g = TocGroup {
        substreams_present: present as i32,
        hsf_ext: hsf as i32,
        content_classifier: -1,
        ..Default::default()
    };
    let n_lf: u64 = if single {
        1
    } else {
        let mut n = b.u(2)? as u64 + 2;
        if n == 5 {
            n += b.vb(2)?;
        }
        n
    };
    g.n_subs_all = n_lf.min(1_000_000) as i64;
    g.channel_coded = b.bit()? as i32;
    if g.channel_coded == 0 {
        g.oamd_index = -1;
        if b.flag()? {
            g.has_oamd = 1;
            g.oamd_ndot = b.bit()? as i32;
            if present {
                g.oamd_index = substream_index(b)?;
            }
        }
    }
    for _ in 0..n_lf {
        let s = if g.channel_coded != 0 {
            let sv = if t.bitstream_version == 1 {
                b.bit()? as i32
            } else {
                1
            };
            let mut s = info_chan(b, present, frf, t)?;
            s.sus_ver = sv;
            s
        } else if b.flag()? {
            info_ajoc(b, present, frf, t)?
        } else {
            info_obj(b, present, frf, t)?
        };
        if hsf && present {
            substream_index(b)?;
        }
        if g.n_subs < MAX_GSUBS {
            g.subs[g.n_subs] = s;
            g.n_subs += 1;
        }
    }
    if g.channel_coded == 0 {
        obj_split(&mut g);
    }
    if b.flag()? {
        content_type(b, &mut g)?;
    }
    Ok(g)
}

/// ac4_substream_info (TS 103 190-1 Table 9): bitstream_version 0 / 1, a substream group of its own.
fn substream_info_v0(b: &mut Bits, frf: i32, t: &mut Toc) -> R<TocGroup> {
    let cm = channel_mode(b)?;
    let mut g = TocGroup {
        substreams_present: 1,
        channel_coded: 1,
        content_classifier: -1,
        n_subs: 1,
        n_subs_all: 1,
        ..Default::default()
    };
    let mut s = TocSub {
        kind: 0,
        channel_mode: cm,
        ..Default::default()
    };
    note_cmode(t, cm);
    s.sf_multiplier = -1;
    if t.fs_index == 1 && b.flag()? {
        s.sf_multiplier = b.bit()? as i32;
    }
    if b.flag()? && b.u(3)? == 7 {
        b.u(2)?;
    }
    if (7..=10).contains(&cm) {
        b.bit()?;
    }
    if b.flag()? {
        content_type(b, &mut g)?;
    }
    for i in 0..frf {
        let v = b.bit()? as i32;
        if i == 0 {
            s.ndot = v;
        }
    }
    s.index = substream_index(b)?;
    g.subs[0] = s;
    Ok(g)
}

fn presentation_info_v0(
    b: &mut Bits,
    fri: i32,
    frf_out: &mut i32,
    multi: &mut i32,
    t: &mut Toc,
    p: &mut TocPres,
) -> R<()> {
    const NSUB: [i32; 6] = [2, 2, 2, 3, 3, 1];
    let single = b.flag()?;
    let mut cfg: u64 = 0;
    *p = TocPres::new();
    p.v0 = 1;
    if !single {
        cfg = b.u(3)? as u64;
        if cfg == 7 {
            cfg += b.vb(2)?;
        }
        p.config = cfg.min(1000) as i32;
    }
    while b.flag()? {
        p.version += 1;
    }
    let add_emdf;
    if !single && cfg == 6 {
        add_emdf = true;
    } else {
        let mut hsf = false;
        p.md_compat = b.ui(3)?;
        if b.flag()? {
            p.presentation_id = b.vb(2)? as i64;
        }
        let frf = frame_rate_multiply_info(b, fri)?;
        *frf_out = frf;
        if frf != 1 {
            *multi = 1;
        }
        emdf_info(b)?;
        let n = if single {
            1
        } else if cfg <= 5 {
            NSUB[cfg as usize]
        } else {
            0
        };
        if !single {
            hsf = b.flag()?;
        }
        if !single && cfg == 7 && t.bitstream_version == 1 {
            let mut nskip = b.u(5)? as u64;
            let mut mg = -1i64;
            let mut frf1 = 1;
            if b.flag()? {
                nskip += b.vb(2)? << 5;
            }
            let p0 = b.p;
            presentation_v1_info_t(b, fri, &mut frf1, multi, p, &mut mg, Some(t))?;
            *frf_out = frf1;
            let mut nread = b.p - p0;
            if nread % 8 != 0 {
                b.skip(8 - nread % 8)?;
                nread += 8 - nread % 8;
            }
            if (nread / 8) as u64 > nskip {
                return Err(b.eof_code);
            }
            nskip -= (nread / 8) as u64;
            if nskip > b.nbits as u64 {
                return Err(b.eof_code);
            }
            b.skip((8 * nskip) as usize)?;
            b.bit()?;
            if b.flag()? {
                let mut k = b.u(2)? as u64;
                if k == 0 {
                    k = b.vb(2)? + 4;
                }
                for _ in 0..k {
                    emdf_info(b)?;
                }
            }
            return Ok(());
        }
        if !single && cfg > 5 {
            presentation_config_ext_info(b)?;
        }
        for i in 0..n {
            let mut g = substream_info_v0(b, frf, t)?;
            if i == 0 && hsf {
                substream_index(b)?;
                g.hsf_ext = 1;
            }
            if p.n_groups < MAX_PGROUPS {
                p.groups[p.n_groups] = t.n_groups_all;
                p.n_groups += 1;
            }
            if t.groups.len() < MAX_GROUPS {
                t.groups.push(g);
            }
            t.n_groups_all += 1;
        }
        p.n_sg = n as i64;
        b.bit()?;
        add_emdf = b.flag()?;
    }
    if add_emdf {
        let mut n = b.u(2)? as u64;
        if n == 0 {
            n = b.vb(2)? + 4;
        }
        for _ in 0..n {
            emdf_info(b)?;
        }
    }
    Ok(())
}

/// Parse the TOC into t (cleared first; partly filled on failure, as the C).
pub fn parse(b: &mut Bits, t: &mut Toc) -> R<()> {
    *t = Toc {
        sequence_counter: -1,
        ..Default::default()
    };
    let mut max_group: i64 = -1;
    let mut frf = 1;
    let mut bv = b.u(2)? as u64;
    if bv == 3 {
        bv += b.vb(2)?;
    }
    t.bitstream_version = bv.min(1000) as i32;
    t.sequence_counter = b.ui(10)?;
    if b.flag()? && b.u(3)? > 0 {
        b.u(2)?;
    }
    t.fs_index = b.bit()? as i32;
    let fri = b.ui(4)?;
    t.frame_rate_index = fri;
    t.b_iframe_global = b.bit()? as i32;
    let n_pres: u64 = if b.flag()? {
        1
    } else if b.flag()? {
        b.vb(2)? + 2
    } else {
        0
    };
    t.n_presentations = n_pres as i64;
    if b.flag()? {
        let mut pb = b.u(5)? as u64 + 1;
        if pb == 0x20 {
            pb += b.vb(3)?;
        }
        t.payload_base = pb as i64;
    }
    let mut multi = 0;
    if bv <= 1 {
        for _ in 0..n_pres {
            let mut p = TocPres::new();
            let r = presentation_info_v0(b, fri, &mut frf, &mut multi, t, &mut p);
            t.rate_multi = multi;
            r?;
            if t.pres.len() < MAX_PRES {
                t.pres.push(p);
            }
        }
    } else {
        if b.flag()? {
            b.u(16)?;
            if b.flag()? {
                b.skip(128)?;
            }
        }
        for _ in 0..n_pres {
            let mut p = TocPres::new();
            let r =
                presentation_v1_info_t(b, fri, &mut frf, &mut multi, &mut p, &mut max_group, None);
            t.rate_multi = multi;
            r?;
            if t.pres.len() < MAX_PRES {
                t.pres.push(p);
            }
        }
        t.n_groups_all = max_group + 1;
        for _ in 0..(max_group + 1) as u64 {
            let g = substream_group_info(b, frf, t)?;
            if t.groups.len() < MAX_GROUPS {
                t.groups.push(g);
            }
        }
    }
    t.rate_multi = multi;
    let mut n_sub = b.u(2)? as u64;
    if n_sub == 0 {
        n_sub = b.vb(2)? + 4;
    }
    t.n_substreams = n_sub as i64;
    let size_present = if n_sub == 1 { b.flag()? } else { true };
    t.sizes_min = -1;
    if size_present {
        for i in 0..n_sub {
            let more = b.flag()?;
            let mut s = b.u(10)? as u64;
            if more {
                s += b.vb(2)? << 10;
            }
            if (i as usize) < MAX_SIZES {
                t.sizes[i as usize] = s as i64;
            }
            t.sizes_sum += s as f64;
            if t.sizes_min < 0 || (s as i64) < t.sizes_min {
                t.sizes_min = s as i64;
            }
        }
        t.n_sizes = n_sub.min(1_000_000) as i32;
    }
    b.align();
    t.toc_bytes = b.p / 8;
    if !size_present {
        let r = (b.nbits / 8) as f64 - t.toc_bytes as f64 - t.payload_base as f64;
        t.sizes[0] = if r > 0.0 { r as i64 } else { 0 };
        t.sizes_sum = t.sizes[0] as f64;
        t.sizes_min = t.sizes[0];
        t.n_sizes = 1;
    }
    Ok(())
}

/// toc.audio_substreams: the channel-coded (or direct object) substreams of presentation pi without a dialogue
/// enhancement group; with none, its A-JOC substreams. Returns (substream, group index) pairs, at most max.
pub fn audio_substreams(t: &Toc, pi: i32, max: usize) -> Vec<(TocSub, i64)> {
    let mut out = Vec::new();
    if pi < 0 || pi as usize >= t.pres.len() {
        return out;
    }
    let p = &t.pres[pi as usize];
    let de = if (p.config == 1 || p.config == 4) && p.n_groups > 1 {
        p.groups[1]
    } else {
        -1
    };
    for pass in 0..2 {
        for k in 0..p.n_groups {
            let gi = p.groups[k];
            if gi < 0 || gi >= t.groups.len() as i64 || gi == de {
                continue;
            }
            let g = &t.groups[gi as usize];
            for s in &g.subs[..g.n_subs] {
                let kind_ok = if pass == 0 {
                    s.kind == 0 || s.kind == 2
                } else {
                    s.kind == 1
                };
                if kind_ok
                    && s.index >= 0
                    && s.index < t.n_sizes as i64
                    && s.index < MAX_SIZES as i64
                    && out.len() < max
                {
                    out.push((*s, gi));
                }
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

/// The audio substream decoded for presentation pi, or None.
pub fn audio_substream(t: &Toc, pi: i32) -> Option<TocSub> {
    audio_substreams(t, pi, 1).first().map(|x| x.0)
}

/// toc.substream_type: 0 main / M&E, 1 dialogue, 2 associated, 3 DE.
pub fn substream_type(t: &Toc, pi: i32, gi: i64) -> i32 {
    const CFG: [[i32; 3]; 5] = [[0, 1, 1], [0, 3, 3], [0, 2, 2], [0, 1, 2], [0, 3, 2]];
    const CLS: [i32; 8] = [0, 0, 2, 2, 1, 2, 0, 0];
    let p = &t.pres[pi as usize];
    if p.config < 0 {
        return 0;
    }
    let pos = p.groups[..p.n_groups]
        .iter()
        .position(|&g| g == gi)
        .unwrap_or(0);
    if p.config <= 4 {
        return CFG[p.config as usize][pos.min(2)];
    }
    if gi >= 0 && (gi as usize) < t.groups.len() && t.groups[gi as usize].content_classifier >= 0 {
        return CLS[(t.groups[gi as usize].content_classifier & 7) as usize];
    }
    0
}

pub fn pres_language(t: &Toc, pi: usize) -> Option<&str> {
    let p = &t.pres[pi];
    for &gi in &p.groups[..p.n_groups] {
        if gi >= 0 && (gi as usize) < t.groups.len() && !t.groups[gi as usize].language.is_empty() {
            return Some(&t.groups[gi as usize].language);
        }
    }
    None
}

fn pres_main(t: &Toc, pi: usize) -> bool {
    let p = &t.pres[pi];
    let mut any = false;
    for &gi in &p.groups[..p.n_groups] {
        if gi < 0 || gi as usize >= t.groups.len() {
            continue;
        }
        let c = t.groups[gi as usize].content_classifier;
        if c == 0 {
            return true;
        }
        if c >= 0 {
            any = true;
        }
    }
    !any
}

fn lang_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    loop {
        let ca = match a.get(i) {
            None | Some(b'-') => 0,
            Some(c) => c | 0x20,
        };
        let cb = match b.get(i) {
            None | Some(b'-') => 0,
            Some(c) => c | 0x20,
        };
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}

/// Presentation choice: index >= 0 by position, id >= 0 by presentation_id; else the first enabled presentation
/// with a decodable audio substream, preferring the language, then "complete main" content. -> index or -1.
pub fn choose(t: &Toc, index: i32, id: i64, language: &str) -> i32 {
    let np = t.pres.len();
    if index >= 0 {
        return if (index as usize) < np { index } else { -1 };
    }
    if id >= 0 {
        return t
            .pres
            .iter()
            .position(|p| p.presentation_id == id)
            .map_or(-1, |i| i as i32);
    }
    for pass in 0..4 {
        let want_lang = pass < 2;
        let want_main = pass == 0 || pass == 2;
        if want_lang && language.is_empty() {
            continue;
        }
        let cand = |pi: usize| t.pres[pi].enabled != 0 && audio_substream(t, pi as i32).is_some();
        if want_lang {
            let hit = (0..np)
                .any(|pi| cand(pi) && pres_language(t, pi).is_some_and(|l| lang_eq(l, language)));
            if !hit {
                continue;
            }
        }
        for pi in 0..np {
            if !cand(pi) {
                continue;
            }
            if want_lang && !pres_language(t, pi).is_some_and(|l| lang_eq(l, language)) {
                continue;
            }
            if want_main && !pres_main(t, pi) {
                continue;
            }
            return pi as i32;
        }
    }
    -1
}
