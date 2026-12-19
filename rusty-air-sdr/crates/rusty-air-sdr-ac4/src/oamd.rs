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

impl Default for Obj {
    fn default() -> Self {
        let mut o = Obj {
            gain: f64::NEG_INFINITY,
            priority: 0.0,
            active: false,
            px: 0,
            py: 0,
            pz: 0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            zone_mask: 0,
        };
        default_render(&mut o);
        o
    }
}

fn default_render(o: &mut Obj) {
    o.px = 31;
    o.py = 31;
    o.pz = 0;
    o.x = 0.5;
    o.y = 0.5;
    o.z = 0.0;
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

impl Default for ObjState {
    fn default() -> Self {
        ObjState {
            init: false,
            blocks: 0,
            n_dlg: 0,
            n_grp: 0,
            dmx: [Obj::zeroed(); 17],
            umx: vec![Obj::zeroed(); 65],
            dt: OamdTiming::default(),
            ut: OamdTiming::default(),
            qd: vec![[[0; 23]; AJOC_ND]; AJOC_NU],
            qw: vec![[[0; 23]; AJOC_ND]; AJOC_NU],
            nd_: vec![[0; AJOC_ND]; AJOC_NU],
            nw_: vec![[0; AJOC_ND]; AJOC_NU],
        }
    }
}

impl Obj {
    /// All zero (the C's memset state, before ac4_obj_init).
    pub const fn zeroed() -> Obj {
        Obj {
            gain: 0.0,
            priority: 0.0,
            active: false,
            px: 0,
            py: 0,
            pz: 0,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            zone_mask: 0,
        }
    }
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

impl Default for AjocFrame {
    fn default() -> Self {
        AjocFrame {
            nd: 0,
            en: [0; AJOC_ND],
            ndp: 0,
            start: [0; 3],
            ramp: [0; 3],
            present: [0; AJOC_NU],
            nb: [0; AJOC_NU],
            qs: [0; AJOC_NU],
            q: vec![vec![[[0; 23]; 2 * AJOC_ND]; AJOC_NU]; 3],
            n_dev: 0,
            n_uev: 0,
            dev: [[0; 2]; OAMD_NB],
            uev: [[0; 2]; OAMD_NB],
            dblk: vec![[Obj::zeroed(); 17]; OAMD_NB],
            ublk: vec![vec![Obj::zeroed(); 65]; OAMD_NB],
        }
    }
}

fn clip3i(lo: i32, hi: i32, v: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

fn clip3d(lo: f64, hi: f64, v: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

fn set_pos(o: &mut Obj, px: i32, py: i32, pz: i32, ext: &[i32; 3]) {
    let ex = clip3i(-2, 2, ext[0]);
    let ey = clip3i(-2, 2, ext[1]);
    let ez = clip3i(-2, 2, ext[2]);
    o.px = px;
    o.py = py;
    o.pz = pz;
    o.x = clip3d(
        0.0,
        1.0,
        clip3i(0, 62, px) as f64 / 62.0 + ex as f64 / (62 * 5) as f64,
    );
    o.y = clip3d(
        0.0,
        1.0,
        clip3i(0, 62, py) as f64 / 62.0 + ey as f64 / (62 * 5) as f64,
    );
    o.z = clip3d(
        -1.0,
        1.0,
        clip3i(-15, 15, pz) as f64 / 15.0 + ez as f64 / (15 * 5) as f64,
    );
}

fn s3(v: u32) -> i32 {
    if v >= 4 { v as i32 - 8 } else { v as i32 }
}

fn oamd_timing_data(b: &mut Bits, t: &mut OamdTiming) -> R<i32> {
    const TAB: [i32; 16] = [
        32, 64, 128, 256, 320, 480, 1000, 1001, 1024, 1600, 1601, 1602, 1920, 2000, 2002, 2048,
    ];
    let mut so = 0;
    if b.flag()? {
        if b.bit()? == 0 {
            if b.bit()? == 0 {
                so = 16;
            } else {
                so = if b.bit()? == 0 { 8 } else { 24 };
            }
        } else {
            so = b.u(5)? as i32;
        }
    }
    let nb = b.u(3)? as i32;
    t.has = true;
    t.sample_offset = so;
    t.n = nb;
    for i in 0..nb as usize {
        t.off[i] = b.u(6)? as i32;
        let rc = b.u(2)?;
        if rc == 3 {
            if b.flag()? {
                t.ramp[i] = TAB[b.u(4)? as usize];
            } else {
                t.ramp[i] = b.u(11)? as i32;
            }
        } else {
            t.ramp[i] = match rc {
                0 => 0,
                1 => 512,
                _ => 1536,
            };
        }
    }
    Ok(nb)
}

fn block_updates(t: &OamdTiming, n: usize, ev: &mut [[i32; 2]; OAMD_NB]) {
    for k in 0..n {
        if !t.has || k as i32 >= t.n {
            ev[k][0] = if t.has { t.sample_offset } else { 0 };
            ev[k][1] = 0;
        } else {
            ev[k][0] = t.sample_offset + 32 * t.off[k];
            ev[k][1] = t.ramp[k];
        }
    }
}

fn object_basic_info(b: &mut Bits, o: &mut Obj) -> R<()> {
    if b.flag()? {
        o.gain = 0.0;
        o.priority = 1.0;
        return Ok(());
    }
    let md = if b.bit()? == 0 {
        0
    } else if b.bit()? == 0 {
        2
    } else {
        3
    };
    if md == 0 || md == 2 {
        if b.bit()? == 0 {
            let v = b.u(6)? as i32;
            o.gain = (if v <= 14 { 15 - v } else { 14 - v }) as f64;
        } else if b.bit()? == 0 {
            o.gain = f64::NEG_INFINITY;
        }
    } else {
        o.gain = 0.0;
    }
    o.priority = if md == 2 || md == 3 {
        b.u(5)? as f64 / 31.0
    } else {
        1.0
    };
    Ok(())
}

fn object_render_info(b: &mut Bits, o: &mut Obj, all_new: bool, no_delta: bool) -> R<()> {
    let (other, zone, pos) = if all_new {
        (true, true, true)
    } else {
        (b.flag()?, b.flag()?, b.flag()?)
    };
    const Z: [i32; 3] = [0, 0, 0];
    if pos {
        let diff = if no_delta { false } else { b.flag()? };
        if diff {
            let dx = s3(b.u(3)?);
            let dy = s3(b.u(3)?);
            let dz = s3(b.u(3)?);
            let (px, py, pz) = (
                clip3i(0, 62, o.px + dx),
                clip3i(0, 62, o.py + dy),
                clip3i(-15, 15, o.pz + dz),
            );
            set_pos(o, px, py, pz, &Z);
        } else {
            let px = b.u(6)? as i32;
            let py = b.u(6)? as i32;
            let sign = if b.flag()? { 1 } else { -1 };
            let pz = b.u(4)? as i32;
            set_pos(o, px, py, sign * pz, &Z);
        }
    }
    if zone && b.bit()? == 0 && b.u(3)? & 4 != 0 {
        o.zone_mask = b.u(3)? as i32;
    }
    if other && b.bit()? == 0 {
        let m = b.u(4)?;
        if m & 1 != 0 {
            if b.bit()? == 0 {
                b.u(5)?;
            } else {
                b.u(5)?;
                b.u(5)?;
                b.u(5)?;
            }
        }
        if m & 2 != 0 {
            b.u(3)?;
            b.u(2)?;
        }
        if m & 4 != 0 && b.bit()? == 0 {
            b.u(4)?;
        }
        if m & 8 != 0 {
            let dm = b.u(2)?;
            if dm == 0 {
                b.u(2)?;
            } else if dm & 2 != 0 {
                b.u(6)?;
            }
        }
    }
    Ok(())
}

fn ext_prec_pos(b: &mut Bits) -> R<[i32; 3]> {
    const EP: [i32; 4] = [1, 2, -1, -2];
    let pres = b.u(3)?;
    let mut e = [0i32; 3];
    if pres & 4 != 0 {
        e[0] = EP[b.u(2)? as usize];
    }
    if pres & 2 != 0 {
        e[1] = EP[b.u(2)? as usize];
    }
    if pres & 1 != 0 {
        e[2] = EP[b.u(2)? as usize];
    }
    Ok(e)
}

fn object_info_block(b: &mut Bits, o: &mut Obj, no_delta: bool, dyn_: bool) -> R<()> {
    let not_active = b.flag()?;
    o.active = !not_active;
    let basic = if not_active {
        0
    } else if no_delta {
        1
    } else if b.flag()? {
        2
    } else {
        1
    };
    if basic == 1 {
        object_basic_info(b, o)?;
    } else if basic == 0 {
        o.gain = f64::NEG_INFINITY;
        o.priority = 0.0;
    }
    let render = if not_active {
        0
    } else if dyn_ {
        if no_delta {
            1
        } else if b.flag()? {
            2
        } else if b.flag()? {
            3
        } else {
            1
        }
    } else {
        0
    };
    if render == 1 || render == 3 {
        object_render_info(b, o, render == 1, no_delta)?;
    } else if render == 0 {
        default_render(o);
    }
    if b.flag()? {
        let size = b.u(4)? as usize + 1;
        let p0 = b.p;
        b.bit()?;
        if !not_active && dyn_ && b.flag()? {
            let e = ext_prec_pos(b)?;
            let (px, py, pz) = (o.px, o.py, o.pz);
            set_pos(o, px, py, pz, &e);
        }
        if b.flag()? {
            b.u(2)?;
            b.bit()?;
        }
        if b.p - p0 > 8 * size {
            return Err(e::ELEMENT_PARSE);
        }
        b.p = p0 + 8 * size;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn dyndata_single(
    b: &mut Bits,
    objs: &mut [Obj],
    n: usize,
    ty: &[i8],
    n_blocks: i32,
    ifr: bool,
    mut blk: impl FnMut(usize, usize, Obj),
) -> R<()> {
    for i in 0..n {
        let dyn_ = ty[i] == OBJ_DYN;
        for k in 0..n_blocks.max(0) as usize {
            object_info_block(b, &mut objs[i], ifr && k == 0, dyn_)?;
            if k < OAMD_NB {
                blk(k, i, objs[i]);
            }
        }
    }
    Ok(())
}

fn ajoc_huff(
    b: &mut Bits,
    bk: &[Huff],
    wet: usize,
    fine: usize,
    nb: usize,
    dfonly: bool,
    v: &mut [i32; 23],
) -> R<i32> {
    let diff = if dfonly { 0 } else { b.bit()? as i32 };
    let h = &bk[6 * wet + 3 * fine..];
    if diff == 0 {
        v[0] = h[0].decode(b)?;
        for x in v.iter_mut().take(nb).skip(1) {
            *x = h[1].decode(b)?;
        }
    } else {
        let off = if wet == 1 {
            if fine == 1 { 40 } else { 20 }
        } else if fine == 1 {
            100
        } else {
            50
        };
        for x in v.iter_mut().take(nb) {
            *x = h[2].decode(b)? - off;
        }
    }
    Ok(diff)
}

#[allow(clippy::too_many_arguments)]
fn q_diff(
    sent: bool,
    diff: i32,
    v: &[i32; 23],
    nb: usize,
    nq: i32,
    prev: &mut [u8; 23],
    pn: &mut u8,
    q: &mut [u8; 23],
) {
    let mid = (nq - 1) / 2;
    if !sent {
        for x in q.iter_mut().take(nb) {
            *x = mid as u8;
        }
    } else if diff == 0 {
        let mut x = v[0].clamp(0, nq - 1);
        q[0] = x as u8;
        for i in 1..nb {
            x = x.wrapping_add(v[i]) % nq;
            if x < 0 {
                x += nq;
            }
            q[i] = x as u8;
        }
    } else {
        for i in 0..nb {
            let base = if *pn as usize == nb {
                prev[i] as i32
            } else {
                mid
            };
            let x = base + v[i];
            q[i] = (if x < 0 {
                0
            } else if x > nq - 1 {
                nq - 1
            } else {
                x
            }) as u8;
        }
    }
    prev[..nb].copy_from_slice(&q[..nb]);
    *pn = nb as u8;
}

fn ajoc_side(
    b: &mut Bits,
    bk: &[Huff],
    n_dmx: usize,
    n_umx: usize,
    st: &mut ObjState,
    fr: &mut AjocFrame,
) -> R<()> {
    const NB: [u8; 8] = [23, 15, 12, 9, 7, 5, 3, 1];
    let nd = b.u(3)? as usize;
    let mut ss = [0u8; AJOC_NU];
    let mut dryp = [[0u8; AJOC_ND]; AJOC_NU];
    let mut wetp = [[0u8; AJOC_ND]; AJOC_NU];
    fr.nd = nd as i32;
    for d in 0..nd {
        fr.en[d] = b.bit()? as i32;
    }
    for o in 0..n_umx {
        fr.present[o] = b.bit()? as u8;
    }
    let ndp = b.u(2)? as usize;
    fr.ndp = ndp as i32;
    for dp in 0..ndp {
        fr.start[dp] = b.u(5)? as i32;
        fr.ramp[dp] = b.u(6)? as i32 + 1;
    }
    for o in 0..n_umx {
        fr.nb[o] = 0;
        fr.qs[o] = 0;
        ss[o] = 0;
        for ch in 0..n_dmx {
            dryp[o][ch] = 1;
        }
        for d in 0..nd {
            wetp[o][d] = 1;
        }
        if ndp != 0 && fr.present[o] != 0 {
            fr.nb[o] = NB[b.u(3)? as usize];
            fr.qs[o] = b.bit()? as u8;
            ss[o] = b.bit()? as u8;
            if ss[o] != 0 {
                for ch in 0..n_dmx {
                    dryp[o][ch] = b.bit()? as u8;
                }
                for d in 0..nd {
                    wetp[o][d] = if fr.en[d] != 0 { b.bit()? as u8 } else { 0 };
                }
            }
        }
    }
    let nodt = b.flag()?;
    let mut v = [0i32; 23];
    for o in 0..n_umx {
        let nb = fr.nb[o] as usize;
        let qs = fr.qs[o] != 0;
        let nqd = if qs { 51 } else { 101 };
        let nqw = if qs { 21 } else { 41 };
        if fr.present[o] == 0 {
            continue;
        }
        for dp in 0..ndp {
            let dfonly = dp == 0 && nodt;
            let fine = if qs { 0 } else { 1 };
            for ch in 0..n_dmx {
                let sent = ss[o] == 0 || dryp[o][ch] != 0;
                let df = if sent {
                    ajoc_huff(b, bk, 0, fine, nb, dfonly, &mut v)?
                } else {
                    0
                };
                q_diff(
                    sent,
                    df,
                    &v,
                    nb,
                    nqd,
                    &mut st.qd[o][ch],
                    &mut st.nd_[o][ch],
                    &mut fr.q[dp][o][ch],
                );
            }
            for d in 0..nd {
                let sent = ss[o] == 0 || wetp[o][d] != 0;
                let df = if sent {
                    ajoc_huff(b, bk, 1, fine, nb, dfonly, &mut v)?
                } else {
                    0
                };
                q_diff(
                    sent,
                    df,
                    &v,
                    nb,
                    nqw,
                    &mut st.qw[o][d],
                    &mut st.nw_[o][d],
                    &mut fr.q[dp][o][AJOC_ND + d],
                );
            }
        }
    }
    Ok(())
}

fn dmx_de_data(b: &mut Bits, n_dmx: usize, n_umx: usize, st: &mut ObjState) -> R<()> {
    let cfg = b.flag()?;
    let keep = b.flag()?;
    if cfg {
        b.u(2)?;
        st.n_dlg = 0;
        for _ in 0..n_umx {
            if b.flag()? {
                st.n_dlg += 1;
            }
        }
    }
    if !keep {
        for _ in 0..st.n_dlg {
            for _ in 0..n_dmx {
                if b.flag()? && b.u(3)? != 7 {
                    b.bit()?;
                }
            }
        }
    }
    Ok(())
}

/// ajoc.input_order (Pseudocode 14a) -> pos[0 .. n_fb)
pub fn ajoc_input_order(n_fb: usize, pos: &mut [usize]) {
    if n_fb > 3 {
        let n_off = 2 + n_fb % 2;
        for i in 0..n_off {
            pos[i] = n_fb - n_off + i;
        }
        for i in 0..n_fb - n_off {
            pos[n_off + i] = i;
        }
    } else {
        for (i, p) in pos.iter_mut().enumerate().take(n_fb) {
            *p = i;
        }
    }
}

/// The rest of audio_data_ajoc after the downmix's A-SPX blocks; bk: the twelve AC4T_AJOC_BOOKS.
pub fn ajoc_tail(
    b: &mut Bits,
    bk: &[Huff],
    info: &TocSub,
    ifr: bool,
    st: &mut ObjState,
    fr: &mut AjocFrame,
) -> R<()> {
    let lfe = info.lfe != 0;
    let l = if lfe { 1 } else { 0 };
    let n_dmx = info.n_dmx as usize + l;
    let n_umx = info.n_umx as usize + l;
    let mut dt = [0i8; 17];
    let mut ut = [0i8; 65];
    for i in 0..n_dmx {
        dt[i] = if lfe && i == 0 {
            RN_LFE as i8
        } else {
            info.dmx_type[i - l]
        };
    }
    for i in 0..n_umx {
        ut[i] = if lfe && i == 0 {
            RN_LFE as i8
        } else {
            info.umx_type[i - l]
        };
    }
    if !st.init {
        st.dmx = [Obj::default(); 17];
        for o in st.umx.iter_mut() {
            *o = Obj::default();
        }
        st.blocks = 1;
        st.init = true;
    }
    fr.n_dev = 0;
    if info.static_dmx == 0 {
        if b.flag()? {
            st.blocks = oamd_timing_data(b, &mut st.dt)?;
        }
        let mut nb = st.blocks;
        let dblk = &mut fr.dblk;
        dyndata_single(b, &mut st.dmx, n_dmx, &dt, nb, ifr, |k, i, o| {
            dblk[k][i] = o
        })?;
        if nb > OAMD_NB as i32 {
            nb = OAMD_NB as i32;
        }
        block_updates(&st.dt, nb.max(0) as usize, &mut fr.dev);
        fr.n_dev = nb;
        if nb == 0 {
            fr.dblk[0] = st.dmx;
            fr.dev[0] = [0, 0];
            fr.n_dev = 1;
        }
        if b.flag()? {
            let bits = ((b.vb(3)? + 1) * 8) as usize;
            let p0 = b.p;
            if b.flag()? {
                b.u(3)?;
            }
            if b.p - p0 > bits {
                return Err(e::ELEMENT_PARSE);
            }
            b.p = p0 + bits;
        }
    }
    ajoc_side(b, bk, info.n_dmx as usize, info.n_umx as usize, st, fr)?;
    dmx_de_data(b, info.n_dmx as usize, info.n_umx as usize, st)?;
    if b.flag()? {
        st.blocks = oamd_timing_data(b, &mut st.ut)?;
    } else if b.flag()? {
        st.ut = st.dt;
    }
    let mut nb = st.blocks;
    let ublk = &mut fr.ublk;
    dyndata_single(b, &mut st.umx, n_umx, &ut, nb, ifr, |k, i, o| {
        ublk[k][i] = o
    })?;
    if nb > OAMD_NB as i32 {
        nb = OAMD_NB as i32;
    }
    block_updates(&st.ut, nb.max(0) as usize, &mut fr.uev);
    fr.n_uev = nb;
    if nb == 0 {
        fr.ublk[0].copy_from_slice(&st.umx);
        fr.uev[0] = [0, 0];
        fr.n_uev = 1;
    }
    Ok(())
}

/// elements.objs_tail: the oamd_substream of group g for its direct-coded substream s.
pub fn objs_tail(
    b: &mut Bits,
    g: &TocGroup,
    s: &TocSub,
    ndot: bool,
    alternative: bool,
    st: &mut ObjState,
    fr: &mut AjocFrame,
) -> R<()> {
    let n = g.n_obj;
    let k0 = s.oamd_offset;
    let nk = s.n_types;
    if n > 64 || k0 + nk > n || nk > 17 {
        return Err(e::ELEMENT_PARSE);
    }
    if !st.init {
        for o in st.umx.iter_mut() {
            *o = Obj::default();
        }
        st.blocks = 1;
        st.n_grp = n;
        st.init = true;
    }
    if st.n_grp != n {
        return Err(e::ELEMENT_PARSE);
    }
    if b.flag()? {
        oamd_common_data(b)?;
    }
    if b.flag()? {
        st.blocks = oamd_timing_data(b, &mut st.dt)?;
    }
    let mut nb = st.blocks;
    let (n, k0, nk) = (n.max(0) as usize, k0.max(0) as usize, nk.max(0) as usize);
    if !alternative {
        for i in 0..n {
            let dyn_ = g.obj_type[i] == OBJ_DYN && g.obj_lfe[i] == 0;
            for k in 0..nb.max(0) as usize {
                if g.obj_ajoc[i] == 0 {
                    object_info_block(b, &mut st.umx[i], ndot && k == 0, dyn_)?;
                }
                if k < OAMD_NB && i >= k0 && i < k0 + nk {
                    fr.dblk[k][i - k0] = st.umx[i];
                }
            }
        }
    }
    if nb > OAMD_NB as i32 {
        nb = OAMD_NB as i32;
    }
    if alternative || nb == 0 {
        fr.dblk[0][..nk].copy_from_slice(&st.umx[k0..k0 + nk]);
        fr.dev[0] = [0, 0];
        fr.n_dev = 1;
        return Ok(());
    }
    block_updates(&st.dt, nb as usize, &mut fr.dev);
    fr.n_dev = nb;
    Ok(())
}
