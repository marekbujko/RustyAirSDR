// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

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

    pub(super) fn ana_at(&self, c: usize, ts: i64, nts: i64, sb: usize) -> (f64, f64) {
        if ts < 0 || ts >= nts {
            return (0.0, 0.0);
        }
        (self.are[c][qi(ts)][sb], self.aim[c][qi(ts)][sb])
    }

    /// Pseudocodes 86, 87 for subbands below sba
    #[allow(clippy::type_complexity)]
    pub(super) fn tna_alpha(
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
    pub(super) fn chirps(&mut self, c: usize, tna: &[u8], n: usize, out: &mut [f64; MAX_NOISE]) {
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
    pub(super) fn preflat_gain(&self, c: usize, sbx: usize, ta: i64, tz: i64) -> [f64; 64] {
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
    pub(super) fn generate(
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
    pub(super) fn reconstruct(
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

    pub(super) fn noise_qscf(
        &mut self,
        c: usize,
        d: &AspxChd,
        t: &AspxTab,
        q: &mut [[i64; MAX_NOISE]; 2],
    ) {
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
    pub(super) fn estimate(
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
    pub(super) fn estimate_groups(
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
}
