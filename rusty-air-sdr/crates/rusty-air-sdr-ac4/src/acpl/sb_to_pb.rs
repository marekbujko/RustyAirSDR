// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub(super) fn sb_to_pb(nb: i32) -> [usize; NSB] {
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

pub(super) fn clampi(v: i32, lo: i32, hi: i32) -> i32 {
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

pub(super) fn band_values(f: &AcplFrame, ps: usize, qv: &mut [[f64; ACPL_NB]; NQ]) {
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
pub(super) fn interpolate(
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
pub(super) fn abs2(re: f64, im: f64) -> f64 {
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

pub(super) fn band_values_1ch(
    f: &Acpl1Frame,
    ps: usize,
    a: &mut [f64; ACPL_NB],
    be: &mut [f64; ACPL_NB],
) {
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
