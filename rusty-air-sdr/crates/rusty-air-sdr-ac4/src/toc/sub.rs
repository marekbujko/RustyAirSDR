// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub const fn obj_isf_i(i: i32) -> i8 {
    (-10 - i) as i8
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

impl TocPres {
    pub(super) fn new() -> TocPres {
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

pub(super) fn content_type(b: &mut Bits, g: &mut TocGroup) -> R<()> {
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

pub(super) fn emdf_info(b: &mut Bits) -> R<()> {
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

pub(super) fn frame_rate_multiply_info(b: &mut Bits, fri: i32) -> R<i32> {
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

pub(super) fn frame_rate_fractions_info(b: &mut Bits, fri: i32, frf: i32) -> R<i32> {
    if (5..=9).contains(&fri) && frf == 1 {
        if b.flag()? {
            return Ok(2);
        }
    } else if (10..=12).contains(&fri) && b.flag()? {
        return Ok(if b.flag()? { 4 } else { 2 });
    }
    Ok(1)
}

pub(super) fn sgi_specifier_t(b: &mut Bits, t: Option<&mut Toc>, frf: i32) -> R<i64> {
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

pub(super) fn substream_index(b: &mut Bits) -> R<i64> {
    let mut i = b.u(2)? as u64;
    if i == 3 {
        i += b.vb(2)?;
    }
    Ok(i.min(1_000_000) as i64)
}

pub(super) fn presentation_config_ext_info(b: &mut Bits) -> R<()> {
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
pub(super) fn presentation_v1_info_t(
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

pub(super) fn sub_tail(
    b: &mut Bits,
    present: bool,
    frf: i32,
    fs_index: i32,
    s: &mut TocSub,
) -> R<()> {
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

pub(super) fn note_cmode(t: &mut Toc, cm: i64) {
    if (t.n_cmodes as usize) < MAX_CMODES {
        t.cmodes[t.n_cmodes as usize] = cm;
    }
    if t.n_cmodes < 1 << 30 {
        t.n_cmodes += 1;
    }
}

pub(super) fn info_chan(b: &mut Bits, present: bool, frf: i32, t: &mut Toc) -> R<TocSub> {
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

/// toc.obj_assignment: the type of each of n_signals signals (types: its length kept).
pub(super) fn obj_assignment(b: &mut Bits, n_signals: i64, types: &mut [i8]) -> R<()> {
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
