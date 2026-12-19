// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! A-CPL, advanced coupling: the 5.1 upmix of 5_X_codec_mode ASPX_ACPL_3 and the 1ch modules of ASPX_ACPL_1 / _2,
//! TS 103 190-1 5.7.7 (dequantisation 5.7.7.7, Tables 203-208; parameter bands Table 197; interpolation
//! Pseudocodes 109-110; decorrelators Pseudocode 111, Tables 198-201; transient ducker Pseudocodes 112-114;
//! the upmix Pseudocodes 118-119). Port of libac4dec `acpl.c`, same arithmetic in the same order.

use crate::aspx::{ACPL_NB, Acpl1Frame, AcplFrame, GRP_CONCEALED, GRP_DATA, GRP_NONE, MAX_NTS};
use crate::bits::np_sum;

pub const NQ: usize = 19;
const NSB: usize = 64;
const HIST: usize = 14;
const MAXL: usize = 7;

pub type Slot = [f64; 64];

/// Table 197
const GROUPS: [[usize; 2]; 15] = [
    [0, 0],
    [1, 1],
    [2, 2],
    [3, 3],
    [4, 4],
    [5, 5],
    [6, 6],
    [7, 7],
    [8, 8],
    [9, 10],
    [11, 13],
    [14, 17],
    [18, 22],
    [23, 34],
    [35, 63],
];
const PB15: [usize; 15] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];
const PB12: [usize; 15] = [0, 1, 2, 3, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11];
const PB9: [usize; 15] = [0, 1, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8];
const PB7: [usize; 15] = [0, 1, 2, 2, 3, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6];

fn sb_to_pb(nb: i32) -> [usize; NSB] {
    let t = match nb {
        15 => &PB15,
        12 => &PB12,
        9 => &PB9,
        _ => &PB7,
    };
    let mut map = [0usize; NSB];
    for g in 0..15 {
        for sb in GROUPS[g][0]..=GROUPS[g][1] {
            map[sb] = t[g];
        }
    }
    map
}

/// Table 197: the parameter band of QMF subband sb at num_param_bands.
pub fn sb_to_pb_one(num_param_bands: i32, sb: i32) -> i32 {
    let map = sb_to_pb(num_param_bands);
    if (0..NSB as i32).contains(&sb) {
        map[sb as usize] as i32
    } else {
        0
    }
}

const ALPHA_FINE: [f64; 33] = [
    -2.0, -1.809375, -1.6375, -1.484375, -1.35, -1.234375, -1.1375, -1.059375, -1.0, -0.940625,
    -0.8625, -0.765625, -0.65, -0.515625, -0.3625, -0.190625, 0.0, 0.190625, 0.3625, 0.515625,
    0.65, 0.765625, 0.8625, 0.940625, 1.0, 1.059375, 1.1375, 1.234375, 1.35, 1.484375, 1.6375,
    1.809375, 2.0,
];
const IBETA_FINE: [usize; 33] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 7, 6, 5, 4, 3, 2, 1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 7, 6, 5, 4, 3, 2, 1,
    0,
];
const ALPHA_COARSE: [f64; 17] = [
    -2.0, -1.6375, -1.35, -1.1375, -1.0, -0.8625, -0.65, -0.3625, 0.0, 0.3625, 0.65, 0.8625, 1.0,
    1.1375, 1.35, 1.6375, 2.0,
];
const IBETA_COARSE: [usize; 17] = [0, 1, 2, 3, 4, 3, 2, 1, 0, 1, 2, 3, 4, 3, 2, 1, 0];
const BETA_FINE: [[f64; 9]; 9] = [
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [
        0.2375, 0.2035449, 0.1729297, 0.1456543, 0.1217188, 0.101123, 0.0838672, 0.0699512,
        0.059375,
    ],
    [
        0.55, 0.4713672, 0.4004688, 0.3373047, 0.281875, 0.2341797, 0.1942188, 0.1619922, 0.1375,
    ],
    [
        0.9375, 0.8034668, 0.6826172, 0.5749512, 0.4804688, 0.3991699, 0.3310547, 0.276123,
        0.234375,
    ],
    [
        1.4, 1.199844, 1.019375, 0.8585938, 0.7175, 0.5960938, 0.494375, 0.4123438, 0.35,
    ],
    [
        1.9375, 1.660498, 1.410742, 1.1882319, 0.9929688, 0.8249512, 0.6841797, 0.5706543, 0.484375,
    ],
    [
        2.55, 2.18543, 1.856719, 1.563867, 1.306875, 1.085742, 0.9004688, 0.7510547, 0.6375,
    ],
    [
        3.2375, 2.7746389, 2.357305, 1.985498, 1.659219, 1.378467, 1.143242, 0.9535449, 0.809375,
    ],
    [
        4.0, 3.4281249, 2.9124999, 2.453125, 2.05, 1.703125, 1.4125, 1.178125, 1.0,
    ],
];
const BETA_COARSE: [[f64; 5]; 5] = [
    [0.0, 0.0, 0.0, 0.0, 0.0],
    [0.55, 0.4004688, 0.281875, 0.1942188, 0.1375],
    [1.4, 1.019375, 0.7175, 0.494375, 0.35],
    [2.55, 1.856719, 1.306875, 0.9004688, 0.6375],
    [4.0, 2.9124999, 2.05, 1.4125, 1.0],
];

const Q_LO: [[i32; 2]; 4] = [[0, 0], [0, 0], [0, 0], [-20, -10]];
const Q_HI: [[i32; 2]; 4] = [[32, 16], [8, 4], [16, 8], [20, 10]];

/// Tables 198-201: [lo, hi, delay, L] per region
const REG: [[usize; 4]; 3] = [[0, 7, 7, 7], [7, 23, 10, 4], [23, 64, 12, 2]];
const COEF: [[[f64; 7]; 3]; 3] = [
    [
        [0.5306, -0.4533, -0.6248, 0.0424, 0.4237, 0.4311, 0.1688],
        [0.5561, -0.3039, -0.5024, -0.1850, 0.0, 0.0, 0.0],
        [0.5773, 0.3321, 0.0, 0.0, 0.0, 0.0, 0.0],
    ],
    [
        [-0.4178, 0.1082, -0.2368, -0.1014, -0.1052, -0.3528, 0.4665],
        [0.0425, 0.3235, -0.1556, 0.4958, 0.0, 0.0, 0.0],
        [0.2327, -0.3901, 0.0, 0.0, 0.0, 0.0, 0.0],
    ],
    [
        [0.4007, 0.4747, 0.2611, -0.1211, -0.4248, -0.2989, -0.1932],
        [-0.4361, 0.0345, 0.5215, -0.4178, 0.0, 0.0, 0.0],
        [-0.6057, 0.3804, 0.0, 0.0, 0.0, 0.0, 0.0],
    ],
];

const DUCK_ALPHA: f64 = 0.76592833836465;
const DUCK_ALPHA_SMOOTH: f64 = 0.25;
const DUCK_GAMMA: f64 = 1.5;
const DUCK_EPSILON: f64 = 1.0e-9;

const G1: usize = 0;
const G2: usize = 1;
const G3: usize = 2;
const G4: usize = 3;
const G5: usize = 4;
const G6: usize = 5;
const A1: usize = 6;
const A2: usize = 7;
const B1: usize = 8;
const B2: usize = 9;
const B3: usize = 10;
const G1A1: usize = 11;
const G2A1: usize = 12;
const G3A2: usize = 13;
const G4A2: usize = 14;
const B3A1: usize = 15;
const B3A2: usize = 16;
const G135: usize = 17;
const G246: usize = 18;

fn clampi(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

pub(crate) fn zslots(n: usize) -> Vec<Slot> {
    vec![[0.0; 64]; n]
}

/// One decorrelator with its ducker (the A-JOC tool's seven, and the A-CPL state's three).
#[derive(Clone)]
pub struct Decorr {
    pub xr: Vec<Slot>,
    pub xi: Vec<Slot>,
    pub yr: Vec<Slot>,
    pub yi: Vec<Slot>,
    pub peak: [f64; 15],
    pub smooth: [f64; 15],
    pub spd: [f64; 15],
}

impl Decorr {
    pub fn new() -> Decorr {
        Decorr {
            xr: zslots(HIST),
            xi: zslots(HIST),
            yr: zslots(MAXL),
            yi: zslots(MAXL),
            peak: [0.0; 15],
            smooth: [0.0; 15],
            spd: [0.0; 15],
        }
    }
}

impl Default for Decorr {
    fn default() -> Self {
        Self::new()
    }
}

/// The tool's state between frames (acpl.new_state).
#[derive(Clone)]
pub struct AcplState {
    pub warm: bool,
    pub qb: [i32; 2],
    pub prev: Vec<Slot>,
    pub d: [Decorr; 3],
}

impl AcplState {
    pub fn new() -> AcplState {
        AcplState {
            warm: false,
            qb: [0; 2],
            prev: zslots(NQ),
            d: [Decorr::new(), Decorr::new(), Decorr::new()],
        }
    }
    pub fn clear(&mut self) {
        *self = AcplState::new();
    }
}

impl Default for AcplState {
    fn default() -> Self {
        Self::new()
    }
}

/// Scratch space (no state); the gather / scatter buffers xr/xi (2) and zr/zi (5).
pub struct AcplWork {
    pub ip: Vec<Vec<Slot>>,
    pub sets: Vec<[Slot; 2]>,
    pub vr: Vec<Vec<Slot>>,
    pub vi: Vec<Vec<Slot>>,
    pub ur: Vec<Vec<Slot>>,
    pub ui: Vec<Vec<Slot>>,
    pub xr: Vec<Vec<Slot>>,
    pub xi: Vec<Vec<Slot>>,
    pub zr: Vec<Vec<Slot>>,
    pub zi: Vec<Vec<Slot>>,
}

impl AcplWork {
    pub fn new() -> AcplWork {
        let v = |k: usize, n: usize| (0..k).map(|_| zslots(n)).collect::<Vec<_>>();
        AcplWork {
            ip: v(NQ, MAX_NTS),
            sets: vec![[[0.0; 64]; 2]; NQ],
            vr: v(3, HIST + MAX_NTS),
            vi: v(3, HIST + MAX_NTS),
            ur: v(3, MAXL + MAX_NTS),
            ui: v(3, MAXL + MAX_NTS),
            xr: v(2, MAX_NTS),
            xi: v(2, MAX_NTS),
            zr: v(5, MAX_NTS),
            zi: v(5, MAX_NTS),
        }
    }
}

impl Default for AcplWork {
    fn default() -> Self {
        Self::new()
    }
}

fn band_values(f: &AcplFrame, ps: usize, qv: &mut [[f64; ACPL_NB]; NQ]) {
    let qm0 = if f.cfg.quant_mode_0 != 0 { 1 } else { 0 };
    let qm1 = if f.cfg.quant_mode_1 != 0 { 1 } else { 0 };
    let nb = f.cfg.num_param_bands as usize;
    let d3 = if qm0 == 1 { 0.25 } else { 0.125 };
    let dg = if qm1 == 1 {
        3276.0 / 16384.0
    } else {
        1638.0 / 16384.0
    };
    for b in 0..nb {
        for i in 0..2 {
            let qa = clampi(f.q[i][ps][b], Q_LO[0][qm0], Q_HI[0][qm0]) as usize;
            let qb = clampi(f.q[2 + i][ps][b], Q_LO[1][qm0], Q_HI[1][qm0]) as usize;
            let (a, be) = if qm0 == 1 {
                (ALPHA_COARSE[qa], BETA_COARSE[qb][IBETA_COARSE[qa]])
            } else {
                (ALPHA_FINE[qa], BETA_FINE[qb][IBETA_FINE[qa]])
            };
            qv[A1 + i][b] = a;
            qv[B1 + i][b] = be;
        }
        qv[B3][b] = clampi(f.q[4][ps][b], Q_LO[2][qm0], Q_HI[2][qm0]) as f64 * d3;
        for i in 0..6 {
            qv[G1 + i][b] = clampi(f.q[5 + i][ps][b], Q_LO[3][qm1], Q_HI[3][qm1]) as f64 * dg;
        }
        qv[G1A1][b] = qv[G1][b] * qv[A1][b];
        qv[G2A1][b] = qv[G2][b] * qv[A1][b];
        qv[G3A2][b] = qv[G3][b] * qv[A2][b];
        qv[G4A2][b] = qv[G4][b] * qv[A2][b];
        qv[B3A1][b] = qv[B3][b] * qv[A1][b];
        qv[B3A2][b] = qv[B3][b] * qv[A2][b];
        qv[G135][b] = (qv[G1][b] + qv[G3][b]) + qv[G5][b];
        qv[G246][b] = (qv[G2][b] + qv[G4][b]) + qv[G6][b];
    }
}

/// Pseudocode 109 for one quantity, every subband.
#[allow(clippy::too_many_arguments)]
fn interpolate(
    prev: &Slot,
    sets: &[Slot; 2],
    n_sets: i32,
    interp: i32,
    tsl: &[i32; 2],
    n: usize,
    nts: i32,
    ip: &mut [Slot],
) {
    for t in 0..n {
        let ti = t as i32;
        for sb in 0..NSB {
            let v = if interp == 0 {
                if n_sets == 1 {
                    let delta = sets[0][sb] - prev[sb];
                    prev[sb] + (ti + 1) as f64 * delta / nts as f64
                } else if ti < nts / 2 {
                    prev[sb] + (ti + 1) as f64 * (sets[0][sb] - prev[sb]) / (nts / 2) as f64
                } else {
                    sets[0][sb]
                        + (ti - nts / 2 + 1) as f64 * (sets[1][sb] - sets[0][sb])
                            / (nts - nts / 2) as f64
                }
            } else if n_sets == 1 {
                if ti < tsl[0] { prev[sb] } else { sets[0][sb] }
            } else if ti < tsl[0] {
                prev[sb]
            } else if ti < tsl[1] {
                sets[0][sb]
            } else {
                sets[1][sb]
            };
            ip[t][sb] = v;
        }
    }
}

#[inline]
fn abs2(re: f64, im: f64) -> f64 {
    let h = re.hypot(im);
    h * h
}

/// Pseudocode 111 then 112-114 for decorrelator coefficients cd on n slots: input in vr/vi[14 .. 14 + n),
/// output in ur/ui[7 .. 7 + n); the history and ducker state in s.
pub fn decorr_run(
    s: &mut Decorr,
    cd: usize,
    n: usize,
    vr: &mut [Slot],
    vi: &mut [Slot],
    ur: &mut [Slot],
    ui: &mut [Slot],
) {
    vr[..HIST].copy_from_slice(&s.xr);
    vi[..HIST].copy_from_slice(&s.xi);
    ur[..MAXL].copy_from_slice(&s.yr);
    ui[..MAXL].copy_from_slice(&s.yi);
    for r in 0..3 {
        let [lo, hi, dl, l] = REG[r];
        let mut a = [0.0f64; MAXL + 1];
        let mut b = [0.0f64; MAXL + 1];
        a[0] = 1.0;
        for i in 1..=l {
            a[i] = COEF[cd][r][i - 1];
        }
        for i in 0..=l {
            b[i] = a[l - i];
        }
        for t in 0..n {
            let p = HIST + t;
            let q = MAXL + t;
            for sb in lo..hi {
                let mut yr = b[0] * vr[p - dl][sb];
                let mut yi = b[0] * vi[p - dl][sb];
                for i in 1..=l {
                    yr = yr + (b[i] * vr[p - i - dl][sb] - a[i] * ur[q - i][sb]);
                    yi = yi + (b[i] * vi[p - i - dl][sb] - a[i] * ui[q - i][sb]);
                }
                ur[q][sb] = yr;
                ui[q][sb] = yi;
            }
        }
    }
    s.xr.copy_from_slice(&vr[n..n + HIST]);
    s.xi.copy_from_slice(&vi[n..n + HIST]);
    s.yr.copy_from_slice(&ur[n..n + MAXL]);
    s.yi.copy_from_slice(&ui[n..n + MAXL]);
    let pb15 = sb_to_pb(15);
    for t in 0..n {
        let mut g = [0.0f64; ACPL_NB];
        let q = MAXL + t;
        for k in 0..ACPL_NB {
            let lo = GROUPS[k][0];
            let wd = GROUPS[k][1] - lo + 1;
            let mut e2 = [0.0f64; NSB];
            for i in 0..wd {
                e2[i] = abs2(ur[q][lo + i], ui[q][lo + i]);
            }
            let e = np_sum(&e2[..wd]);
            let pk = DUCK_ALPHA * s.peak[k];
            s.peak[k] = if pk < e { e } else { pk };
            s.smooth[k] = (1.0 - DUCK_ALPHA_SMOOTH) * s.smooth[k];
            s.smooth[k] = s.smooth[k] + DUCK_ALPHA_SMOOTH * e;
            s.spd[k] = (1.0 - DUCK_ALPHA_SMOOTH) * s.spd[k];
            s.spd[k] = s.spd[k] + DUCK_ALPHA_SMOOTH * (s.peak[k] - e);
            g[k] = if DUCK_GAMMA * s.spd[k] > s.smooth[k] {
                s.smooth[k] / (DUCK_GAMMA * (s.spd[k] + DUCK_EPSILON))
            } else {
                1.0
            };
        }
        for sb in 0..NSB {
            ur[q][sb] = ur[q][sb] * g[pb15[sb]];
            ui[q][sb] = ui[q][sb] * g[pb15[sb]];
        }
    }
}

/// acpl.upmix_frame / render for one frame of n (<= nts) slots: input the pair's slots in w.xr / w.xi[0..2],
/// output L, R, C, Ls, Rs in w.zr / w.zi[0..5]. f None = no A-CPL data (passthrough, state cleared).
pub fn acpl_run(s: &mut AcplState, w: &mut AcplWork, f: Option<&AcplFrame>, n: usize, nts: i32) {
    let gain_in = 1.0 + 2.0 * 0.5f64.sqrt();
    let sqrt2 = 2.0f64.sqrt();
    let none = match f {
        None => true,
        Some(f) => f.kind == GRP_NONE || (f.kind == GRP_CONCEALED && !s.warm),
    };
    if none {
        s.clear();
        for t in 0..n {
            for k in 0..5 {
                for sb in 0..NSB {
                    w.zr[k][t][sb] = if k < 2 { w.xr[k][t][sb] } else { 0.0 };
                    w.zi[k][t][sb] = if k < 2 { w.xi[k][t][sb] } else { 0.0 };
                }
            }
        }
        return;
    }
    let f = f.unwrap();
    if n == 0 {
        return;
    }
    let n_sets;
    let interp;
    let mut tsl = [0i32; 2];
    if f.kind == GRP_DATA {
        let map = sb_to_pb(f.cfg.num_param_bands);
        let mut qv = [[0.0f64; ACPL_NB]; NQ];
        n_sets = f.n_sets;
        for ps in 0..n_sets as usize {
            band_values(f, ps, &mut qv);
            for k in 0..NQ {
                for sb in 0..NSB {
                    w.sets[k][ps][sb] = qv[k][map[sb]];
                }
            }
        }
        if !s.warm {
            for k in 0..NQ {
                s.prev[k] = w.sets[k][0];
            }
        }
        interp = f.interp;
        tsl = f.ts;
    } else {
        n_sets = 1;
        for k in 0..NQ {
            w.sets[k][0] = s.prev[k];
        }
        interp = 0;
    }
    s.warm = true;
    for k in 0..NQ {
        interpolate(
            &s.prev[k],
            &w.sets[k],
            n_sets,
            interp,
            &tsl,
            n,
            nts,
            &mut w.ip[k],
        );
    }
    if f.kind == GRP_DATA {
        for k in 0..NQ {
            s.prev[k] = w.sets[k][n_sets as usize - 1];
        }
    }
    const QA: [usize; 3] = [G1, G3, G135];
    const QB: [usize; 3] = [G2, G4, G246];
    for t in 0..n {
        for sb in 0..NSB {
            let x0r = w.xr[0][t][sb] * gain_in;
            let x0i = w.xi[0][t][sb] * gain_in;
            let x1r = w.xr[1][t][sb] * gain_in;
            let x1i = w.xi[1][t][sb] * gain_in;
            for d in 0..3 {
                let ga = w.ip[QA[d]][t][sb];
                let gb = w.ip[QB[d]][t][sb];
                w.vr[d][HIST + t][sb] = x0r * ga + x1r * gb;
                w.vi[d][HIST + t][sb] = x0i * ga + x1i * gb;
            }
        }
    }
    for d in 0..3 {
        decorr_run(
            &mut s.d[d],
            d,
            n,
            &mut w.vr[d],
            &mut w.vi[d],
            &mut w.ur[d],
            &mut w.ui[d],
        );
    }
    for t in 0..n {
        let q = MAXL + t;
        for sb in 0..NSB {
            let x0r = w.xr[0][t][sb] * gain_in;
            let x0i = w.xi[0][t][sb] * gain_in;
            let x1r = w.xr[1][t][sb] * gain_in;
            let x1i = w.xi[1][t][sb] * gain_in;
            let y0r = w.ur[0][q][sb];
            let y0i = w.ui[0][q][sb];
            let y1r = w.ur[1][q][sb];
            let y1i = w.ui[1][q][sb];
            let y2r = 0.25 * w.ur[2][q][sb];
            let y2i = 0.25 * w.ui[2][q][sb];
            let ip = &w.ip;
            let g1 = ip[G1][t][sb];
            let g2 = ip[G2][t][sb];
            let g3 = ip[G3][t][sb];
            let g4 = ip[G4][t][sb];
            let g5 = ip[G5][t][sb];
            let g6 = ip[G6][t][sb];
            let g1a = ip[G1A1][t][sb];
            let g2a = ip[G2A1][t][sb];
            let g3a = ip[G3A2][t][sb];
            let g4a = ip[G4A2][t][sb];
            let b1 = ip[B1][t][sb];
            let b2 = ip[B2][t][sb];
            let b3 = ip[B3][t][sb];
            let b3a1 = ip[B3A1][t][sb];
            let b3a2 = ip[B3A2][t][sb];
            let nb3 = -b3;
            let mut z = [[0.0f64; 2]; 5];
            z[0][0] = 0.5 * ((x0r * (g1 + g1a) + x1r * (g2 + g2a)) + y0r * b1);
            z[0][1] = 0.5 * ((x0i * (g1 + g1a) + x1i * (g2 + g2a)) + y0i * b1);
            z[3][0] = 0.5 * ((x0r * (g1 - g1a) + x1r * (g2 - g2a)) - y0r * b1);
            z[3][1] = 0.5 * ((x0i * (g1 - g1a) + x1i * (g2 - g2a)) - y0i * b1);
            z[1][0] = 0.5 * ((x0r * (g3 + g3a) + x1r * (g4 + g4a)) + y1r * b2);
            z[1][1] = 0.5 * ((x0i * (g3 + g3a) + x1i * (g4 + g4a)) + y1i * b2);
            z[4][0] = 0.5 * ((x0r * (g3 - g3a) + x1r * (g4 - g4a)) - y1r * b2);
            z[4][1] = 0.5 * ((x0i * (g3 - g3a) + x1i * (g4 - g4a)) - y1i * b2);
            z[2][0] = 0.5 * (x0r * (g5 + g5) + x1r * (g6 + g6));
            z[2][1] = 0.5 * (x0i * (g5 + g5) + x1i * (g6 + g6));
            let mut c = b3 + b3a1;
            z[0][0] = z[0][0] + y2r * c;
            z[0][1] = z[0][1] + y2i * c;
            c = b3 - b3a1;
            z[3][0] = z[3][0] + y2r * c;
            z[3][1] = z[3][1] + y2i * c;
            c = b3 + b3a2;
            z[1][0] = z[1][0] + y2r * c;
            z[1][1] = z[1][1] + y2i * c;
            c = b3 - b3a2;
            z[4][0] = z[4][0] + y2r * c;
            z[4][1] = z[4][1] + y2i * c;
            c = nb3 + nb3;
            z[2][0] = z[2][0] + y2r * c;
            z[2][1] = z[2][1] + y2i * c;
            for k in 0..5 {
                let m = if k < 2 { 1.0 } else { sqrt2 };
                w.zr[k][t][sb] = if k < 2 { z[k][0] } else { z[k][0] * m };
                w.zi[k][t][sb] = if k < 2 { z[k][1] } else { z[k][1] * m };
            }
        }
    }
}

fn band_values_1ch(f: &Acpl1Frame, ps: usize, a: &mut [f64; ACPL_NB], be: &mut [f64; ACPL_NB]) {
    let qm = if f.cfg.quant_mode != 0 { 1 } else { 0 };
    for b in 0..f.cfg.num_param_bands.max(0) as usize {
        let qa = clampi(f.q[0][ps][b], Q_LO[0][qm], Q_HI[0][qm]) as usize;
        let qb = clampi(f.q[1][ps][b], Q_LO[1][qm], Q_HI[1][qm]) as usize;
        if qm == 1 {
            a[b] = ALPHA_COARSE[qa];
            be[b] = BETA_COARSE[qb][IBETA_COARSE[qa]];
        } else {
            a[b] = ALPHA_FINE[qa];
            be[b] = BETA_FINE[qb][IBETA_FINE[qa]];
        }
    }
}

/// acpl.render_1ch for one frame of n slots and nm (1 or 2) modules. Module m's core channel is w.xr / w.xi[m],
/// its residual w.zr / w.zi[m] (has_res false: none); z0 goes to w.zr / w.zi[2 + m], z1 to z1r / z1i[m].
#[allow(clippy::too_many_arguments)]
pub fn acpl1_run(
    s: &mut AcplState,
    w: &mut AcplWork,
    frames: Option<&[Acpl1Frame; 2]>,
    kind: i32,
    nm: usize,
    n: usize,
    nts: i32,
    split: bool,
    dec: i32,
    has_res: bool,
    z1r: &mut [Vec<Slot>],
    z1i: &mut [Vec<Slot>],
) {
    if kind == GRP_NONE || (kind == GRP_CONCEALED && !s.warm) {
        s.clear();
        for m in 0..nm {
            for t in 0..n {
                for sb in 0..NSB {
                    let ar = w.xr[m][t][sb];
                    let ai = w.xi[m][t][sb];
                    let br = if has_res { w.zr[m][t][sb] } else { 0.0 };
                    let bi = if has_res { w.zi[m][t][sb] } else { 0.0 };
                    if split {
                        w.zr[2 + m][t][sb] = ar + br;
                        w.zi[2 + m][t][sb] = ai + bi;
                        z1r[m][t][sb] = ar - br;
                        z1i[m][t][sb] = ai - bi;
                    } else {
                        w.zr[2 + m][t][sb] = ar;
                        w.zi[2 + m][t][sb] = ai;
                        z1r[m][t][sb] = 0.0;
                        z1i[m][t][sb] = 0.0;
                    }
                }
            }
        }
        return;
    }
    if n == 0 {
        return;
    }
    for m in 0..nm {
        let mut interp = 0;
        let mut n_sets = 1;
        let mut tsl = [0i32; 2];
        if kind == GRP_DATA {
            let f = &frames.unwrap()[m];
            let map = sb_to_pb(f.cfg.num_param_bands);
            let mut av = [0.0f64; ACPL_NB];
            let mut bv = [0.0f64; ACPL_NB];
            n_sets = f.n_sets;
            for ps in 0..n_sets as usize {
                band_values_1ch(f, ps, &mut av, &mut bv);
                for sb in 0..NSB {
                    w.sets[2 * m][ps][sb] = av[map[sb]];
                    w.sets[2 * m + 1][ps][sb] = bv[map[sb]];
                }
            }
            if !s.warm {
                for k in 0..2 {
                    s.prev[2 * m + k] = w.sets[2 * m + k][0];
                }
            }
            interp = f.interp;
            tsl = f.ts;
        } else {
            for k in 0..2 {
                w.sets[2 * m + k][0] = s.prev[2 * m + k];
            }
        }
        for k in 0..2 {
            interpolate(
                &s.prev[2 * m + k],
                &w.sets[2 * m + k],
                n_sets,
                interp,
                &tsl,
                n,
                nts,
                &mut w.ip[2 * m + k],
            );
        }
        if kind == GRP_DATA {
            for k in 0..2 {
                s.prev[2 * m + k] = w.sets[2 * m + k][n_sets as usize - 1];
            }
            s.qb[m] = frames.unwrap()[m].cfg.qmf_band;
        }
    }
    s.warm = true;
    for m in 0..nm {
        for t in 0..n {
            for sb in 0..NSB {
                w.vr[m][HIST + t][sb] = 2.0 * w.xr[m][t][sb];
                w.vi[m][HIST + t][sb] = 2.0 * w.xi[m][t][sb];
            }
        }
        let cd = if dec >= 0 { dec as usize } else { m };
        decorr_run(
            &mut s.d[m],
            cd,
            n,
            &mut w.vr[m],
            &mut w.vi[m],
            &mut w.ur[m],
            &mut w.ui[m],
        );
    }
    for m in 0..nm {
        let qb = s.qb[m];
        for t in 0..n {
            for sb in 0..NSB {
                let xr2 = 2.0 * w.xr[m][t][sb];
                let xi2 = 2.0 * w.xi[m][t][sb];
                if (sb as i32) < qb {
                    let br = if has_res { 2.0 * w.zr[m][t][sb] } else { 0.0 };
                    let bi = if has_res { 2.0 * w.zi[m][t][sb] } else { 0.0 };
                    w.zr[2 + m][t][sb] = 0.5 * (xr2 + br);
                    w.zi[2 + m][t][sb] = 0.5 * (xi2 + bi);
                    z1r[m][t][sb] = 0.5 * (xr2 - br);
                    z1i[m][t][sb] = 0.5 * (xi2 - bi);
                } else {
                    let a = w.ip[2 * m][t][sb];
                    let b = w.ip[2 * m + 1][t][sb];
                    let yr = w.ur[m][MAXL + t][sb];
                    let yi = w.ui[m][MAXL + t][sb];
                    w.zr[2 + m][t][sb] = 0.5 * (xr2 * (1.0 + a) + yr * b);
                    w.zi[2 + m][t][sb] = 0.5 * (xi2 * (1.0 + a) + yi * b);
                    z1r[m][t][sb] = 0.5 * (xr2 * (1.0 - a) - yr * b);
                    z1i[m][t][sb] = 0.5 * (xi2 * (1.0 - a) - yi * b);
                }
            }
        }
    }
}
