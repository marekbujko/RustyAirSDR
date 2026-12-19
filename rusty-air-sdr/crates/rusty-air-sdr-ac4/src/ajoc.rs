// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! A-JOC full decoding (TS 103 190-2 5.7) and the object rendering matrix. Port of libac4dec `ajoc.c`.

use crate::acpl::{Decorr, Slot, decorr_run, zslots};
use crate::aspx_render::{QmfTables, qmf_synth};
use crate::oamd::{AJOC_ND as ND, AJOC_NU as NU, AjocFrame, Obj, ajoc_input_order};
use crate::render::{
    RN_C, RN_L, RN_LB, RN_LFE, RN_LS, RN_N, RN_R, RN_RB, RN_RS, RN_TBL, RN_TBR, RN_TFL, RN_TFR,
    bed_position, layout_channels, layout_ids, obj_gains, render_matrix,
};
use crate::tables::AC4T_ISF;
use crate::toc::{OBJ_DYN, OBJ_ISF, TocSub, obj_isf_i};
use crate::{MAX_CHANNELS, aspx::MAX_NTS};

const NSB: usize = 64;
const NGEV: usize = 64;
const CYCLE: [usize; ND] = [0, 2, 1, 0, 2, 1, 0];
const NBANDS: [u8; 8] = [23, 15, 12, 9, 7, 5, 3, 1];
const T28_SB: [usize; 24] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16, 18, 20, 23, 26, 30, 35, 41, 48, 64,
];
const T28: [[u8; 23]; 8] = [
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22,
    ],
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 13, 14, 14, 14,
    ],
    [
        0, 1, 2, 3, 4, 4, 5, 5, 6, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 10, 11, 11, 11,
    ],
    [
        0, 1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 8, 8,
    ],
    [
        0, 1, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 6, 6,
    ],
    [
        0, 1, 1, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4,
    ],
    [
        0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
    ],
    [0; 23],
];

fn sb_to_pb(nb: u8) -> [usize; NSB] {
    let mut code = 0;
    while code < 7 && NBANDS[code] != nb {
        code += 1;
    }
    let mut map = [0usize; NSB];
    for r in 0..23 {
        for sb in T28_SB[r]..T28_SB[r + 1] {
            map[sb] = T28[code][r] as usize;
        }
    }
    map
}

/// dry [o][ch][sb], wet [o][de][sb], pre [de][ch][sb], flat.
#[derive(Clone)]
struct Targets {
    dry: Vec<f64>,
    wet: Vec<f64>,
    pre: Vec<f64>,
}

#[inline]
fn ix3(a: usize, b: usize, sb: usize) -> usize {
    (a * ND + b) * NSB + sb
}

impl Targets {
    fn new() -> Targets {
        Targets {
            dry: vec![0.0; NU * ND * NSB],
            wet: vec![0.0; NU * ND * NSB],
            pre: vec![0.0; ND * ND * NSB],
        }
    }
    fn clear(&mut self) {
        self.dry.fill(0.0);
        self.wet.fill(0.0);
        self.pre.fill(0.0);
    }
}

const BED_FULL: [i32; 12] = [
    RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_LB, RN_RB, RN_TFL, RN_TFR, RN_TBL, RN_TBR,
];

/// objrender.bed_of: the bed (render id mask) of the bed channels in have (a mask).
pub fn bed_of(have: u32) -> u32 {
    let mut m = 0u32;
    let mut n = 0;
    let mut one = -1;
    for &c in &BED_FULL {
        if have & (1u32 << c) != 0 {
            m |= 1u32 << c;
            n += 1;
            one = c;
        }
    }
    if n == 1 && one != RN_C && one != RN_LFE {
        if one == RN_L || one == RN_R {
            return (1 << RN_L) | (1 << RN_R);
        }
        if one == RN_LS || one == RN_RS {
            return (1 << RN_L)
                | (1 << RN_R)
                | (1 << RN_C)
                | (1 << RN_LFE)
                | (1 << RN_LS)
                | (1 << RN_RS);
        }
        m = 0;
        for &c in &BED_FULL {
            m |= 1u32 << c;
        }
    }
    m
}

pub fn bed_mask_types(types: &[i8]) -> u32 {
    let mut have = 0u32;
    for &t in types {
        if t >= 0 && (t as usize) < RN_N {
            have |= 1u32 << t;
        }
    }
    bed_of(have)
}

/// objrender.matrix with the bed given and the ISF configuration -> m (layout channels x n, row-major).
pub fn obj_matrix_ex(
    types: &[i8],
    st: Option<&[Obj]>,
    lay: i32,
    bed: u32,
    isf_cfg: i32,
    m: &mut [f64],
) {
    let n = types.len();
    let no = layout_channels(lay);
    let out = layout_ids(lay);
    let mut bid = [0i32; 12];
    let mut nb = 0;
    let mut r = [0.0f64; MAX_CHANNELS * 12];
    for x in m.iter_mut().take(no * n) {
        *x = 0.0;
    }
    for &c in &BED_FULL {
        if bed & (1u32 << c) != 0 {
            bid[nb] = c;
            nb += 1;
        }
    }
    if nb > 0 {
        render_matrix(&bid[..nb], lay, None, &mut r);
    }
    for j in 0..n {
        let t = types[j] as i32;
        let s = st.map(|s| &s[j]);
        let mut gdb = s.map(|s| s.gain).unwrap_or(0.0);
        if let Some(s) = s {
            if !s.active {
                gdb = f64::NEG_INFINITY;
            }
        }
        let g = if gdb == f64::NEG_INFINITY {
            0.0
        } else {
            10f64.powf(gdb / 20.0)
        };
        if t == RN_LFE {
            for c in 0..no {
                if out[c] == RN_LFE {
                    m[c * n + j] = g;
                }
            }
        } else if t <= obj_isf_i(0) as i32 {
            let mm = AC4T_ISF[isf_cfg as usize][lay as usize - 1];
            let i = (obj_isf_i(0) as i32 - t) as usize;
            let ns = out.iter().filter(|&&o| o != RN_LFE).count();
            let mut k = 0;
            for c in 0..no {
                if out[c] != RN_LFE {
                    m[c * n + j] = g * mm[i * ns + k];
                    k += 1;
                }
            }
        } else if t == OBJ_DYN as i32 || t == OBJ_ISF as i32 {
            let mut gg = [0.0f64; MAX_CHANNELS];
            match s {
                Some(s) => obj_gains(s.x, s.y, s.z, out, &mut gg),
                None => obj_gains(0.5, 0.0, 0.0, out, &mut gg),
            }
            for c in 0..no {
                m[c * n + j] = g * gg[c];
            }
        } else if t >= 0 && (t as usize) < RN_N && bed & (1u32 << t) != 0 {
            let mut k = 0;
            while k < nb && bid[k] != t {
                k += 1;
            }
            for c in 0..no {
                m[c * n + j] = g * r[c * nb + k];
            }
        } else {
            let (x, y, z) = bed_position(t);
            let mut gg = [0.0f64; MAX_CHANNELS];
            obj_gains(x, y, z, out, &mut gg);
            for c in 0..no {
                m[c * n + j] = g * gg[c];
            }
        }
    }
}

pub fn obj_matrix(types: &[i8], st: Option<&[Obj]>, lay: i32, m: &mut [f64]) {
    obj_matrix_ex(types, st, lay, bed_mask_types(types), 0, m);
}

/// A-JOC full decoding (decoder.AjocFull).
pub struct AjocFull {
    n_in: usize,
    n_umx: usize,
    lfe: usize,
    lay: i32,
    n_out: usize,
    in_pos: [usize; ND],
    types: Vec<i8>,
    slot: i64,
    p: Targets,
    dl: Targets,
    curr: i32,
    target: i32,
    warm: bool,
    nd: usize,
    en: [f64; ND],
    n_pend: usize,
    pend_slot: [i64; 3],
    pend_ramp: [i32; 3],
    tg: [Targets; 3],
    gp: Vec<[f64; NU + 1]>,
    gd: Vec<[f64; NU + 1]>,
    g_curr: i32,
    g_target: i32,
    g_warm: bool,
    n_gev: usize,
    gev_slot: [i64; NGEV],
    gev_ramp: [i32; NGEV],
    gev_m: Vec<Vec<f64>>,
    dec: Vec<Decorr>,
    syn: Vec<Vec<f64>>,
    vr: Vec<Slot>,
    vi: Vec<Slot>,
    ur: Vec<Slot>,
    ui: Vec<Slot>,
    zr: Vec<Slot>,
    zi: Vec<Slot>,
    yr: Vec<Vec<Slot>>,
    yi: Vec<Vec<Slot>>,
    lfe_g: Vec<[f64; MAX_NTS]>,
    m: Vec<f64>,
}

fn dq(q: u8, nq: i32, mx: f64) -> f64 {
    let mid = (nq - 1) / 2;
    (q as i32 - mid) as f64 * (mx / mid as f64)
}

impl AjocFull {
    pub fn new(info: &TocSub, lay: i32) -> AjocFull {
        let lfe = if info.lfe != 0 { 1 } else { 0 };
        let n_umx = if info.n_umx > NU as i64 {
            NU
        } else {
            info.n_umx.max(0) as usize
        };
        let mut in_pos = [0usize; ND];
        let n_in;
        if info.static_dmx != 0 {
            n_in = 5;
            for (i, p) in in_pos.iter_mut().enumerate().take(5) {
                *p = i;
            }
        } else {
            n_in = (info.n_dmx.max(0) as usize).min(ND);
            ajoc_input_order(n_in, &mut in_pos);
        }
        let mut types = vec![0i8; n_umx + lfe];
        let mut i = 0;
        if lfe == 1 {
            types[0] = RN_LFE as i8;
            i = 1;
        }
        while i < n_umx + lfe {
            types[i] = info.umx_type[i - lfe];
            i += 1;
        }
        let mut a = AjocFull {
            n_in,
            n_umx,
            lfe,
            lay,
            n_out: layout_channels(lay),
            in_pos,
            types,
            slot: 0,
            p: Targets::new(),
            dl: Targets::new(),
            curr: 0,
            target: 0,
            warm: false,
            nd: 0,
            en: [0.0; ND],
            n_pend: 0,
            pend_slot: [0; 3],
            pend_ramp: [0; 3],
            tg: [Targets::new(), Targets::new(), Targets::new()],
            gp: vec![[0.0; NU + 1]; MAX_CHANNELS],
            gd: vec![[0.0; NU + 1]; MAX_CHANNELS],
            g_curr: 0,
            g_target: 0,
            g_warm: false,
            n_gev: 0,
            gev_slot: [0; NGEV],
            gev_ramp: [0; NGEV],
            gev_m: vec![vec![0.0; MAX_CHANNELS * (NU + 1)]; NGEV],
            dec: vec![Decorr::new(); ND],
            syn: vec![vec![0.0; 1280]; MAX_CHANNELS],
            vr: zslots(15),
            vi: zslots(15),
            ur: zslots(8),
            ui: zslots(8),
            zr: zslots(NU),
            zi: zslots(NU),
            yr: vec![zslots(MAX_NTS); MAX_CHANNELS],
            yi: vec![zslots(MAX_NTS); MAX_CHANNELS],
            lfe_g: vec![[0.0; MAX_NTS]; MAX_CHANNELS],
            m: vec![0.0; MAX_CHANNELS * (NU + 1)],
        };
        a.reset();
        a
    }

    pub fn n_in(&self) -> usize {
        self.n_in
    }

    pub fn in_pos(&self) -> &[usize] {
        &self.in_pos[..self.n_in]
    }

    pub fn reset(&mut self) {
        let no = self.n_out;
        let nobj = self.n_umx + self.lfe;
        self.p.clear();
        self.dl.clear();
        self.curr = 0;
        self.target = 0;
        self.warm = false;
        self.nd = 0;
        self.en = [0.0; ND];
        self.n_pend = 0;
        self.slot = 0;
        for d in self.dec.iter_mut() {
            *d = Decorr::new();
        }
        for s in self.syn.iter_mut() {
            s.fill(0.0);
        }
        obj_matrix(&self.types, None, self.lay, &mut self.m);
        for c in 0..no {
            for j in 0..nobj {
                self.gp[c][j] = self.m[c * nobj + j];
                self.gd[c][j] = 0.0;
            }
        }
        self.g_curr = 0;
        self.g_target = 0;
        self.g_warm = true;
        self.n_gev = 0;
    }

    fn targets(&self, fr: &AjocFrame, dp: usize, t: &mut Targets) {
        let n_in = self.n_in;
        let nd = fr.nd.max(0) as usize;
        t.clear();
        for o in 0..self.n_umx {
            if fr.present[o] == 0 {
                continue;
            }
            let pbm = sb_to_pb(fr.nb[o]);
            let qs = fr.qs[o] != 0;
            let nqd = if qs { 51 } else { 101 };
            let nqw = if qs { 21 } else { 41 };
            for ch in 0..n_in {
                for sb in 0..NSB {
                    t.dry[ix3(o, ch, sb)] = dq(fr.q[dp][o][ch][pbm[sb]], nqd, 5.0048828125);
                }
            }
            for de in 0..nd {
                for sb in 0..NSB {
                    t.wet[ix3(o, de, sb)] = dq(fr.q[dp][o][ND + de][pbm[sb]], nqw, 2.001953125);
                }
            }
        }
        for o in 0..self.n_umx {
            for de in 0..nd {
                for ch in 0..n_in {
                    for sb in 0..NSB {
                        t.pre[ix3(de, ch, sb)] = t.pre[ix3(de, ch, sb)]
                            + t.wet[ix3(o, de, sb)].abs() * t.dry[ix3(o, ch, sb)];
                    }
                }
            }
        }
    }

    fn p_event(&mut self, k: usize, n: i32) {
        let n_in = self.n_in;
        if !self.warm || n <= 0 {
            self.p = self.tg[k].clone();
            self.dl.clear();
            self.curr = 0;
            self.target = 0;
            self.warm = true;
            return;
        }
        let nf = n as f64;
        let t = &self.tg[k];
        for o in 0..self.n_umx {
            for ch in 0..n_in {
                for sb in 0..NSB {
                    let i = ix3(o, ch, sb);
                    self.dl.dry[i] = (t.dry[i] - self.p.dry[i]) / nf;
                }
            }
            for de in 0..ND {
                for sb in 0..NSB {
                    let i = ix3(o, de, sb);
                    self.dl.wet[i] = (t.wet[i] - self.p.wet[i]) / nf;
                }
            }
        }
        for de in 0..ND {
            for ch in 0..n_in {
                for sb in 0..NSB {
                    let i = ix3(de, ch, sb);
                    self.dl.pre[i] = (t.pre[i] - self.p.pre[i]) / nf;
                }
            }
        }
        self.curr = 0;
        self.target = n;
    }

    fn p_step(&mut self) {
        let n_in = self.n_in;
        if self.curr >= self.target {
            return;
        }
        for o in 0..self.n_umx {
            for ch in 0..n_in {
                for sb in 0..NSB {
                    let i = ix3(o, ch, sb);
                    self.p.dry[i] = self.p.dry[i] + self.dl.dry[i];
                }
            }
            for de in 0..ND {
                for sb in 0..NSB {
                    let i = ix3(o, de, sb);
                    self.p.wet[i] = self.p.wet[i] + self.dl.wet[i];
                }
            }
        }
        for de in 0..ND {
            for ch in 0..n_in {
                for sb in 0..NSB {
                    let i = ix3(de, ch, sb);
                    self.p.pre[i] = self.p.pre[i] + self.dl.pre[i];
                }
            }
        }
        self.curr += 1;
    }

    fn g_event(&mut self, k: usize, n: i32) {
        let no = self.n_out;
        let nobj = self.n_umx + self.lfe;
        let m = &self.gev_m[k];
        if !self.g_warm || n <= 0 {
            for c in 0..no {
                for j in 0..nobj {
                    self.gp[c][j] = m[c * nobj + j];
                    self.gd[c][j] = 0.0;
                }
            }
            self.g_curr = 0;
            self.g_target = 0;
            self.g_warm = true;
            return;
        }
        for c in 0..no {
            for j in 0..nobj {
                self.gd[c][j] = (m[c * nobj + j] - self.gp[c][j]) / n as f64;
            }
        }
        self.g_curr = 0;
        self.g_target = n;
    }

    fn g_step(&mut self) {
        let no = self.n_out;
        let nobj = self.n_umx + self.lfe;
        if self.g_curr >= self.g_target {
            return;
        }
        for c in 0..no {
            for j in 0..nobj {
                self.gp[c][j] = self.gp[c][j] + self.gd[c][j];
            }
        }
        self.g_curr += 1;
    }

    fn install(&mut self, slot: i64, fr: &AjocFrame) {
        let nobj = self.n_umx + self.lfe;
        self.nd = fr.nd.max(0) as usize;
        for d in 0..ND {
            self.en[d] = if (d as i32) < fr.nd && fr.en[d] != 0 {
                1.0
            } else {
                0.0
            };
        }
        self.n_pend = 0;
        let mut dp = 0;
        while (dp as i32) < fr.ndp && dp < 3 {
            let mut t = std::mem::replace(
                &mut self.tg[dp],
                Targets {
                    dry: Vec::new(),
                    wet: Vec::new(),
                    pre: Vec::new(),
                },
            );
            self.targets(fr, dp, &mut t);
            self.tg[dp] = t;
            self.pend_slot[dp] = slot + fr.start[dp] as i64;
            self.pend_ramp[dp] = fr.ramp[dp];
            self.n_pend += 1;
            dp += 1;
        }
        let mut k = 0;
        while (k as i32) < fr.n_uev && self.n_gev < NGEV {
            let smp = if fr.uev[k][0] < 0 { 0 } else { fr.uev[k][0] };
            let n = self.n_gev;
            obj_matrix(
                &self.types,
                Some(&fr.ublk[k][..nobj]),
                self.lay,
                &mut self.gev_m[n],
            );
            self.gev_slot[n] = slot + (smp / 64) as i64;
            self.gev_ramp[n] = (fr.uev[k][1] + 63) / 64;
            self.n_gev += 1;
            k += 1;
        }
    }

    fn run(
        &mut self,
        xr: &[Option<&[Slot]>; ND],
        xi: &[Option<&[Slot]>; ND],
        t0: usize,
        t1: usize,
        base: i64,
    ) {
        let n_in = self.n_in;
        let no = self.n_out;
        let lo = self.lfe;
        for ts in t0..t1 {
            let at = base + ts as i64;
            for k in 0..self.n_pend {
                if self.pend_slot[k] == at {
                    self.p_event(k, self.pend_ramp[k]);
                }
            }
            let nd = self.nd;
            for de in 0..nd {
                for sb in 0..NSB {
                    let mut r = 0.0;
                    let mut i = 0.0;
                    for ch in 0..n_in {
                        let (Some(x), Some(y)) = (xr[ch], xi[ch]) else {
                            continue;
                        };
                        r = r + self.p.pre[ix3(de, ch, sb)] * x[ts][sb];
                        i = i + self.p.pre[ix3(de, ch, sb)] * y[ts][sb];
                    }
                    self.vr[14][sb] = r;
                    self.vi[14][sb] = i;
                }
                decorr_run(
                    &mut self.dec[de],
                    CYCLE[de],
                    1,
                    &mut self.vr,
                    &mut self.vi,
                    &mut self.ur,
                    &mut self.ui,
                );
                for sb in 0..NSB {
                    self.ur[7][sb] = self.ur[7][sb] * self.en[de];
                    self.ui[7][sb] = self.ui[7][sb] * self.en[de];
                }
                for o in 0..self.n_umx {
                    if de == 0 {
                        for sb in 0..NSB {
                            let mut r = 0.0;
                            let mut i = 0.0;
                            for ch in 0..n_in {
                                let (Some(x), Some(y)) = (xr[ch], xi[ch]) else {
                                    continue;
                                };
                                r = r + x[ts][sb] * self.p.dry[ix3(o, ch, sb)];
                                i = i + y[ts][sb] * self.p.dry[ix3(o, ch, sb)];
                            }
                            self.zr[o][sb] = r;
                            self.zi[o][sb] = i;
                        }
                    }
                    for sb in 0..NSB {
                        self.zr[o][sb] =
                            self.zr[o][sb] + self.ur[7][sb] * self.p.wet[ix3(o, de, sb)];
                        self.zi[o][sb] =
                            self.zi[o][sb] + self.ui[7][sb] * self.p.wet[ix3(o, de, sb)];
                    }
                }
            }
            if nd == 0 {
                for o in 0..self.n_umx {
                    for sb in 0..NSB {
                        let mut r = 0.0;
                        let mut i = 0.0;
                        for ch in 0..n_in {
                            let (Some(x), Some(y)) = (xr[ch], xi[ch]) else {
                                continue;
                            };
                            r = r + x[ts][sb] * self.p.dry[ix3(o, ch, sb)];
                            i = i + y[ts][sb] * self.p.dry[ix3(o, ch, sb)];
                        }
                        self.zr[o][sb] = r;
                        self.zi[o][sb] = i;
                    }
                }
            }
            self.p_step();
            for k in 0..self.n_gev {
                if self.gev_slot[k] == at {
                    self.g_event(k, self.gev_ramp[k]);
                }
            }
            for c in 0..no {
                self.yr[c][ts] = [0.0; 64];
                self.yi[c][ts] = [0.0; 64];
            }
            for o in 0..self.n_umx {
                for c in 0..no {
                    let g = self.gp[c][lo + o];
                    if g == 0.0 {
                        continue;
                    }
                    for sb in 0..NSB {
                        self.yr[c][ts][sb] = self.yr[c][ts][sb] + g * self.zr[o][sb];
                        self.yi[c][ts][sb] = self.yi[c][ts][sb] + g * self.zi[o][sb];
                    }
                }
            }
            for c in 0..no {
                self.lfe_g[c][ts] = if lo == 1 { self.gp[c][0] } else { 0.0 };
            }
            self.g_step();
        }
    }

    /// One output frame of nts slots: x re / im per input (None: silent) in A-JOC input order; fr: the frame's
    /// data (None: none or concealed); lfe: the LFE track (577 late) or None -> out[layout channel][nts * 64].
    #[allow(clippy::too_many_arguments)]
    pub fn frame(
        &mut self,
        q: &QmfTables,
        xr: &[Option<&[Slot]>; ND],
        xi: &[Option<&[Slot]>; ND],
        nts: usize,
        tso: usize,
        fr: Option<&AjocFrame>,
        lfe: Option<&[f64]>,
        out: &mut [Vec<f64>],
    ) {
        let base = self.slot;
        self.run(xr, xi, 0, tso, base);
        if let Some(fr) = fr {
            self.install(base + tso as i64, fr);
        }
        self.run(xr, xi, tso, nts, base);
        let mut n = 0;
        for k in 0..self.n_pend {
            if self.pend_slot[k] >= base + nts as i64 {
                if n != k {
                    self.pend_slot[n] = self.pend_slot[k];
                    self.pend_ramp[n] = self.pend_ramp[k];
                    self.tg[n] = self.tg[k].clone();
                }
                n += 1;
            }
        }
        self.n_pend = n;
        n = 0;
        for k in 0..self.n_gev {
            if self.gev_slot[k] >= base + nts as i64 {
                if n != k {
                    self.gev_slot[n] = self.gev_slot[k];
                    self.gev_ramp[n] = self.gev_ramp[k];
                    let m = self.gev_m[k].clone();
                    self.gev_m[n] = m;
                }
                n += 1;
            }
        }
        self.n_gev = n;
        for c in 0..self.n_out {
            for ts in 0..nts {
                qmf_synth(
                    q,
                    &mut self.syn[c],
                    &self.yr[c][ts],
                    &self.yi[c][ts],
                    &mut out[c][64 * ts..64 * ts + 64],
                );
            }
            if self.lfe == 1 {
                if let Some(l) = lfe {
                    for ts in 0..nts {
                        for i in 0..64 {
                            out[c][64 * ts + i] =
                                out[c][64 * ts + i] + self.lfe_g[c][ts] * l[64 * ts + i];
                        }
                    }
                }
            }
        }
        self.slot = base + nts as i64;
    }
}
