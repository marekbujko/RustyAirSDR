// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl QmfTables {
    pub fn new() -> QmfTables {
        let pi = std::f64::consts::PI;
        let mut q = QmfTables {
            mre: vec![[0.0; NSB]; 2 * NSB],
            mim: vec![[0.0; NSB]; 2 * NSB],
            nre: vec![[0.0; 2 * NSB]; NSB],
            nim: vec![[0.0; 2 * NSB]; NSB],
        };
        for sb in 0..NSB {
            for n in 0..2 * NSB {
                let ph = black_box((pi / 128.0 * (sb as f64 + 0.5)) * (2 * n as i32 - 1) as f64);
                q.mre[n][sb] = ph.cos();
                q.mim[n][sb] = ph.sin();
            }
        }
        for n in 0..2 * NSB {
            for sb in 0..NSB {
                let ph = black_box((pi / 128.0 * (sb as f64 + 0.5)) * (2 * n as i32 - 255) as f64);
                q.nre[sb][n] = ph.cos() / 64.0;
                q.nim[sb][n] = ph.sin() / 64.0;
            }
        }
        q
    }
}

impl Default for QmfTables {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
pub(super) fn np_min(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return a;
    }
    if b.is_nan() {
        return b;
    }
    if a <= b { a } else { b }
}

#[inline]
pub(super) fn np_max(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return a;
    }
    if b.is_nan() {
        return b;
    }
    if a >= b { a } else { b }
}

/// One slot of analysis.
pub fn qmf_analyse_slot(
    q: &QmfTables,
    filt: &mut [f64; NWIN],
    x: &[f64],
    ore: &mut Slot,
    oim: &mut Slot,
) {
    filt.copy_within(0..NWIN - NSB, NSB);
    for i in 0..NSB {
        filt[i] = x[NSB - 1 - i];
    }
    let mut z = [0.0f64; NWIN];
    for i in 0..NWIN {
        z[i] = filt[i] * QWIN[i];
    }
    let mut u = [0.0f64; 2 * NSB];
    u.copy_from_slice(&z[..2 * NSB]);
    for k in 1..5 {
        for i in 0..2 * NSB {
            u[i] += z[k * 2 * NSB + i];
        }
    }
    let mut ar = [0.0f64; NSB];
    let mut ai = [0.0f64; NSB];
    for i in 0..2 * NSB {
        let mr = &q.mre[i];
        let mi = &q.mim[i];
        let ui = u[i];
        for sb in 0..NSB {
            ar[sb] += mr[sb] * ui;
        }
        for sb in 0..NSB {
            ai[sb] += mi[sb] * ui;
        }
    }
    *ore = ar;
    *oim = ai;
}

/// One slot of synthesis.
pub fn qmf_synth_slot(q: &QmfTables, filt: &mut [f64], qre: &Slot, qim: &Slot, o: &mut [f64]) {
    filt.copy_within(0..10 * 2 * NSB - 2 * NSB, 2 * NSB);
    let mut acc = [0.0f64; 2 * NSB];
    for sb in 0..NSB {
        let nr = &q.nre[sb];
        let ni = &q.nim[sb];
        let a = qre[sb];
        let b = qim[sb];
        for n in 0..2 * NSB {
            acc[n] += nr[n] * a - ni[n] * b;
        }
    }
    filt[..2 * NSB].copy_from_slice(&acc);
    let mut g = [0.0f64; NWIN];
    for n in 0..5 {
        for i in 0..NSB {
            g[128 * n + i] = filt[256 * n + i];
        }
        for i in 0..NSB {
            g[128 * n + NSB + i] = filt[256 * n + 192 + i];
        }
    }
    for i in 0..NSB {
        o[i] = g[i] * QWIN[i];
    }
    for r in 1..10 {
        for i in 0..NSB {
            o[i] += g[r * NSB + i] * QWIN[r * NSB + i];
        }
    }
}

#[inline]
pub(super) fn qi(ts: i64) -> usize {
    (ts % QRING) as usize
}

pub(super) fn ring() -> Ring {
    zslots(QRING as usize)
}

pub(super) fn pow2(x: f64) -> Option<f64> {
    let r = 2f64.powf(x);
    if r.is_infinite() { None } else { Some(r) }
}

pub(super) fn env_a(qmode: i32) -> f64 {
    if qmode == 0 { 2.0 } else { 1.0 }
}

pub(super) fn effective(f: &AspxFrame) -> bool {
    f.kind != GRP_NONE && f.has_tab
}

pub(super) fn polyfit3(n: usize, x: &[f64], y: &[f64]) -> [f64; 4] {
    let mut a = [[0.0f64; 4]; 4];
    let mut v = [0.0f64; 4];
    let mut cf = [0.0f64; 4];
    for r in 0..4 {
        for c in 0..4 {
            let mut s = 0.0;
            for i in 0..n {
                s += x[i].powf((r + c) as f64);
            }
            a[r][c] = s;
        }
        let mut s = 0.0;
        for i in 0..n {
            s += x[i].powf(r as f64) * y[i];
        }
        v[r] = s;
    }
    for c in 0..4 {
        let mut pv = c;
        let mut best = a[c][c].abs();
        for r in c + 1..4 {
            if a[r][c].abs() > best {
                best = a[r][c].abs();
                pv = r;
            }
        }
        if pv != c {
            a.swap(c, pv);
            v.swap(c, pv);
        }
        if a[c][c] == 0.0 {
            continue;
        }
        for r in c + 1..4 {
            let f = a[r][c] / a[c][c];
            for k in c..4 {
                a[r][k] = a[r][k] - f * a[c][k];
            }
            v[r] = v[r] - f * v[c];
        }
    }
    for r in (0..4).rev() {
        let mut s = v[r];
        for k in r + 1..4 {
            s = s - a[r][k] * cf[k];
        }
        cf[r] = if a[r][r] != 0.0 { s / a[r][r] } else { 0.0 };
    }
    [cf[3], cf[2], cf[1], cf[0]]
}

/// Pseudocode 82 + 91 (map_scf)
#[allow(clippy::too_many_arguments)]
pub(super) fn map_scf(
    q: &[[i64; MAX_SBG]; MAX_ENV],
    nq: &[i32; MAX_ENV],
    n_env: usize,
    t: &AspxTab,
    fr: &AspxFraming,
    n_sb: usize,
    a: f64,
    out: &mut Mat,
) -> bool {
    for k in 0..n_sb {
        for e in 0..n_env {
            out[k][e] = 0.0;
        }
    }
    for e in 0..n_env {
        let tbl = if fr.freq_res[e] != 0 { &t.hi } else { &t.lo };
        let len = (if fr.freq_res[e] != 0 { t.n_hi } else { t.n_lo }) + 1;
        for s in 0..nq[e].max(0) as usize {
            if s as i32 + 1 >= len {
                break;
            }
            let lo = tbl[s] - t.sbx;
            let mut hi = tbl[s + 1] - t.sbx;
            if hi > n_sb as i32 {
                hi = n_sb as i32;
            }
            let Some(v) = pow2(q[e][s] as f64 / a) else {
                return false;
            };
            let v = ENV_SCALE * v;
            for k in lo.max(0)..hi {
                out[k as usize][e] = v;
            }
        }
    }
    true
}

/// Pseudocode 84 (map_scf_joint)
#[allow(clippy::too_many_arguments)]
pub(super) fn map_scf_joint(
    qa: &[[i64; MAX_SBG]; MAX_ENV],
    na: &[i32; MAX_ENV],
    qb: &[[i64; MAX_SBG]; MAX_ENV],
    nb: &[i32; MAX_ENV],
    n_env: usize,
    t: &AspxTab,
    fr: &AspxFraming,
    n_sb: usize,
    a: f64,
    am: &mut Mat,
    bm: &mut Mat,
) -> bool {
    for k in 0..n_sb {
        for e in 0..n_env {
            am[k][e] = 0.0;
            bm[k][e] = 0.0;
        }
    }
    for e in 0..n_env {
        let tbl = if fr.freq_res[e] != 0 { &t.hi } else { &t.lo };
        let len = (if fr.freq_res[e] != 0 { t.n_hi } else { t.n_lo }) + 1;
        let m = na[e].min(nb[e]);
        for s in 0..m.max(0) as usize {
            if s as i32 + 1 >= len {
                break;
            }
            let mut lo = tbl[s] - t.sbx;
            if lo < 0 {
                lo = 0;
            }
            let mut hi = tbl[s + 1] - t.sbx;
            if hi > n_sb as i32 {
                hi = n_sb as i32;
            }
            if hi <= lo {
                continue;
            }
            let va = qa[e][s] as f64;
            let vb = qb[e][s] as f64;
            let Some(nom) = pow2(va / a + 1.0) else {
                return false;
            };
            let nom = nom * ENV_SCALE;
            let Some(pa) = pow2(PAN_OFFSET as f64 - vb / a) else {
                return false;
            };
            let Some(pb) = pow2(vb / a - PAN_OFFSET as f64) else {
                return false;
            };
            for k in lo..hi {
                am[k as usize][e] = nom / (1.0 + pa);
                bm[k as usize][e] = nom / (1.0 + pb);
            }
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub(super) fn map_noise_joint(
    qa: &[[i64; MAX_NOISE]; 2],
    ne_a: i32,
    qb: &[[i64; MAX_NOISE]; 2],
    ne_b: i32,
    t: &AspxTab,
    n_sb: usize,
    n_env: usize,
    am: &mut Mat,
    bm: &mut Mat,
) -> bool {
    for k in 0..n_sb {
        for e in 0..n_env {
            am[k][e] = 0.0;
            bm[k][e] = 0.0;
        }
    }
    for e in 0..n_env {
        let ia = if (e as i32) < ne_a - 1 {
            e as i32
        } else {
            ne_a - 1
        } as usize;
        let ib = if (e as i32) < ne_b - 1 {
            e as i32
        } else {
            ne_b - 1
        } as usize;
        for s in 0..t.n_noise.max(0) as usize {
            let mut lo = t.noise[s] - t.sbx;
            let mut hi = t.noise[s + 1] - t.sbx;
            let va = qa[ia][s];
            let vb = qb[ib][s];
            if lo < 0 {
                lo = 0;
            }
            if hi > n_sb as i32 {
                hi = n_sb as i32;
            }
            if hi <= lo {
                continue;
            }
            let (Some(nom), Some(pa), Some(pb)) = (
                pow2((NOISE_FLOOR_OFFSET.wrapping_sub(va).wrapping_add(1)) as f64),
                pow2(PAN_OFFSET.wrapping_sub(vb) as f64),
                pow2(vb.wrapping_sub(PAN_OFFSET) as f64),
            ) else {
                return false;
            };
            for k in lo..hi {
                am[k as usize][e] = nom / (1.0 + pa);
                bm[k as usize][e] = nom / (1.0 + pb);
            }
        }
    }
    true
}

pub(super) fn map_noise(
    q: &[[i64; MAX_NOISE]; 2],
    ne: i32,
    t: &AspxTab,
    n_sb: usize,
    n_env: usize,
    out: &mut Mat,
) -> bool {
    let mut dq = [[0.0f64; MAX_NOISE]; 2];
    for e in 0..ne.max(0) as usize {
        for s in 0..t.n_noise.max(0) as usize {
            match pow2(NOISE_FLOOR_OFFSET.wrapping_sub(q[e][s]) as f64) {
                Some(v) => dq[e][s] = v,
                None => return false,
            }
        }
    }
    for k in 0..n_sb {
        for e in 0..n_env {
            out[k][e] = 0.0;
        }
    }
    for e in 0..n_env {
        let src = if (e as i32) < ne - 1 {
            e as i32
        } else {
            ne - 1
        } as usize;
        for s in 0..t.n_noise.max(0) as usize {
            let mut lo = t.noise[s] - t.sbx;
            let mut hi = t.noise[s + 1] - t.sbx;
            if lo < 0 {
                lo = 0;
            }
            if hi > n_sb as i32 {
                hi = n_sb as i32;
            }
            for k in lo..hi {
                out[k as usize][e] = dq[src][s];
            }
        }
    }
    true
}
