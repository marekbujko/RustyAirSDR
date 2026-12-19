// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! Rendering to an output layout (TS 103 190-2 5.10.2, Tables 38 - 43 with custom_dmx_data or Table 130's
//! defaults; TS 103 190-1 6.2.17.4 LoRo, 6.2.17.3, 6.2.17.6, Table 219), and object panning gains. Port of
//! libac4dec `render.c`.

use std::f64::consts::PI;

pub const RN_L: i32 = 0;
pub const RN_R: i32 = 1;
pub const RN_C: i32 = 2;
pub const RN_LFE: i32 = 3;
pub const RN_LS: i32 = 4;
pub const RN_RS: i32 = 5;
pub const RN_LB: i32 = 6;
pub const RN_RB: i32 = 7;
pub const RN_TFL: i32 = 8;
pub const RN_TFR: i32 = 9;
pub const RN_TBL: i32 = 10;
pub const RN_TBR: i32 = 11;
pub const RN_TSL: i32 = 12;
pub const RN_TSR: i32 = 13;
pub const RN_LW: i32 = 14;
pub const RN_RW: i32 = 15;
pub const RN_N: usize = 16;

pub const G_F1: usize = 0;
pub const G_F2: usize = 1;
pub const G_B: usize = 2;
pub const G_T1: usize = 3;
pub const G_T2A: usize = 4;
pub const G_T2B: usize = 5;
pub const G_T2C: usize = 6;
pub const G_T2D: usize = 7;
pub const G_T2E: usize = 8;
pub const G_T2F: usize = 9;
pub const CDMX_NG: usize = 10;

/// custom_dmx_data (TS 103 190-2 6.2.9.2): gains (dB) per out_ch_config sent, and the stereo coefficients.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cdmx {
    pub present: bool,
    pub bs_ch_config: i32,
    pub has_cfg: [bool; 8],
    pub g: [[f64; CDMX_NG]; 8],
    pub has_g: [[bool; CDMX_NG]; 8],
    pub has_stereo: bool,
    pub loro_c: f64,
    pub loro_s: f64,
    pub has_ltrt: bool,
    pub ltrt_c: f64,
    pub ltrt_s: f64,
    pub lfe_mixgain: i32,
    pub pref: i32,
}

const LAY_N: [usize; 8] = [0, 2, 6, 8, 10, 8, 10, 12];
const LAY: [&[i32]; 8] = [
    &[],
    &[RN_L, RN_R],
    &[RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS],
    &[RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_TSL, RN_TSR],
    &[
        RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_TFL, RN_TFR, RN_TBL, RN_TBR,
    ],
    &[RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_LB, RN_RB],
    &[
        RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_LB, RN_RB, RN_TSL, RN_TSR,
    ],
    &[
        RN_L, RN_R, RN_C, RN_LFE, RN_LS, RN_RS, RN_LB, RN_RB, RN_TFL, RN_TFR, RN_TBL, RN_TBR,
    ],
];
const FAM: [i32; 8] = [0, 0, 0, 1, 2, 3, 4, 5];
const CI_74: i32 = 0;
const CI_54: i32 = 1;
const CI_70: i32 = 2;
const CI_520: i32 = 3;
const CI_50: i32 = 4;
const CI_30: i32 = 5;
const CI_20: i32 = 6;
const CI_10: i32 = 7;

/// Layout 1 .. 7: its channel count (0 for others).
pub fn layout_channels(layout: i32) -> usize {
    if (1..=7).contains(&layout) {
        LAY_N[layout as usize]
    } else {
        0
    }
}

/// Layout 1 .. 7: its channel ids (empty for others).
pub fn layout_ids(layout: i32) -> &'static [i32] {
    if (1..=7).contains(&layout) {
        LAY[layout as usize]
    } else {
        &[]
    }
}

fn dbg(x: f64) -> f64 {
    if x == f64::NEG_INFINITY {
        0.0
    } else {
        10f64.powf(x / 20.0)
    }
}

fn input_config(ids: &[i32]) -> i32 {
    let mut has = [false; RN_N];
    for &i in ids {
        if i >= 0 && (i as usize) < RN_N {
            has[i as usize] = true;
        }
    }
    let h = |i: i32| has[i as usize];
    if h(RN_TFL) || h(RN_TFR) || h(RN_TBL) || h(RN_TBR) {
        return if h(RN_LB) { CI_74 } else { CI_54 };
    }
    if h(RN_LW) {
        return CI_520;
    }
    if h(RN_LB) {
        return CI_70;
    }
    if h(RN_LS) {
        return CI_50;
    }
    if h(RN_L) && h(RN_C) {
        return CI_30;
    }
    if h(RN_L) {
        return CI_20;
    }
    CI_10
}

type M = [[f64; RN_N]; RN_N];

fn add(m: &mut M, o: i32, i: i32, v: f64) {
    if v != 0.0 {
        m[o as usize][i as usize] = m[o as usize][i as usize] + v;
    }
}

fn family_matrix(ci: i32, fam: i32, g: &[f64; CDMX_NG], m: &mut M) {
    const B74: [i32; 7] = [RN_L, RN_R, RN_C, RN_LS, RN_RS, RN_LB, RN_RB];
    let m3 = 10f64.powf(-3.0 / 20.0);
    let tops = ci == CI_74 || ci == CI_54;
    let backs = ci == CI_74 || ci == CI_70;
    let out_backs = fam >= 3;
    let nb = match ci {
        CI_74 | CI_70 => 7,
        CI_54 | CI_50 => 5,
        CI_30 => 3,
        CI_20 => 2,
        _ => 0,
    };
    *m = [[0.0; RN_N]; RN_N];
    add(m, RN_LFE, RN_LFE, 1.0);
    if ci == CI_10 {
        add(m, RN_C, RN_C, 1.0);
    }
    for &c in B74.iter().take(nb) {
        if (c == RN_LB || c == RN_RB) && !out_backs {
            continue;
        }
        if (c == RN_LS || c == RN_RS) && backs && !out_backs {
            continue;
        }
        add(m, c, c, 1.0);
    }
    if backs && !out_backs {
        let gb = if tops { dbg(g[G_B]) } else { m3 };
        add(m, RN_LS, RN_LS, gb);
        add(m, RN_LS, RN_LB, gb);
        add(m, RN_RS, RN_RS, gb);
        add(m, RN_RS, RN_RB, gb);
    }
    if !tops {
        return;
    }
    if fam == 2 || fam == 5 {
        add(m, RN_TFL, RN_TFL, 1.0);
        add(m, RN_TFR, RN_TFR, 1.0);
        add(m, RN_TBL, RN_TBL, 1.0);
        add(m, RN_TBR, RN_TBR, 1.0);
    } else if fam == 1 || fam == 4 {
        let gt = if ci == CI_54 && fam == 4 {
            m3
        } else {
            dbg(g[G_T1])
        };
        add(m, RN_TSL, RN_TFL, gt);
        add(m, RN_TSL, RN_TBL, gt);
        add(m, RN_TSR, RN_TFR, gt);
        add(m, RN_TSR, RN_TBR, gt);
    } else if fam == 3 && ci == CI_54 {
        add(m, RN_LS, RN_TFL, m3);
        add(m, RN_LS, RN_TBL, m3);
        add(m, RN_RS, RN_TFR, m3);
        add(m, RN_RS, RN_TBR, m3);
    } else {
        for h in 0..2 {
            let sd = if h == 1 { RN_R } else { RN_L };
            let ss = if h == 1 { RN_RS } else { RN_LS };
            let tf = if h == 1 { RN_TFR } else { RN_TFL };
            let tb = if h == 1 { RN_TBR } else { RN_TBL };
            let bk = if h == 1 { RN_RB } else { RN_LB };
            add(m, sd, tf, dbg(g[G_T2A]));
            add(m, ss, tf, dbg(g[G_T2B]));
            add(m, sd, tb, dbg(g[G_T2D]));
            add(m, ss, tb, dbg(g[G_T2E]));
            if fam == 3 {
                add(m, bk, tf, dbg(g[G_T2C]));
                add(m, bk, tb, dbg(g[G_T2F]));
            }
        }
    }
}

fn compose(a: &M, b: &M) -> M {
    let mut out = [[0.0; RN_N]; RN_N];
    for o in 0..RN_N {
        for k in 0..RN_N {
            if a[o][k] != 0.0 {
                for i in 0..RN_N {
                    if b[k][i] != 0.0 {
                        out[o][i] = out[o][i] + a[o][k] * b[k][i];
                    }
                }
            }
        }
    }
    out
}

/// render.stereo_method: -> 0 LoRo, 1 LtRt, 2 PLII
pub fn stereo_method(dmx: i32, c: Option<&Cdmx>) -> i32 {
    if dmx != 3 {
        return dmx;
    }
    if let Some(c) = c {
        if c.present && c.has_stereo {
            return match c.pref {
                2 => 1,
                3 => 2,
                _ => 0,
            };
        }
    }
    0
}

pub fn render_matrix(ids: &[i32], layout: i32, c: Option<&Cdmx>, r: &mut [f64]) {
    render_matrix_dmx(ids, layout, c, 0, r);
}

/// R (layout channels x ids.len(), row-major): the rendering of the decoded channels ids to layout with the
/// custom downmix data c (held, or None) and the stereo downmix dmx.
pub fn render_matrix_dmx(ids: &[i32], layout: i32, c: Option<&Cdmx>, dmx: i32, r: &mut [f64]) {
    const DEF: [f64; CDMX_NG] = [
        f64::NEG_INFINITY,
        0.0,
        -3.0,
        -3.0,
        f64::NEG_INFINITY,
        -3.0,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        -3.0,
        f64::NEG_INFINITY,
    ];
    let n_in = ids.len();
    let m3 = 10f64.powf(-3.0 / 20.0);
    let ci = input_config(ids);
    let fam = FAM[layout as usize];
    let out = LAY[layout as usize];
    let mut g = DEF;
    let mut m: M = [[0.0; RN_N]; RN_N];
    if ci == CI_520 {
        let mut m0: M = [[0.0; RN_N]; RN_N];
        let s = |x: i32| x as usize;
        m0[s(RN_L)][s(RN_L)] = 1.0;
        m0[s(RN_L)][s(RN_LW)] = m3;
        m0[s(RN_R)][s(RN_R)] = 1.0;
        m0[s(RN_R)][s(RN_RW)] = m3;
        m0[s(RN_C)][s(RN_C)] = 1.0;
        m0[s(RN_LS)][s(RN_LS)] = 1.0;
        m0[s(RN_RS)][s(RN_RS)] = 1.0;
        m0[s(RN_LFE)][s(RN_LFE)] = 1.0;
        let mut t: M = [[0.0; RN_N]; RN_N];
        family_matrix(CI_50, fam, &g, &mut t);
        m = compose(&t, &m0);
    } else {
        if let Some(c) = c {
            if c.present {
                if fam <= 4 && c.has_cfg[fam as usize] {
                    for k in 0..CDMX_NG {
                        if c.has_g[fam as usize][k] {
                            g[k] = c.g[fam as usize][k];
                        }
                    }
                }
                if fam == 4
                    && c.bs_ch_config == 1
                    && c.has_cfg[1]
                    && c.has_g[1][G_T1]
                    && !(c.has_cfg[4] && c.has_g[4][G_T1])
                {
                    g[G_T1] = c.g[1][G_T1];
                }
            }
        }
        family_matrix(ci, fam, &g, &mut m);
    }
    if layout == 1 {
        let mut m2: M = [[0.0; RN_N]; RN_N];
        let meth = stereo_method(dmx, c);
        let st = c.map(|c| c.has_stereo).unwrap_or(false);
        let cc = c.copied().unwrap_or_default();
        let mut cmg = dbg(if st { cc.loro_c } else { -3.0 });
        let mut smg = dbg(if st { cc.loro_s } else { -3.0 });
        let lmg = if st && cc.lfe_mixgain >= 0 {
            dbg(5.5 - cc.lfe_mixgain as f64)
        } else {
            0.0
        };
        if meth != 0 {
            cmg = dbg(if st {
                if cc.has_ltrt { cc.ltrt_c } else { cc.loro_c }
            } else {
                -3.0
            });
            smg = dbg(if st {
                if cc.has_ltrt { cc.ltrt_s } else { cc.loro_s }
            } else {
                -3.0
            });
        }
        let s = |x: i32| x as usize;
        if ci == CI_10 {
            m2[s(RN_L)][s(RN_C)] = m3;
            m2[s(RN_R)][s(RN_C)] = m3;
        } else if meth != 0 {
            let mut a = smg;
            let mut b = smg;
            if meth == 2 {
                a = smg * dbg(1.8);
                b = smg * dbg(-3.2);
            }
            m2[s(RN_L)][s(RN_L)] = 1.0;
            m2[s(RN_R)][s(RN_R)] = 1.0;
            m2[s(RN_L)][s(RN_C)] = cmg;
            m2[s(RN_R)][s(RN_C)] = cmg;
            m2[s(RN_L)][s(RN_LS)] = -a;
            m2[s(RN_L)][s(RN_RS)] = -b;
            m2[s(RN_R)][s(RN_RS)] = a;
            m2[s(RN_R)][s(RN_LS)] = b;
            m2[s(RN_L)][s(RN_LFE)] = lmg;
            m2[s(RN_R)][s(RN_LFE)] = lmg;
        } else {
            m2[s(RN_L)][s(RN_L)] = 1.0;
            m2[s(RN_R)][s(RN_R)] = 1.0;
            m2[s(RN_L)][s(RN_C)] = cmg;
            m2[s(RN_R)][s(RN_C)] = cmg;
            m2[s(RN_L)][s(RN_LS)] = smg;
            m2[s(RN_R)][s(RN_RS)] = smg;
            m2[s(RN_L)][s(RN_LFE)] = lmg;
            m2[s(RN_R)][s(RN_LFE)] = lmg;
        }
        m = compose(&m2, &m);
    }
    for o in 0..LAY_N[layout as usize] {
        for i in 0..n_in {
            r[o * n_in + i] = if ids[i] >= 0 && (ids[i] as usize) < RN_N {
                m[out[o] as usize][ids[i] as usize]
            } else {
                0.0
            };
        }
    }
}

/// render.Renderer._update: hold what a frame sends.
pub fn cdmx_hold(held: &mut Cdmx, c: &Cdmx) {
    if !c.present {
        return;
    }
    if !held.present {
        *held = Cdmx::default();
        held.lfe_mixgain = -1;
    }
    held.present = true;
    held.bs_ch_config = c.bs_ch_config;
    for k in 0..8 {
        if c.has_cfg[k] {
            held.has_cfg[k] = true;
            held.g[k] = c.g[k];
            held.has_g[k] = c.has_g[k];
        }
    }
    if c.has_stereo {
        held.has_stereo = true;
        held.loro_c = c.loro_c;
        held.loro_s = c.loro_s;
        held.has_ltrt = c.has_ltrt;
        held.ltrt_c = c.ltrt_c;
        held.ltrt_s = c.ltrt_s;
        held.lfe_mixgain = c.lfe_mixgain;
        held.pref = c.pref;
    }
}

fn az_of(id: i32, seven: bool) -> f64 {
    match id {
        RN_L | RN_TFL => 45.0,
        RN_R | RN_TFR => -45.0,
        RN_C => 0.0,
        RN_LB | RN_TBL => 135.0,
        RN_RB | RN_TBR => -135.0,
        RN_TSL => 90.0,
        RN_TSR => -90.0,
        RN_LW => 60.0,
        RN_RW => -60.0,
        RN_LS => {
            if seven {
                90.0
            } else {
                110.0
            }
        }
        RN_RS => {
            if seven {
                -90.0
            } else {
                -110.0
            }
        }
        _ => 0.0,
    }
}

fn is_top(id: i32) -> bool {
    matches!(id, RN_TFL | RN_TFR | RN_TBL | RN_TBR | RN_TSL | RN_TSR)
}

fn ring_gains(a_in: f64, centre: bool, ring: &[usize], az: &[f64], w: f64, g: &mut [f64]) {
    let n = ring.len();
    if n == 0 {
        return;
    }
    if centre || n == 1 {
        let v = 1.0 / (n as f64).sqrt();
        for &r in ring {
            g[r] = g[r] + w * v;
        }
        return;
    }
    let mut ord: Vec<usize> = (0..n).collect();
    for i in 1..n {
        let mut j = i;
        while j > 0 && az[ord[j - 1]] > az[ord[j]] {
            ord.swap(j, j - 1);
            j -= 1;
        }
    }
    let a = (a_in + 180.0) % 360.0 - 180.0;
    for i in 0..n {
        let a0 = az[ord[i]];
        let a1 = az[ord[(i + 1) % n]];
        let hi = if i + 1 < n { a1 } else { a1 + 360.0 };
        let x = if a >= a0 { a } else { a + 360.0 };
        if a0 <= x && x <= hi {
            let t = if hi > a0 { (x - a0) / (hi - a0) } else { 0.0 };
            let r0 = ring[ord[i]];
            let r1 = ring[ord[(i + 1) % n]];
            g[r0] = g[r0] + w * (t * PI / 2.0).cos();
            g[r1] = g[r1] + w * (t * PI / 2.0).sin();
            return;
        }
    }
    let r0 = ring[ord[0]];
    g[r0] = g[r0] + w * 1.0;
}

/// objrender.gains: one object at room position (x, y, z) on the layout channels ids (LFE and negative ids get 0).
pub fn obj_gains(x: f64, y: f64, z: f64, ids: &[i32], g: &mut [f64]) {
    let mut ear = Vec::with_capacity(16);
    let mut top = Vec::with_capacity(16);
    let mut aze = Vec::with_capacity(16);
    let mut azt = Vec::with_capacity(16);
    let xx = 2.0 * x - 1.0;
    let yy = 1.0 - 2.0 * y;
    let zz = z.clamp(-1.0, 1.0);
    let zz = if z.is_nan() { z } else { zz };
    let mut seven = false;
    for i in 0..ids.len() {
        g[i] = 0.0;
        if ids[i] == RN_LB {
            seven = true;
        }
    }
    for (i, &id) in ids.iter().enumerate() {
        if id == RN_LFE || id < 0 {
            continue;
        }
        if is_top(id) {
            top.push(i);
            azt.push(az_of(id, seven));
        } else {
            ear.push(i);
            aze.push(az_of(id, seven));
        }
    }
    let centre = xx.abs() < 1e-9 && yy.abs() < 1e-9;
    let mut az = 0.0;
    if !centre {
        az = (-xx).atan2(yy) * (180.0 / PI);
    }
    let nt = !top.is_empty();
    let wt = if zz > 0.0 && nt {
        (zz * PI / 2.0).sin()
    } else {
        0.0
    };
    let we = if zz > 0.0 && nt {
        (zz * PI / 2.0).cos()
    } else {
        1.0
    };
    ring_gains(az, centre, &ear, &aze, we, g);
    if wt != 0.0 {
        ring_gains(az, centre, &top, &azt, wt, g);
    }
}

/// objrender.bed_position
pub fn bed_position(id: i32) -> (f64, f64, f64) {
    let a = az_of(id, false) * (PI / 180.0);
    (
        (1.0 - a.sin()) / 2.0,
        (1.0 - a.cos()) / 2.0,
        if is_top(id) { 1.0 } else { 0.0 },
    )
}
