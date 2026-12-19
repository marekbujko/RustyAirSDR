// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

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

pub(super) fn default_render(o: &mut Obj) {
    o.px = 31;
    o.py = 31;
    o.pz = 0;
    o.x = 0.5;
    o.y = 0.5;
    o.z = 0.0;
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

pub(super) fn clip3i(lo: i32, hi: i32, v: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub(super) fn clip3d(lo: f64, hi: f64, v: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub(super) fn set_pos(o: &mut Obj, px: i32, py: i32, pz: i32, ext: &[i32; 3]) {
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

pub(super) fn s3(v: u32) -> i32 {
    if v >= 4 { v as i32 - 8 } else { v as i32 }
}

pub(super) fn oamd_timing_data(b: &mut Bits, t: &mut OamdTiming) -> R<i32> {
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

pub(super) fn block_updates(t: &OamdTiming, n: usize, ev: &mut [[i32; 2]; OAMD_NB]) {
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

pub(super) fn object_basic_info(b: &mut Bits, o: &mut Obj) -> R<()> {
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

pub(super) fn object_render_info(
    b: &mut Bits,
    o: &mut Obj,
    all_new: bool,
    no_delta: bool,
) -> R<()> {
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

pub(super) fn ext_prec_pos(b: &mut Bits) -> R<[i32; 3]> {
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

pub(super) fn object_info_block(b: &mut Bits, o: &mut Obj, no_delta: bool, dyn_: bool) -> R<()> {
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
pub(super) fn dyndata_single(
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

pub(super) fn ajoc_huff(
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
pub(super) fn q_diff(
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
