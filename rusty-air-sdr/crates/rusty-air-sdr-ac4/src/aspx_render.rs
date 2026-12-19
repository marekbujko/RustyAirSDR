// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! A-SPX rendering of one channel pair, streaming: the 64-band complex QMF bank, HF generation, envelope
//! reconstruction, dequantisation, estimation and adjustment, and the per-frame loop (TS 103 190-1 5.7.3, 5.7.4,
//! 5.7.6), with the A-CPL upmix and dialogue enhancement of the pair. Port of libac4dec `aspx_render.c`, same
//! arithmetic in the same order.
//!
//! Core frames go in one at a time; the output for frame j comes out when core frame j + 1 has gone in (the
//! frame's envelopes reach into the next frame). The QMF bank delays the pair by 577 samples.

use std::hint::black_box;

use crate::acpl::{AcplState, AcplWork, Slot, acpl_run, acpl1_run, zslots};
use crate::aspx::{
    Acpl1Frame, AcplFrame, AspxChd, AspxFraming, AspxGrp, AspxTab, GRP_CONCEALED, GRP_NONE,
    MAX_ENV, MAX_NOISE, MAX_NTS, MAX_SBG,
};
use crate::bits::np_sum;
use crate::de::{DE_HOLD, DeEntry, DeMat, de_apply, de_frame};
use crate::tables::{AC4T_ASPX_NOISE as ASPX_NOISE, AC4T_QWIN as QWIN};
use crate::{DEFAULT_FRAME, MAX_FRAME};

const NSB: usize = 64;
const NWIN: usize = 640;
pub const QRING: i64 = 128;
const NOISE_FLOOR_OFFSET: i64 = 6;
const PAN_OFFSET: i64 = 12;
const EPSILON: f64 = 1.0;
const EPSILON0: f64 = 1e-12;
const LIM_GAIN: f64 = 1.41254;
const MAX_SIG_GAIN: f64 = 1e5;
const MAX_BOOST_FACT: f64 = 1.584893192;

/// The QMF matrices, stored transposed (analysis [n][sb], synthesis [sb][n]).
pub struct QmfTables {
    mre: Vec<[f64; NSB]>,
    mim: Vec<[f64; NSB]>,
    nre: Vec<[f64; 2 * NSB]>,
    nim: Vec<[f64; 2 * NSB]>,
}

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
fn np_min(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return a;
    }
    if b.is_nan() {
        return b;
    }
    if a <= b { a } else { b }
}

#[inline]
fn np_max(a: f64, b: f64) -> f64 {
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

/// One frame's A-SPX data as the renderer takes it.
#[derive(Clone, Copy, Default)]
pub struct AspxFrame {
    pub kind: i32,
    pub has_tab: bool,
    pub tab: AspxTab,
    pub preflat: i32,
    pub interpolation: i32,
    pub g: AspxGrp,
    pub acpl: AcplFrame,
    pub acpl1_kind: i32,
    pub acpl1: [Acpl1Frame; 2],
    pub de: DeEntry,
}

#[inline]
fn qi(ts: i64) -> usize {
    (ts % QRING) as usize
}

type Ring = Vec<Slot>;
type Mat = [[f64; MAX_ENV]; NSB];

fn ring() -> Ring {
    zslots(QRING as usize)
}

/// One channel pair's A-SPX renderer.
pub struct AspxPair {
    pub fl: i32,
    pub nts: i32,
    pub tia: i32,
    pub nats: i32,
    pub tso: i32,
    pub n_in: i64,
    ana: [[f64; NWIN]; 2],
    are: [Ring; 2],
    aim: [Ring; 2],
    chirp: [[f64; MAX_NOISE]; 2],
    tna_prev: [[usize; MAX_NOISE]; 2],
    n_tna: [i32; 2],
    sine_sb: [[u8; 64]; 2],
    n_sine_sb: [i32; 2],
    sine_idx: [i32; 2],
    syn: [Vec<f64>; 2],
    qre: [Ring; 2],
    qim: [Ring; 2],
    sprev: [[i64; MAX_SBG]; 2],
    sprev_n: [i32; 2],
    sprev_res: [i32; 2],
    sprev_valid: [bool; 2],
    nprev: [[i64; MAX_NOISE]; 2],
    nprev_n: [i32; 2],
    nprev_valid: [bool; 2],
    idx_noise: i32,
    prev: Box<AspxFrame>,
    pub tab: AspxTab,
    pub has_tab: bool,
    core: [Vec<f64>; 2],
    pub hot_left: i32,
    pub n_applied: i64,
    pub acpl_on: i32,
    pub acpl_dec: i32,
    rana: [[f64; NWIN]; 2],
    rre: [Ring; 2],
    rim: [Ring; 2],
    acpl: AcplState,
    acpl_work: AcplWork,
    ure: Vec<Ring>,
    uim: Vec<Ring>,
    tmp1r: Vec<Vec<Slot>>,
    tmp1i: Vec<Vec<Slot>>,
    usyn: Vec<Vec<f64>>,
    pub upout: Vec<Vec<f64>>,
    pub de_on: i32,
    pub de_ch: [i32; 2],
    pub de_level: f64,
    de_prev: DeMat,
    dre: [Ring; 2],
    dim: [Ring; 2],
    dsyn: [Vec<f64>; 2],
    de_valid: i64,
    pub deout: [Vec<f64>; 2],
}

const NEW_CHIRP: [[f64; 4]; 4] = [
    [0.0, 0.6, 0.9, 0.98],
    [0.6, 0.75, 0.9, 0.98],
    [0.0, 0.75, 0.9, 0.98],
    [0.0, 0.75, 0.9, 0.98],
];
const SINE_RE: [f64; 4] = [1.0, 0.0, -1.0, 0.0];
const SINE_IM: [f64; 4] = [0.0, 1.0, 0.0, -1.0];
const ENV_SCALE: f64 = 64.0 * 2.0 * 1536.0;

fn pow2(x: f64) -> Option<f64> {
    let r = 2f64.powf(x);
    if r.is_infinite() { None } else { Some(r) }
}

fn env_a(qmode: i32) -> f64 {
    if qmode == 0 { 2.0 } else { 1.0 }
}

fn effective(f: &AspxFrame) -> bool {
    f.kind != GRP_NONE && f.has_tab
}

fn polyfit3(n: usize, x: &[f64], y: &[f64]) -> [f64; 4] {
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
fn map_scf(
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
fn map_scf_joint(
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
fn map_noise_joint(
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

fn map_noise(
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

/// Pseudocodes 94..101 (aspx_envadj.adjust)
#[allow(clippy::too_many_arguments)]
fn adjust(
    t: &AspxTab,
    n_sb: usize,
    n_env: usize,
    sig: &Mat,
    est: &Mat,
    noise: &Mat,
    fr: &AspxFraming,
    sidx: &[[u8; MAX_ENV]; NSB],
    area: &[[u8; MAX_ENV]; NSB],
    gain_out: &mut Mat,
    noise_out: &mut Mat,
    sine_out: &mut Mat,
) {
    let mut tr = [false; MAX_ENV];
    let mut gain = [[0.0f64; MAX_ENV]; NSB];
    let mut noise_lev = [[0.0f64; MAX_ENV]; NSB];
    let mut maxg = [[0.0f64; MAX_ENV]; NSB];
    let mut lim_gain = [[0.0f64; MAX_ENV]; NSB];
    let mut noise_lim = [[0.0f64; MAX_ENV]; NSB];
    let mut boost = [[0.0f64; MAX_ENV]; NSB];
    let mut sine_lev = [[0.0f64; MAX_ENV]; NSB];
    for e in 0..n_env {
        tr[e] = e as i32 == fr.tsg_ptr || e as i32 == fr.sine_at_end;
    }
    for k in 0..n_sb {
        for e in 0..n_env {
            gain[k][e] = if tr[e] {
                (sig[k][e] / (EPSILON + est[k][e])).sqrt()
            } else {
                (sig[k][e] / (EPSILON + est[k][e]) / (1.0 + noise[k][e])).sqrt()
            };
            let snf = sig[k][e] / (1.0 + noise[k][e]);
            noise_lev[k][e] = (snf * noise[k][e]).sqrt();
            sine_lev[k][e] = (snf * sidx[k][e] as f64).sqrt();
            if area[k][e] != 0 {
                gain[k][e] = (sig[k][e] * noise[k][e]
                    / ((EPSILON + est[k][e]) * (1.0 + noise[k][e])))
                    .sqrt();
            }
            maxg[k][e] = 0.0;
            boost[k][e] = 1.0;
        }
    }
    let groups = |i: usize| -> Option<(usize, usize)> {
        let mut lo = t.lim[i] - t.sbx;
        let mut hi = t.lim[i + 1] - t.sbx;
        if lo < 0 {
            lo = 0;
        }
        if hi > n_sb as i32 {
            hi = n_sb as i32;
        }
        if hi <= lo {
            None
        } else {
            Some((lo as usize, hi as usize))
        }
    };
    for i in 0..(t.n_lim - 1).max(0) as usize {
        let Some((lo, hi)) = groups(i) else { continue };
        for e in 0..n_env {
            let mut nom = 0.0;
            let mut den = 0.0;
            for k in lo..hi {
                nom += sig[k][e];
            }
            for k in lo..hi {
                den += est[k][e];
            }
            den = EPSILON0 + den;
            let v = np_min((nom / den).sqrt() * LIM_GAIN, MAX_SIG_GAIN);
            for k in lo..hi {
                maxg[k][e] = v;
            }
        }
    }
    for k in 0..n_sb {
        for e in 0..n_env {
            if maxg[k][e] == 0.0 {
                maxg[k][e] = MAX_SIG_GAIN;
            }
            lim_gain[k][e] = np_min(gain[k][e], maxg[k][e]);
            let ratio = if gain[k][e] > 0.0 {
                maxg[k][e] / np_max(gain[k][e], 1e-30)
            } else {
                1.0
            };
            noise_lim[k][e] = np_min(noise_lev[k][e], noise_lev[k][e] * ratio);
        }
    }
    for i in 0..(t.n_lim - 1).max(0) as usize {
        let Some((lo, hi)) = groups(i) else { continue };
        for e in 0..n_env {
            let mut nom = 0.0;
            let mut den = 0.0;
            let mut dn = 0.0;
            let mut ds = 0.0;
            for k in lo..hi {
                nom += sig[k][e];
            }
            nom = EPSILON0 + nom;
            for k in lo..hi {
                den += est[k][e] * (lim_gain[k][e] * lim_gain[k][e]);
            }
            den = EPSILON0 + den;
            for k in lo..hi {
                ds += sine_lev[k][e] * sine_lev[k][e];
            }
            den = den + ds;
            for k in lo..hi {
                dn += if sine_lev[k][e] == 0.0 && !tr[e] {
                    noise_lim[k][e] * noise_lim[k][e]
                } else {
                    0.0
                };
            }
            den = den + dn;
            let v = np_min((nom / den).sqrt(), MAX_BOOST_FACT);
            for k in lo..hi {
                boost[k][e] = v;
            }
        }
    }
    for k in 0..n_sb {
        for e in 0..n_env {
            gain_out[k][e] = lim_gain[k][e] * boost[k][e];
            noise_out[k][e] = noise_lim[k][e] * boost[k][e];
            sine_out[k][e] = sine_lev[k][e] * boost[k][e];
        }
    }
}

const COMPAND_ALPHA: f64 = 0.65;

impl AspxPair {
    /// A pair on the time grid of frame length fl (Table 192 / Pseudocode 75a), everything else cleared.
    pub fn new(fl: i32) -> AspxPair {
        let hf = if fl >= 1536 { 6 } else { 3 };
        let nts = fl / 64;
        let tia = if fl >= 1536 { 2 } else { 1 };
        AspxPair {
            fl,
            nts,
            tia,
            nats: nts / tia,
            tso: nts - hf,
            n_in: 0,
            ana: [[0.0; NWIN]; 2],
            are: [ring(), ring()],
            aim: [ring(), ring()],
            chirp: [[0.0; MAX_NOISE]; 2],
            tna_prev: [[0; MAX_NOISE]; 2],
            n_tna: [0; 2],
            sine_sb: [[0; 64]; 2],
            n_sine_sb: [0; 2],
            sine_idx: [-1, -1],
            syn: [vec![0.0; 1280], vec![0.0; 1280]],
            qre: [ring(), ring()],
            qim: [ring(), ring()],
            sprev: [[0; MAX_SBG]; 2],
            sprev_n: [0; 2],
            sprev_res: [0; 2],
            sprev_valid: [false; 2],
            nprev: [[0; MAX_NOISE]; 2],
            nprev_n: [0; 2],
            nprev_valid: [false; 2],
            idx_noise: 0,
            prev: Box::default(),
            tab: AspxTab::default(),
            has_tab: false,
            core: [vec![0.0; MAX_FRAME + 577], vec![0.0; MAX_FRAME + 577]],
            hot_left: 0,
            n_applied: 0,
            acpl_on: 0,
            acpl_dec: 0,
            rana: [[0.0; NWIN]; 2],
            rre: [ring(), ring()],
            rim: [ring(), ring()],
            acpl: AcplState::new(),
            acpl_work: AcplWork::new(),
            ure: (0..5).map(|_| ring()).collect(),
            uim: (0..5).map(|_| ring()).collect(),
            tmp1r: vec![zslots(MAX_NTS), zslots(MAX_NTS)],
            tmp1i: vec![zslots(MAX_NTS), zslots(MAX_NTS)],
            usyn: vec![vec![0.0; 1280]; 5],
            upout: vec![vec![0.0; MAX_FRAME]; 5],
            de_on: 0,
            de_ch: [0; 2],
            de_level: 0.0,
            de_prev: DeMat::default(),
            dre: [ring(), ring()],
            dim: [ring(), ring()],
            dsyn: [vec![0.0; 1280], vec![0.0; 1280]],
            de_valid: 0,
            deout: [vec![0.0; MAX_FRAME], vec![0.0; MAX_FRAME]],
        }
    }

    pub fn init(&mut self, fl: i32) {
        *self = AspxPair::new(fl);
    }

    pub fn reset(&mut self) {
        self.init(DEFAULT_FRAME as i32);
    }

    fn ana_at(&self, c: usize, ts: i64, nts: i64, sb: usize) -> (f64, f64) {
        if ts < 0 || ts >= nts {
            return (0.0, 0.0);
        }
        (self.are[c][qi(ts)][sb], self.aim[c][qi(ts)][sb])
    }

    /// Pseudocodes 86, 87 for subbands below sba
    #[allow(clippy::type_complexity)]
    fn tna_alpha(
        &self,
        c: usize,
        sba: i32,
        a0: i64,
        nts: i64,
    ) -> ([f64; 64], [f64; 64], [f64; 64], [f64; 64]) {
        let mut a0r = [0.0f64; 64];
        let mut a0i = [0.0f64; 64];
        let mut a1r = [0.0f64; 64];
        let mut a1i = [0.0f64; 64];
        let hf = if self.fl >= 1536 { 6 } else { 3 };
        for sb in 0..sba.max(0) as usize {
            let mut cr = [[0.0f64; 3]; 3];
            let mut ci = [[0.0f64; 3]; 3];
            let mut m = 0;
            while m < self.nts + hf {
                let mut xr = [0.0f64; 3];
                let mut xi = [0.0f64; 3];
                for i in 0..3 {
                    (xr[i], xi[i]) = self.ana_at(c, a0 + m as i64 - 2 * i as i64, nts, sb);
                }
                cr[0][1] += xr[0] * xr[1] + xi[0] * xi[1];
                ci[0][1] += xi[0] * xr[1] - xr[0] * xi[1];
                cr[0][2] += xr[0] * xr[2] + xi[0] * xi[2];
                ci[0][2] += xi[0] * xr[2] - xr[0] * xi[2];
                cr[1][1] += xr[1] * xr[1] + xi[1] * xi[1];
                ci[1][1] += xi[1] * xr[1] - xr[1] * xi[1];
                cr[1][2] += xr[1] * xr[2] + xi[1] * xi[2];
                ci[1][2] += xi[1] * xr[2] - xr[1] * xi[2];
                cr[2][2] += xr[2] * xr[2] + xi[2] * xi[2];
                ci[2][2] += xi[2] * xr[2] - xr[2] * xi[2];
                m += 2;
            }
            let m12 = cr[1][2].hypot(ci[1][2]);
            let mut dr = cr[2][2] * cr[1][1] - ci[2][2] * ci[1][1];
            let di = cr[2][2] * ci[1][1] + ci[2][2] * cr[1][1];
            dr = dr - m12 * m12 * (1.0 / (1.0 + 9.5367431640625e-07));
            a1r[sb] = 0.0;
            a1i[sb] = 0.0;
            if !(dr == 0.0 && di == 0.0) {
                let pr = (cr[0][1] * cr[1][2] - ci[0][1] * ci[1][2])
                    - (cr[0][2] * cr[1][1] - ci[0][2] * ci[1][1]);
                let pi = (cr[0][1] * ci[1][2] + ci[0][1] * cr[1][2])
                    - (cr[0][2] * ci[1][1] + ci[0][2] * cr[1][1]);
                let den = dr * dr + di * di;
                a1r[sb] = (pr * dr + pi * di) / den;
                a1i[sb] = (pi * dr - pr * di) / den;
            }
            a0r[sb] = 0.0;
            a0i[sb] = 0.0;
            if !(cr[1][1] == 0.0 && ci[1][1] == 0.0) {
                let tr = a1r[sb] * cr[1][2] + a1i[sb] * ci[1][2];
                let ti = a1i[sb] * cr[1][2] - a1r[sb] * ci[1][2];
                let den = cr[1][1] * cr[1][1] + ci[1][1] * ci[1][1];
                let nr = -cr[0][1] + tr;
                let ni = -ci[0][1] + ti;
                a0r[sb] = (nr * cr[1][1] + ni * ci[1][1]) / den;
                a0i[sb] = (ni * cr[1][1] - nr * ci[1][1]) / den;
            }
            if a0r[sb].hypot(a0i[sb]) >= 4.0 || a1r[sb].hypot(a1i[sb]) >= 4.0 {
                a0r[sb] = 0.0;
                a0i[sb] = 0.0;
                a1r[sb] = 0.0;
                a1i[sb] = 0.0;
            }
        }
        (a0r, a0i, a1r, a1i)
    }

    /// Pseudocode 88
    fn chirps(&mut self, c: usize, tna: &[u8], n: usize, out: &mut [f64; MAX_NOISE]) {
        if self.n_tna[c] != n as i32 {
            for g in 0..n {
                self.chirp[c][g] = 0.0;
                self.tna_prev[c][g] = 0;
            }
        }
        for g in 0..n {
            let mut nc = NEW_CHIRP[self.tna_prev[c][g]][tna[g] as usize];
            if nc < self.chirp[c][g] {
                nc = 0.75 * nc + 0.25 * self.chirp[c][g];
            } else {
                nc = 0.90625 * nc + 0.09375 * self.chirp[c][g];
            }
            out[g] = if nc < 0.015625 { 0.0 } else { nc };
        }
        for g in 0..n {
            self.chirp[c][g] = out[g];
            self.tna_prev[c][g] = tna[g] as usize;
        }
        self.n_tna[c] = n as i32;
    }

    /// Pseudocode 85 over analysis slots [ta, tz)
    fn preflat_gain(&self, c: usize, sbx: usize, ta: i64, tz: i64) -> [f64; 64] {
        let mut pw = [0.0f64; 64];
        let mut x = [0.0f64; 64];
        let mut gv = [0.0f64; 64];
        let mut mean = 0.0;
        for sb in 0..sbx {
            let mut e = 0.0;
            for ts in ta..tz {
                let re = self.are[c][qi(ts)][sb];
                let im = self.aim[c][qi(ts)][sb];
                e += re * re;
                e += im * im;
            }
            pw[sb] = 10.0 * (e / (if tz - ta > 1 { tz - ta } else { 1 }) as f64 + 1.0).log10();
            x[sb] = sb as f64;
        }
        for sb in 0..sbx {
            mean += pw[sb];
        }
        mean /= sbx as f64;
        let poly = polyfit3(sbx, &x, &pw);
        for sb in 0..sbx {
            let mut sl = 0.0;
            for k in (0..4).rev() {
                sl += x[sb].powf(k as f64) * poly[3 - k];
            }
            gv[sb] = 10f64.powf((mean - sl) / 20.0);
        }
        gv
    }

    /// Pseudocode 89 over analysis slots [ta, tz) into the output ring
    #[allow(clippy::too_many_arguments)]
    fn generate(
        &mut self,
        c: usize,
        t: &AspxTab,
        ta: i64,
        tz: i64,
        nts: i64,
        a0r: &[f64; 64],
        a0i: &[f64; 64],
        a1r: &[f64; 64],
        a1i: &[f64; 64],
        chirp: &[f64; MAX_NOISE],
        gv: Option<&[f64; 64]>,
    ) {
        let mut sum_sb = 0;
        let mut g = 0i32;
        for i in 0..t.n_patches.max(0) as usize {
            for sb in 0..t.patch_num_sb[i].max(0) {
                let hi = (t.sbx + sum_sb + sb) as usize;
                let pp = (t.patch_start_sb[i] + sb) as usize;
                if g < t.n_noise && t.noise[(g + 1) as usize] == hi as i32 {
                    g += 1;
                }
                let ch = if g < t.n_noise {
                    chirp[g as usize]
                } else {
                    0.0
                };
                for ts in ta..tz {
                    let mut xr = self.are[c][qi(ts)][pp];
                    let mut xi = self.aim[c][qi(ts)][pp];
                    if ch != 0.0 {
                        let (mut r2, mut i2) = self.ana_at(c, ts - 2, nts, pp);
                        let (r4, i4) = self.ana_at(c, ts - 4, nts, pp);
                        if ts - 2 >= nts {
                            r2 = 0.0;
                            i2 = 0.0;
                        }
                        let mut cr = ch * a0r[pp];
                        let mut ci = ch * a0i[pp];
                        xr = xr + (cr * r2 - ci * i2);
                        xi = xi + (cr * i2 + ci * r2);
                        cr = ch * ch * a1r[pp];
                        ci = ch * ch * a1i[pp];
                        xr = xr + (cr * r4 - ci * i4);
                        xi = xi + (cr * i4 + ci * r4);
                    }
                    if let Some(gv) = gv {
                        let gg = 1.0 / gv[pp];
                        xr = xr * gg;
                        xi = xi * gg;
                    }
                    self.qre[c][qi(ts)][hi] = xr;
                    self.qim[c][qi(ts)][hi] = xi;
                }
            }
            sum_sb += t.patch_num_sb[i];
        }
    }

    /// Pseudocode 80 (aspx_env.reconstruct)
    fn reconstruct(
        &mut self,
        c: usize,
        d: &AspxChd,
        t: &AspxTab,
        q: &mut [[i64; MAX_SBG]; MAX_ENV],
        nq: &mut [i32; MAX_ENV],
    ) {
        let delta: i64 = if d.ch == 1 && d.balance == 1 { 2 } else { 1 };
        for e in 0..d.fr.num_env.max(0) as usize {
            let res = d.fr.freq_res[e];
            let n_sbg = if res != 0 { t.n_hi } else { t.n_lo };
            let m = n_sbg.min(d.n_sig[e]);
            for s in 0..n_sbg.max(0) as usize {
                q[e][s] = 0;
            }
            if d.dir_sig[e] == 0 {
                let mut acc: i64 = 0;
                for s in 0..m.max(0) as usize {
                    acc += delta * d.sig[e][s] as i64;
                    q[e][s] = acc;
                }
            } else {
                for s in 0..m.max(0) as usize {
                    let si = s as i32;
                    let base = if !self.sprev_valid[c] {
                        0
                    } else if res == self.sprev_res[c] {
                        if si < self.sprev_n[c] {
                            self.sprev[c][s]
                        } else {
                            0
                        }
                    } else if res == 0 && self.sprev_res[c] == 1 {
                        let i = if si < t.n_lo + 1 { t.low2high[s] } else { 0 };
                        if i < self.sprev_n[c] {
                            self.sprev[c][i as usize]
                        } else {
                            0
                        }
                    } else {
                        let i = if si < t.n_hi { t.high2low[s] } else { 0 };
                        if i < self.sprev_n[c] {
                            self.sprev[c][i as usize]
                        } else {
                            0
                        }
                    };
                    q[e][s] = base + delta * d.sig[e][s] as i64;
                }
            }
            nq[e] = n_sbg;
            for s in 0..n_sbg.max(0) as usize {
                self.sprev[c][s] = q[e][s];
            }
            self.sprev_n[c] = n_sbg;
            self.sprev_res[c] = res;
            self.sprev_valid[c] = true;
        }
    }

    fn noise_qscf(&mut self, c: usize, d: &AspxChd, t: &AspxTab, q: &mut [[i64; MAX_NOISE]; 2]) {
        let delta: i64 = if d.ch == 1 && d.balance == 1 { 2 } else { 1 };
        let n = t.n_noise;
        for e in 0..d.fr.num_noise.max(0) as usize {
            let m = n.min(d.n_noi[e]);
            for s in 0..n.max(0) as usize {
                q[e][s] = 0;
            }
            if d.dir_noise[e] == 0 {
                let mut acc: i64 = 0;
                for s in 0..m.max(0) as usize {
                    acc += delta * d.noi[e][s] as i64;
                    q[e][s] = acc;
                }
            } else {
                for s in 0..m.max(0) as usize {
                    let mut base = 0;
                    if self.nprev_valid[c] && (s as i32) < self.nprev_n[c] {
                        base = self.nprev[c][s];
                    }
                    q[e][s] = base + delta * d.noi[e][s] as i64;
                }
            }
            for s in 0..n.max(0) as usize {
                self.nprev[c][s] = q[e][s];
            }
            self.nprev_n[c] = n;
            self.nprev_valid[c] = true;
        }
    }

    /// Pseudocode 90, aspx_interpolation 1 (aspx_envadj.estimate)
    #[allow(clippy::too_many_arguments)]
    fn estimate(
        &self,
        c: usize,
        t: &AspxTab,
        bd: &[i32],
        n_env: usize,
        slot: i64,
        nts: i64,
        est: &mut Mat,
    ) {
        let n_sb = t.num_sb.max(0) as usize;
        let mut row = [0.0f64; 64 * 2];
        for k in 0..n_sb {
            for e in 0..n_env {
                est[k][e] = 0.0;
            }
        }
        for e in 0..n_env {
            let mut ta = bd[e] as i64 * self.tia as i64 + self.tso as i64 + slot;
            let mut tz = bd[e + 1] as i64 * self.tia as i64 + self.tso as i64 + slot;
            if ta < 0 {
                ta = 0;
            }
            if tz > nts {
                tz = nts;
            }
            if tz <= ta {
                continue;
            }
            let l = (tz - ta) as usize;
            for k in 0..n_sb {
                let sb = t.sbx as usize + k;
                for ts in ta..tz {
                    let h = self.qre[c][qi(ts)][sb].hypot(self.qim[c][qi(ts)][sb]);
                    row[(ts - ta) as usize] = h * h;
                }
                est[k][e] = np_sum(&row[..l]) / l as f64;
            }
        }
    }

    /// Pseudocode 90, aspx_interpolation 0 (aspx_envadj.estimate_groups)
    #[allow(clippy::too_many_arguments)]
    fn estimate_groups(
        &self,
        c: usize,
        t: &AspxTab,
        fr: &AspxFraming,
        bd: &[i32],
        n_env: usize,
        slot: i64,
        nts: i64,
        est: &mut Mat,
    ) {
        let n_sb = t.num_sb.max(0) as usize;
        let mut buf: Vec<f64> = Vec::with_capacity(64 * 2 * MAX_NTS);
        for k in 0..n_sb {
            for e in 0..n_env {
                est[k][e] = 0.0;
            }
        }
        for e in 0..n_env {
            let mut ta = bd[e] as i64 * self.tia as i64 + self.tso as i64 + slot;
            let mut tz = bd[e + 1] as i64 * self.tia as i64 + self.tso as i64 + slot;
            let tab = if fr.freq_res[e] != 0 { &t.hi } else { &t.lo };
            let ng = if fr.freq_res[e] != 0 { t.n_hi } else { t.n_lo };
            if ta < 0 {
                ta = 0;
            }
            if tz > nts {
                tz = nts;
            }
            if tz <= ta {
                continue;
            }
            for g in 0..ng.max(0) as usize {
                buf.clear();
                for sb in tab[g]..tab[g + 1] {
                    for ts in ta..tz {
                        let h = self.qre[c][qi(ts)][sb as usize]
                            .hypot(self.qim[c][qi(ts)][sb as usize]);
                        buf.push(h * h);
                    }
                }
                let m = np_sum(&buf) / buf.len() as f64;
                for sb in tab[g]..tab[g + 1] {
                    est[(sb - t.sbx) as usize][e] = m;
                }
            }
        }
    }

    /// Pseudocodes 92, 93 for one channel: sine_idx_sb and sine_area_sb
    fn sines(
        &self,
        c: usize,
        t: &AspxTab,
        d: &AspxChd,
        n_env: usize,
        sidx: &mut [[u8; MAX_ENV]; NSB],
        area: &mut [[u8; MAX_ENV]; NSB],
    ) {
        let n_sb = t.num_sb.max(0) as usize;
        for k in 0..n_sb {
            for e in 0..n_env {
                sidx[k][e] = 0;
                area[k][e] = 0;
            }
        }
        for e in 0..n_env {
            for g in 0..t.n_hi.max(0) as usize {
                let a = t.hi[g] - t.sbx;
                let z = t.hi[g + 1] - t.sbx;
                if d.ah[g] == 0 {
                    continue;
                }
                let mid = (0.5 * (z + a) as f64) as i32;
                if e as i32 >= d.fr.tsg_ptr
                    || d.fr.sine_at_end == 0
                    || (mid < self.n_sine_sb[c] && self.sine_sb[c][mid as usize] != 0)
                {
                    sidx[mid as usize][e] = 1;
                }
            }
        }
        for e in 0..n_env {
            let tab = if d.fr.freq_res[e] != 0 { &t.hi } else { &t.lo };
            let ng = if d.fr.freq_res[e] != 0 {
                t.n_hi
            } else {
                t.n_lo
            };
            for g in 0..ng.max(0) as usize {
                let a = tab[g] - t.sbx;
                let z = tab[g + 1] - t.sbx;
                let mut any = 0u8;
                for k in a..z {
                    any |= sidx[k as usize][e];
                }
                for k in a..z {
                    area[k as usize][e] = any;
                }
            }
        }
    }

    /// The companding tool (5.7.5.2) on frame f's interval of the analysed core, subbands below sbx.
    fn compand_frame(&mut self, f: &AspxFrame, slot: i64, nts: i64) {
        let t = &f.tab;
        let scale = (2.0f64 * 1536.0).sqrt() * 2f64.powf(16.5);
        let gg = 2f64.powf(1.0 / COMPAND_ALPHA);
        let expo = (1.0 - COMPAND_ALPHA) / COMPAND_ALPHA;
        let mut l = [[0.0f64; QRING as usize]; 2];
        let mut ta = [0i64; 2];
        let mut tz = [0i64; 2];
        let mut n = [0usize; 2];
        let sbx = t.sbx.max(0) as usize;
        let d = [&f.g.c[0], &f.g.c[1]];
        if d[0].comp_set == 0 || d[1].comp_set == 0 {
            return;
        }
        for c in 0..2 {
            let bd = &d[c].fr.borders;
            let ne = d[c].fr.num_env as usize;
            ta[c] = slot + bd[0] as i64 * self.tia as i64 + self.tso as i64;
            tz[c] = slot + bd[ne] as i64 * self.tia as i64 + self.tso as i64;
            if ta[c] < 0 {
                ta[c] = 0;
            }
            if tz[c] > nts {
                tz[c] = nts;
            }
            n[c] = if tz[c] > ta[c] {
                (tz[c] - ta[c]) as usize
            } else {
                0
            };
            for ts in ta[c]..tz[c] {
                let mut acc = 0.0;
                for sb in 0..sbx {
                    let re = self.are[c][qi(ts)][sb].abs();
                    let im = self.aim[c][qi(ts)][sb].abs();
                    acc += np_max(re, im) + 0.5 * np_min(re, im);
                }
                l[c][(ts - ta[c]) as usize] = 0.9105 * (acc / sbx as f64) / scale;
            }
        }
        if d[0].comp_sync != 0 {
            let m = n[0].min(n[1]);
            let mut gs = [0.0f64; QRING as usize];
            if m == 0 {
                return;
            }
            for i in 0..m {
                gs[i] = (l[0][i].powf(expo) + l[1][i].powf(expo)) / 2.0;
            }
            if d[0].comp_on != 0 {
                // per slot
            } else if d[0].comp_avg != 0 {
                let gv = np_sum(&gs[..m]) / m as f64;
                for g in gs.iter_mut().take(m) {
                    *g = gv;
                }
            } else {
                return;
            }
            for c in 0..2 {
                for i in 0..m {
                    let s0 = qi(ta[c] + i as i64);
                    let g = gs[i] * gg;
                    for sb in 0..sbx {
                        self.are[c][s0][sb] *= g;
                        self.aim[c][s0][sb] *= g;
                        self.qre[c][s0][sb] = self.are[c][s0][sb];
                        self.qim[c][s0][sb] = self.aim[c][s0][sb];
                    }
                }
            }
            return;
        }
        for c in 0..2 {
            if n[c] == 0 {
                continue;
            }
            if d[c].comp_on == 0 && d[c].comp_avg == 0 {
                continue;
            }
            let mut gv = 0.0;
            if d[c].comp_on == 0 {
                gv = (np_sum(&l[c][..n[c]]) / n[c] as f64).powf(expo);
            }
            for i in 0..n[c] {
                let s0 = qi(ta[c] + i as i64);
                let g = (if d[c].comp_on != 0 {
                    l[c][i].powf(expo)
                } else {
                    gv
                }) * gg;
                for sb in 0..sbx {
                    self.are[c][s0][sb] *= g;
                    self.aim[c][s0][sb] *= g;
                    self.qre[c][s0][sb] = self.are[c][s0][sb];
                    self.qim[c][s0][sb] = self.aim[c][s0][sb];
                }
            }
        }
    }

    /// The body of apply_hf_pair's loop for one frame at QMF slot `slot`; nts = slots analysed.
    fn apply_frame(&mut self, f: &AspxFrame, slot: i64, nts: i64) {
        let t = &f.tab;
        let n_sb = t.num_sb.max(0) as usize;
        let sbx = t.sbx.max(0) as usize;
        if !effective(f) {
            return;
        }
        if f.kind == GRP_CONCEALED {
            let mut ta = slot + self.tso as i64;
            let mut tz = slot + self.nts as i64 + self.tso as i64;
            if ta < 0 {
                ta = 0;
            }
            if tz > nts {
                tz = nts;
            }
            for c in 0..2 {
                for ts in ta..tz {
                    for k in sbx..sbx + n_sb {
                        self.qre[c][qi(ts)][k] = 0.0;
                        self.qim[c][qi(ts)][k] = 0.0;
                    }
                }
            }
            self.idx_noise = ((self.idx_noise as i64 + n_sb as i64 * self.nts as i64) % 512) as i32;
            return;
        }
        let mut qa = [[0i64; MAX_SBG]; MAX_ENV];
        let mut qb = [[0i64; MAX_SBG]; MAX_ENV];
        let mut na = [[0i64; MAX_NOISE]; 2];
        let mut nb = [[0i64; MAX_NOISE]; 2];
        let mut nqa = [0i32; MAX_ENV];
        let mut nqb = [0i32; MAX_ENV];
        let mut sig_a = [[0.0f64; MAX_ENV]; NSB];
        let mut sig_b = sig_a;
        let mut ns_a = sig_a;
        let mut ns_b = sig_a;
        let mut est = sig_a;
        let mut g = sig_a;
        let mut nl = sig_a;
        let d0 = &f.g.c[0];
        let d1 = &f.g.c[1];
        self.reconstruct(0, d0, t, &mut qa, &mut nqa);
        self.reconstruct(1, d1, t, &mut qb, &mut nqb);
        self.noise_qscf(0, d0, t, &mut na);
        self.noise_qscf(1, d1, t, &mut nb);
        let joint = d0.balance == 1;
        let mut ne0 = d0.fr.num_env.max(0) as usize;
        let mut ne1 = d1.fr.num_env.max(0) as usize;
        if joint {
            let ne = ne0.min(ne1);
            if !map_scf_joint(
                &qa,
                &nqa,
                &qb,
                &nqb,
                ne,
                t,
                &d0.fr,
                n_sb,
                env_a(d0.qmode),
                &mut sig_a,
                &mut sig_b,
            ) {
                return;
            }
            if !map_noise_joint(
                &na,
                d0.fr.num_noise,
                &nb,
                d1.fr.num_noise,
                t,
                n_sb,
                ne,
                &mut ns_a,
                &mut ns_b,
            ) {
                return;
            }
            ne0 = ne;
            ne1 = ne;
        } else {
            if !map_scf(&qa, &nqa, ne0, t, &d0.fr, n_sb, env_a(d0.qmode), &mut sig_a) {
                return;
            }
            if !map_scf(&qb, &nqb, ne1, t, &d1.fr, n_sb, env_a(d1.qmode), &mut sig_b) {
                return;
            }
            if !map_noise(&na, d0.fr.num_noise, t, n_sb, ne0, &mut ns_a) {
                return;
            }
            if !map_noise(&nb, d1.fr.num_noise, t, n_sb, ne1, &mut ns_b) {
                return;
            }
        }
        let b0 = &d0.fr.borders;
        let b1 = if joint { b0 } else { &d1.fr.borders };
        self.compand_frame(f, slot, nts);
        let tia = self.tia as i64;
        let tso = self.tso as i64;
        for c in 0..2 {
            let bd: &[i32] = if c == 1 { b1 } else { b0 };
            let ne = if c == 1 { ne1 } else { ne0 };
            let dc = if c == 1 { d1 } else { d0 };
            let a0 = slot + tso;
            let mut ch = [0.0f64; MAX_NOISE];
            let mut ta_i = a0 + bd[0] as i64 * tia;
            let mut tz_i = a0 + bd[ne] as i64 * tia;
            if ta_i < 0 {
                ta_i = 0;
            }
            if tz_i > nts {
                tz_i = nts;
            }
            let n_noise = t.n_noise.max(0) as usize;
            self.chirps(c, &dc.tna, n_noise, &mut ch);
            let any = ch[..n_noise].iter().any(|&v| v != 0.0);
            let (a0r, a0i, a1r, a1i) = if any {
                self.tna_alpha(c, t.sba, a0, nts)
            } else {
                ([0.0; 64], [0.0; 64], [0.0; 64], [0.0; 64])
            };
            let mut gv = [0.0f64; 64];
            if f.preflat != 0 && tz_i > ta_i {
                gv = self.preflat_gain(c, sbx, ta_i, tz_i);
            }
            if tz_i > ta_i {
                self.generate(
                    c,
                    t,
                    ta_i,
                    tz_i,
                    nts,
                    &a0r,
                    &a0i,
                    &a1r,
                    &a1i,
                    &ch,
                    if f.preflat != 0 { Some(&gv) } else { None },
                );
            }
            if f.interpolation == 0 {
                self.estimate_groups(c, t, &dc.fr, bd, ne, slot, nts, &mut est);
            } else {
                self.estimate(c, t, bd, ne, slot, nts, &mut est);
            }
            let mut sidx = [[0u8; MAX_ENV]; NSB];
            let mut area = [[0u8; MAX_ENV]; NSB];
            let mut sl = [[0.0f64; MAX_ENV]; NSB];
            self.sines(c, t, dc, ne, &mut sidx, &mut area);
            adjust(
                t,
                n_sb,
                ne,
                if c == 1 { &sig_b } else { &sig_a },
                &est,
                if c == 1 { &ns_b } else { &ns_a },
                &dc.fr,
                &sidx,
                &area,
                &mut g,
                &mut nl,
                &mut sl,
            );
            let t0 = slot + bd[0] as i64 * tia + tso;
            let si = self.sine_idx[c];
            let sbase: i64 = if si < 0 { 1 } else { ((si + 1) % 4) as i64 };
            let mut last_si = si;
            for e in 0..ne {
                let mut ta = slot + bd[e] as i64 * tia + tso;
                let mut tz = slot + bd[e + 1] as i64 * tia + tso;
                if ta < 0 {
                    ta = 0;
                }
                if tz > nts {
                    tz = nts;
                }
                if tz <= ta {
                    continue;
                }
                let has_sine = (0..n_sb).any(|k| sl[k][e] != 0.0);
                for ts in ta..tz {
                    let qr = &mut self.qre[c][qi(ts)];
                    let qim = &mut self.qim[c][qi(ts)];
                    for k in 0..n_sb {
                        let ar = qr[sbx + k];
                        let ai = qim[sbx + k];
                        let gg = g[k][e];
                        qr[sbx + k] = ar * gg - ai * 0.0;
                        qim[sbx + k] = ar * 0.0 + ai * gg;
                    }
                }
                for ts in ta..tz {
                    let base = self.idx_noise as i64 + n_sb as i64 * (ts - t0);
                    let ix = (((sbase + ts - t0) % 4 + 4) % 4) as usize;
                    let qr = &mut self.qre[c][qi(ts)];
                    let qim = &mut self.qim[c][qi(ts)];
                    for k in 0..n_sb {
                        let kk = (base + k as i64 + 1).rem_euclid(512) as usize;
                        let lv = nl[k][e];
                        let nr = ASPX_NOISE[kk][0];
                        let ni = ASPX_NOISE[kk][1];
                        qr[sbx + k] += lv * nr - 0.0 * ni;
                        qim[sbx + k] += lv * ni + 0.0 * nr;
                    }
                    if has_sine {
                        for k in 0..n_sb {
                            let sgn = if (k + sbx) % 2 == 1 { -1.0 } else { 1.0 };
                            qr[sbx + k] += sl[k][e] * SINE_RE[ix];
                            qim[sbx + k] += sl[k][e] * sgn * SINE_IM[ix];
                        }
                    }
                    last_si = ix as i32;
                }
            }
            self.sine_idx[c] = last_si;
            for k in 0..n_sb {
                self.sine_sb[c][k] = if ne > 0 { sidx[k][ne - 1] } else { 0 };
            }
            self.n_sine_sb[c] = n_sb as i32;
            if dc.has_fic {
                for i in 0..t.n_hi.max(0) as usize {
                    if dc.fic[i] == 0 {
                        continue;
                    }
                    for sb in t.hi[i] as usize..t.hi[i + 1] as usize {
                        for ts in ta_i..tz_i {
                            let s = qi(ts);
                            self.qre[c][s][sb] += self.are[c][s][sb];
                            self.qim[c][s][sb] += self.aim[c][s][sb];
                        }
                    }
                }
            }
            if dc.has_tic {
                for i in 0..self.nats.max(0) as usize {
                    let mut a_ = a0 + i as i64 * tia;
                    let mut z_ = a_ + tia;
                    if dc.tic[i] == 0 {
                        continue;
                    }
                    if a_ < 0 {
                        a_ = 0;
                    }
                    if z_ > nts {
                        z_ = nts;
                    }
                    for ts in a_..z_ {
                        let s = qi(ts);
                        for sb in sbx..sbx + n_sb {
                            self.qre[c][s][sb] = self.are[c][s][sb];
                            self.qim[c][s][sb] = self.aim[c][s][sb];
                        }
                    }
                }
            }
        }
        self.n_applied += 1;
        let mut span: i64 = 0;
        for e in 0..d0.fr.num_env.max(0) as usize {
            let mut a = slot + b0[e] as i64 * tia + tso;
            let mut z = slot + b0[e + 1] as i64 * tia + tso;
            if z > nts {
                z = nts;
            }
            if a < 0 {
                a = 0;
            }
            if z - a > 0 {
                span += z - a;
            }
        }
        self.idx_noise = ((self.idx_noise as i64 + n_sb as i64 * span) % 512) as i32;
    }

    /// acpl.render for one frame f on slots [nts f + TS_OFFSET, + nts) clipped to nts.
    fn acpl_frame(&mut self, fr: &AspxFrame, f: i64, nts: i64) {
        let a = self.nts as i64 * f + self.tso as i64;
        let mut z = a + self.nts as i64;
        if z > nts {
            z = nts;
        }
        let n = (z - a).max(0) as usize;
        let w = &mut self.acpl_work;
        for c in 0..2 {
            for i in 0..n {
                w.xr[c][i] = self.qre[c][qi(a + i as i64)];
                w.xi[c][i] = self.qim[c][qi(a + i as i64)];
            }
        }
        let af = if fr.acpl.kind != GRP_NONE {
            Some(&fr.acpl)
        } else {
            None
        };
        acpl_run(&mut self.acpl, w, af, n, self.nts);
        for c in 0..5 {
            for i in 0..n {
                let ts = a + i as i64;
                self.ure[c][qi(ts)] = w.zr[c][i];
                self.uim[c][qi(ts)] = w.zi[c][i];
            }
        }
    }

    /// acpl.render_1ch for one frame (ASPX_ACPL_1 / _2).
    fn acpl1_frame(&mut self, fr: &AspxFrame, f: i64, nts: i64) {
        let a = self.nts as i64 * f + self.tso as i64;
        let mut z = a + self.nts as i64;
        let nm = if self.acpl_on >= 3 { 2 } else { 1 };
        let sq2 = 2f64.sqrt();
        if z > nts {
            z = nts;
        }
        let n = (z - a).max(0) as usize;
        let w = &mut self.acpl_work;
        for c in 0..nm {
            for i in 0..n {
                let s = qi(a + i as i64);
                w.xr[c][i] = self.qre[c][s];
                w.xi[c][i] = self.qim[c][s];
                w.zr[c][i] = self.rre[c][s];
                w.zi[c][i] = self.rim[c][s];
            }
        }
        let kind = fr.acpl1_kind;
        acpl1_run(
            &mut self.acpl,
            w,
            Some(&fr.acpl1),
            kind,
            nm,
            n,
            self.nts,
            self.acpl_on == 2,
            if self.acpl_on == 4 { self.acpl_dec } else { -1 },
            self.acpl_on != 4,
            &mut self.tmp1r,
            &mut self.tmp1i,
        );
        for i in 0..n {
            let ts = qi(a + i as i64);
            if self.acpl_on == 4 {
                for c in 0..2 {
                    for k in 0..64 {
                        self.ure[2 * c][ts][k] = w.zr[2 + c][i][k] * sq2;
                        self.uim[2 * c][ts][k] = w.zi[2 + c][i][k] * sq2;
                        self.ure[2 * c + 1][ts][k] = self.tmp1r[c][i][k] * sq2;
                        self.uim[2 * c + 1][ts][k] = self.tmp1i[c][i][k] * sq2;
                    }
                }
            } else if nm == 1 {
                self.ure[0][ts] = w.zr[2][i];
                self.uim[0][ts] = w.zi[2][i];
                self.ure[1][ts] = self.tmp1r[0][i];
                self.uim[1][ts] = self.tmp1i[0][i];
            } else {
                for c in 0..2 {
                    self.ure[c][ts] = w.zr[2 + c][i];
                    self.uim[c][ts] = w.zi[2 + c][i];
                    for k in 0..64 {
                        self.ure[3 + c][ts][k] = self.tmp1r[c][i][k] * sq2;
                        self.uim[3 + c][ts][k] = self.tmp1i[c][i][k] * sq2;
                    }
                }
            }
        }
    }

    /// The TS_OFFSET slots before the first frame: the core passes through.
    fn acpl_lead(&mut self) {
        let sq2 = 2f64.sqrt();
        if self.acpl_on >= 2 {
            let nm = if self.acpl_on >= 3 { 2 } else { 1 };
            for ts in 0..self.tso.max(0) as i64 {
                let s = qi(ts);
                for c in 0..nm {
                    for k in 0..64 {
                        let ar = self.qre[c][s][k];
                        let ai = self.qim[c][s][k];
                        let br = self.rre[c][s][k];
                        let bi = self.rim[c][s][k];
                        let o0 = c;
                        let o1 = if nm == 1 { 1 } else { 3 + c };
                        if self.acpl_on == 4 {
                            self.ure[2 * c][s][k] = ar * sq2;
                            self.uim[2 * c][s][k] = ai * sq2;
                            self.ure[2 * c + 1][s][k] = 0.0 * sq2;
                            self.uim[2 * c + 1][s][k] = 0.0 * sq2;
                        } else if self.acpl_on == 2 {
                            self.ure[o0][s][k] = ar + br;
                            self.uim[o0][s][k] = ai + bi;
                            self.ure[o1][s][k] = ar - br;
                            self.uim[o1][s][k] = ai - bi;
                        } else {
                            self.ure[o0][s][k] = ar;
                            self.uim[o0][s][k] = ai;
                            self.ure[o1][s][k] = 0.0;
                            self.uim[o1][s][k] = 0.0;
                        }
                    }
                }
            }
            return;
        }
        for ts in 0..self.tso.max(0) as i64 {
            let s = qi(ts);
            for c in 0..5 {
                if c < 2 {
                    self.ure[c][s] = self.qre[c][s];
                    self.uim[c][s] = self.qim[c][s];
                } else {
                    self.ure[c][s] = [0.0; 64];
                    self.uim[c][s] = [0.0; 64];
                }
            }
        }
    }

    /// Dialogue enhancement of frame f.
    fn de_frame(&mut self, fr: &AspxFrame, f: i64, nts_lim: i64) {
        if self.de_on == 0 || self.de_level == 0.0 {
            return;
        }
        let a = self.nts as i64 * f + self.tso as i64;
        let mut z = a + self.nts as i64;
        let cur = if fr.de.kind == DE_HOLD {
            self.de_prev
        } else {
            de_frame(&fr.de, self.de_level)
        };
        if z > nts_lim {
            z = nts_lim;
        }
        if self.de_on == 1 {
            for ts in self.de_valid..z {
                let s = qi(ts);
                for c in 0..2 {
                    self.dre[c][s] = self.qre[c][s];
                    self.dim[c][s] = self.qim[c][s];
                }
            }
            if z > self.de_valid {
                self.de_valid = z;
            }
        }
        let mut re = [[0.0f64; 64]; 3];
        let mut im = [[0.0f64; 64]; 3];
        for ts in a.max(0)..z {
            let s = qi(ts);
            let off = (ts - a) as i32;
            if self.de_on == 1 {
                if self.de_ch[0] == self.de_ch[1] {
                    for c in 0..2 {
                        re[0] = self.dre[c][s];
                        im[0] = self.dim[c][s];
                        de_apply(
                            &self.de_prev,
                            &cur,
                            &self.de_ch[..1],
                            &mut re[..1],
                            &mut im[..1],
                            off,
                            self.nts,
                        );
                        self.dre[c][s] = re[0];
                        self.dim[c][s] = im[0];
                    }
                    continue;
                }
                for c in 0..2 {
                    re[c] = self.dre[c][s];
                    im[c] = self.dim[c][s];
                }
                let ch = self.de_ch;
                de_apply(
                    &self.de_prev,
                    &cur,
                    &ch,
                    &mut re[..2],
                    &mut im[..2],
                    off,
                    self.nts,
                );
                for c in 0..2 {
                    self.dre[c][s] = re[c];
                    self.dim[c][s] = im[c];
                }
            } else {
                let mut ch = [0i32; 3];
                let mut n = 0;
                for c in 0..3 {
                    if self.acpl_on >= 2 && c == 2 {
                        continue;
                    }
                    ch[n] = c as i32;
                    re[n] = self.ure[c][s];
                    im[n] = self.uim[c][s];
                    n += 1;
                }
                de_apply(
                    &self.de_prev,
                    &cur,
                    &ch[..n],
                    &mut re[..n],
                    &mut im[..n],
                    off,
                    self.nts,
                );
                for i in 0..n {
                    let c = ch[i] as usize;
                    self.ure[c][s] = re[i];
                    self.uim[c][s] = im[i];
                }
            }
        }
        self.de_prev = cur;
    }

    fn synth_frame(&mut self, q: &QmfTables, slot0: i64, y: &mut [Vec<f64>; 2]) {
        let nts = self.nts.max(0) as usize;
        for c in 0..2 {
            for i in 0..nts {
                let s = qi(slot0 + i as i64);
                qmf_synth_slot(
                    q,
                    &mut self.syn[c],
                    &self.qre[c][s],
                    &self.qim[c][s],
                    &mut y[c][64 * i..64 * i + 64],
                );
            }
        }
        if self.de_on == 1 && self.de_level != 0.0 {
            for c in 0..2 {
                for i in 0..nts {
                    let s = qi(slot0 + i as i64);
                    qmf_synth_slot(
                        q,
                        &mut self.dsyn[c],
                        &self.dre[c][s],
                        &self.dim[c][s],
                        &mut self.deout[c][64 * i..64 * i + 64],
                    );
                }
            }
        }
        if self.acpl_on != 0 {
            for c in 0..5 {
                if (self.acpl_on == 2 && c >= 2)
                    || (self.acpl_on == 3 && c == 2)
                    || (self.acpl_on == 4 && c == 4)
                {
                    continue;
                }
                for i in 0..nts {
                    let s = qi(slot0 + i as i64);
                    qmf_synth_slot(
                        q,
                        &mut self.usyn[c],
                        &self.ure[c][s],
                        &self.uim[c][s],
                        &mut self.upout[c][64 * i..64 * i + 64],
                    );
                }
            }
        }
    }

    /// Analyse core frame j of the residuals (None = silent) before push of frame j.
    /// The QMF slot q (of the ring) channel h last synthesised: (re, im).
    pub(crate) fn qslot(&self, h: usize, q: usize) -> (&Slot, &Slot) {
        (&self.qre[h][q], &self.qim[h][q])
    }

    pub fn residual(&mut self, q: &QmfTables, res: [Option<&[f64]>; 2]) {
        let s0 = self.n_in * self.nts as i64;
        for c in 0..2 {
            for i in 0..self.nts.max(0) as usize {
                let s = qi(s0 + i as i64);
                match res[c] {
                    Some(r) => qmf_analyse_slot(
                        q,
                        &mut self.rana[c],
                        &r[64 * i..],
                        &mut self.rre[c][s],
                        &mut self.rim[c][s],
                    ),
                    None => {
                        self.rre[c][s] = [0.0; 64];
                        self.rim[c][s] = [0.0; 64];
                    }
                }
            }
        }
    }

    fn delayed_core(&self, dc: &mut [Vec<f64>; 2]) {
        let fl = self.fl as usize;
        for c in 0..2 {
            dc[c][..fl].copy_from_slice(&self.core[c][..fl]);
        }
    }

    /// Take core frame j (x: fl samples each) with its A-SPX frame f. When j >= 1, writes the pair's output frame
    /// j - 1 to y and the core delayed by the QMF bank's 577 samples to dc; returns true.
    pub fn push(
        &mut self,
        q: &QmfTables,
        x: [&[f64]; 2],
        f: &AspxFrame,
        y: &mut [Vec<f64>; 2],
        dc: &mut [Vec<f64>; 2],
    ) -> bool {
        let j = self.n_in;
        let nt = self.nts as i64;
        let s0 = j * nt;
        let fl = self.fl as usize;
        let mut out = false;
        for c in 0..2 {
            for i in 0..nt as usize {
                let s = qi(s0 + i as i64);
                let mut re = [0.0; 64];
                let mut im = [0.0; 64];
                qmf_analyse_slot(q, &mut self.ana[c], &x[c][64 * i..], &mut re, &mut im);
                self.are[c][s] = re;
                self.aim[c][s] = im;
                self.qre[c][s] = re;
                self.qim[c][s] = im;
            }
        }
        if j >= 1 {
            let prev = *self.prev;
            self.apply_frame(&prev, s0 - nt, s0 + nt);
            if self.acpl_on != 0 {
                if j == 1 {
                    self.acpl_lead();
                }
                if self.acpl_on >= 2 {
                    self.acpl1_frame(&prev, j - 1, s0 + nt);
                } else {
                    self.acpl_frame(&prev, j - 1, s0 + nt);
                }
            }
            self.de_frame(&prev, j - 1, s0 + nt);
            self.synth_frame(q, s0 - nt, y);
            self.delayed_core(dc);
            out = true;
        }
        for c in 0..2 {
            self.core[c].copy_within(fl..fl + 577, 0);
            self.core[c][577..577 + fl].copy_from_slice(&x[c][..fl]);
        }
        *self.prev = *f;
        self.n_in += 1;
        out
    }

    /// End of stream: the last frame's output. -> true if a frame was written.
    pub fn finish(&mut self, q: &QmfTables, y: &mut [Vec<f64>; 2], dc: &mut [Vec<f64>; 2]) -> bool {
        let nt = self.nts as i64;
        let s0 = self.n_in * nt;
        if self.n_in < 1 {
            return false;
        }
        let prev = *self.prev;
        self.apply_frame(&prev, s0 - nt, s0);
        if self.acpl_on != 0 {
            if self.n_in == 1 {
                self.acpl_lead();
            }
            if self.acpl_on >= 2 {
                self.acpl1_frame(&prev, self.n_in - 1, s0);
            } else {
                self.acpl_frame(&prev, self.n_in - 1, s0);
            }
        }
        self.de_frame(&prev, self.n_in - 1, s0);
        self.synth_frame(q, s0 - nt, y);
        self.delayed_core(dc);
        true
    }
}

/// QMF synthesis of one slot (for the A-JOC renderer).
pub fn qmf_synth(q: &QmfTables, filt: &mut [f64], re: &Slot, im: &Slot, out: &mut [f64]) {
    qmf_synth_slot(q, filt, re, im, out);
}
