// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl AspxPair {
    /// Pseudocodes 92, 93 for one channel: sine_idx_sb and sine_area_sb
    pub(super) fn sines(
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
    pub(super) fn compand_frame(&mut self, f: &AspxFrame, slot: i64, nts: i64) {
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
    pub(super) fn apply_frame(&mut self, f: &AspxFrame, slot: i64, nts: i64) {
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
    pub(super) fn acpl_frame(&mut self, fr: &AspxFrame, f: i64, nts: i64) {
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
}
