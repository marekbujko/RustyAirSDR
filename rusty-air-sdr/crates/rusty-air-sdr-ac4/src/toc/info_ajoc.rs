// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub(super) fn info_ajoc(b: &mut Bits, present: bool, frf: i32, t: &Toc) -> R<TocSub> {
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

pub(super) fn info_obj(b: &mut Bits, present: bool, frf: i32, t: &Toc) -> R<TocSub> {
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
pub(super) fn obj_split(g: &mut TocGroup) {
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

pub(super) fn substream_group_info(b: &mut Bits, frf: i32, t: &mut Toc) -> R<TocGroup> {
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
pub(super) fn substream_info_v0(b: &mut Bits, frf: i32, t: &mut Toc) -> R<TocGroup> {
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

pub(super) fn presentation_info_v0(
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
