// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Decoder {
    /// assemble output frame (n_synth - 1) into the guard ring
    pub(super) fn assemble(&mut self, have: &[bool; NPAIR]) {
        let fl = self.fl as usize;
        let oi = ((self.ring_first + self.ring_n as i64) % self.ring_cap as i64) as usize;
        let ri = self.prev_info;
        if self.ring_n == 0 {
            self.ring_first = ri.index;
        }
        self.ring_n += 1;
        let ajf_cap = self.ajf.len();
        let mut bad_any = false;
        {
            let o = &mut self.ring[oi];
            o.index = ri.index;
            o.code = ri.code;
            o.unknown = ri.unknown;
            o.seq = ri.seq;
            o.iframe = ri.iframe;
            o.seq_jump = ri.seq_jump;
            o.meta = ri.meta;
            o.has_obj = ri.has_obj && ajf_cap != 0;
            if o.has_obj {
                let fr = &self.ajf[(ri.index % ajf_cap as i64) as usize];
                o.n_dev = fr.n_dev;
                o.dev = fr.dev;
                o.dblk.copy_from_slice(&fr.dblk);
            }
            o.forced = ri.code != 0;
            o.aspx_flag = false;
            // every channel 577 samples late: the delay line, unless its pair is on the QMF path
            let mut x = [0.0f64; HF_DELAY + FRAME];
            for k in 0..NCH {
                x[..HF_DELAY].copy_from_slice(&self.core_tail[k]);
                x[HF_DELAY..HF_DELAY + fl].copy_from_slice(&self.core_prev[k][..fl]);
                o.pcm[k][..fl].copy_from_slice(&x[..fl]);
                self.core_tail[k].copy_from_slice(&x[fl..fl + HF_DELAY]);
            }
            for k in NCH..NOUT {
                o.pcm[k].iter_mut().for_each(|v| *v = 0.0);
            }
            let mut sq = [0.0f64; FRAME];
            for p in 0..NPAIR {
                if !self.path_on[p] && self.pair_active[p] && have[p] {
                    self.path_on[p] = true;
                }
                if !self.path_on[p] || !have[p] {
                    continue;
                }
                let (over, bad) = bursts(
                    fl,
                    self.element,
                    &mut self.pair[p].hot_left,
                    &mut self.st.n_burst,
                    &mut self.hf[p],
                    &self.dcore[p],
                    &mut sq,
                );
                if over {
                    o.aspx_flag = true;
                }
                if bad {
                    bad_any = true;
                }
                let pr = &self.pair[p];
                let y: &[Vec<f64>; 2] = if pr.de_on == 1 && !bad {
                    &pr.deout
                } else {
                    &self.hf[p]
                };
                o.pcm[self.pair_ch[p][0]].copy_from_slice(&y[0][..FRAME]);
                o.pcm[self.pair_ch[p][1]].copy_from_slice(&y[1][..FRAME]);
                if p == 0 && pr.acpl_on != 0 {
                    const CH5: [usize; 5] = [CH_L, CH_R, CH_C, CH_LS, CH_RS];
                    let on = pr.acpl_on;
                    if on == 2 && bad {
                        let (a, b) = two_mut(&mut o.pcm, CH_R, CH_L);
                        a.copy_from_slice(b);
                    }
                    for c in 0..5 {
                        if (on == 2 && c >= 2) || (on == 3 && c == 2) {
                            continue;
                        }
                        if bad && c < 2 {
                            continue;
                        }
                        if bad {
                            o.pcm[CH5[c]].iter_mut().for_each(|v| *v = 0.0);
                        } else {
                            o.pcm[CH5[c]].copy_from_slice(&pr.upout[c][..FRAME]);
                        }
                    }
                }
                if pr.acpl_on == 4 {
                    let sl = [
                        self.pair_ch[p][0],
                        if p == 1 { CH_LB } else { CH_TBL },
                        self.pair_ch[p][1],
                        if p == 1 { CH_RB } else { CH_TBR },
                    ];
                    for c in 0..4 {
                        if bad && (c == 1 || c == 3) {
                            o.pcm[sl[c]].iter_mut().for_each(|v| *v = 0.0);
                        } else if bad {
                            for i in 0..fl {
                                o.pcm[sl[c]][i] *= 2.0;
                            }
                        } else {
                            o.pcm[sl[c]].copy_from_slice(&pr.upout[c][..FRAME]);
                        }
                    }
                }
            }
        }
        let mut ordered = false;
        if self.ajoc_full && self.ajx.is_some() {
            // A-JOC full decoding: the downmix tracks' A-SPX output, in A-JOC input order, to the layout
            const SL: [&[usize]; 8] = [
                &[0],
                &[CH_C],
                &[CH_L, CH_R],
                &[CH_L, CH_R, CH_C],
                &[CH_L, CH_R, CH_LS, CH_RS],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_C],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_X1, CH_X2],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_X1, CH_X2, CH_C],
            ];
            const S5: [usize; 5] = [CH_L, CH_R, CH_C, CH_LS, CH_RS];
            let ajx = self.ajx.as_mut().unwrap();
            let pos: Vec<usize> = ajx.in_pos().to_vec();
            let n_in = ajx.n_in();
            let nts = self.pair[0].nts.max(0) as usize;
            let nd = if self.ajoc_info.n_dmx < 8 {
                self.ajoc_info.n_dmx.max(0) as usize
            } else {
                7
            };
            let mut got = [false; AJOC_ND];
            for i in 0..n_in {
                let sl = if self.ajoc_info.static_dmx != 0 {
                    S5[pos[i]]
                } else {
                    SL[nd][pos[i]]
                };
                for p in 0..NPAIR {
                    let h = if self.pair_ch[p][1] == sl {
                        1
                    } else if self.pair_ch[p][0] == sl {
                        0
                    } else {
                        continue;
                    };
                    if !self.path_on[p] || !have[p] {
                        continue;
                    }
                    let ts0 = (self.pair[p].n_in - if self.finished { 1 } else { 2 }) * nts as i64;
                    for t in 0..nts {
                        let q = ((ts0 + t as i64) % QRING) as usize;
                        let (re, im) = self.pair[p].qslot(h, q);
                        self.ajin_r[i][t] = *re;
                        self.ajin_i[i][t] = *im;
                    }
                    got[i] = true;
                }
            }
            let mut xr: [Option<&[Slot]>; AJOC_ND] = [None; AJOC_ND];
            let mut xi: [Option<&[Slot]>; AJOC_ND] = [None; AJOC_ND];
            for i in 0..n_in {
                if got[i] {
                    xr[i] = Some(&self.ajin_r[i][..]);
                    xi[i] = Some(&self.ajin_i[i][..]);
                }
            }
            let o = &mut self.ring[oi];
            let fr = if o.has_obj {
                Some(&self.ajf[(ri.index % ajf_cap as i64) as usize])
            } else {
                None
            };
            let lfe: Vec<f64> = o.pcm[CH_LFE].clone();
            ajx.frame(
                &self.qmf,
                &xr,
                &xi,
                nts,
                self.pair[0].tso.max(0) as usize,
                fr,
                if self.ajoc_info.lfe != 0 {
                    Some(&lfe[..])
                } else {
                    None
                },
                &mut self.ajout,
            );
            for c in 0..self.n_lay {
                if bad_any {
                    o.pcm[c].iter_mut().for_each(|v| *v = 0.0);
                } else {
                    o.pcm[c].copy_from_slice(&self.ajout[c][..FRAME]);
                }
            }
            ordered = true;
        }
        let o = &mut self.ring[oi];
        if !ordered {
            if self.element == ELEMENT_ICE {
                // Pseudocode 2: z0, z2, z4 = 2 x (L, R, C); the core decoding mode's gain 2 elsewhere without upmix
                let up = self.pair[1].acpl_on == 4 || self.pair[3].acpl_on == 4;
                for k in 0..NCH {
                    if k == CH_LFE {
                        continue;
                    }
                    if k == CH_L || k == CH_R || k == CH_C || (!up && self.n_ch > 2) {
                        for i in 0..fl {
                            o.pcm[k][i] *= 2.0;
                        }
                    }
                }
            }
            // the output channels in order (output c is slot out_ch[c])
            let need_copy = (0..self.n_ch).any(|k| self.out_ch[k] < k);
            if need_copy {
                for k in 0..self.n_ch {
                    self.reorder[k].copy_from_slice(&o.pcm[self.out_ch[k]]);
                }
                for k in 0..self.n_ch {
                    o.pcm[k].copy_from_slice(&self.reorder[k]);
                }
            } else {
                for k in 0..self.n_ch {
                    if self.out_ch[k] != k {
                        let (a, b) = two_mut(&mut o.pcm, k, self.out_ch[k]);
                        a.copy_from_slice(b);
                    }
                }
            }
        }
        // channels a frame does not have are silent
        for k in self.n_ch..NOUT {
            o.pcm[k].iter_mut().for_each(|v| *v = 0.0);
        }
        o.n = fl;
        o.pk = frame_peak(&o.pcm, self.n_ch, fl);
        o.ok = !o.forced && o.pk.is_finite();
    }

    /// synthesise the oldest held record
    pub(super) fn synth_one(&mut self) {
        let s = (self.rec_first % self.rec_cap as i64) as usize;
        let fl = self.fl as usize;
        let mut have = [false; NPAIR];
        // IMDCT / overlap-add
        {
            let r = &self.recs[s];
            for k in 0..NCH {
                if r.i.mask & (1 << k) == 0 {
                    self.core[k].iter_mut().for_each(|v| *v = 0.0);
                    continue;
                }
                let mut pos = 0usize;
                for w in 0..r.i.nwin[k].max(0) as usize {
                    let n = r.i.wlen[k][w];
                    fb_block(
                        &self.fbt,
                        &mut self.fb[k],
                        &r.win[k * FRAME + pos..],
                        n,
                        &mut self.core[k][pos..],
                        &mut self.tmp,
                    );
                    pos += n.max(0) as usize;
                }
                for i in 0..fl {
                    if !self.core[k][i].is_finite() {
                        self.core[k][i] = 0.0;
                    }
                }
            }
        }
        // A-SPX: concealed frames take the tables of the pair's last frame with data, or the configuration's
        for p in 0..NPAIR {
            {
                let f = &mut self.recs[s].i.af[p];
                if f.kind == GRP_CONCEALED {
                    f.has_tab = self.has_cfg;
                    if self.has_cfg {
                        f.tab = if self.has_syn_tab[p] {
                            self.syn_tab[p]
                        } else {
                            self.tab
                        };
                    }
                } else if f.kind == GRP_DATA {
                    self.syn_tab[p] = f.tab;
                    self.has_syn_tab[p] = true;
                }
            }
            if !self.pair_active[p] && self.pair_capable(p) {
                self.pair_active[p] = true;
                self.pair_start[p] = self.recs[s].i.index;
                let pr = &mut self.pair[p];
                if p == 0 && self.acpl3 && self.n_ch == 6 && self.element == ELEMENT_5X {
                    pr.acpl_on = 1;
                }
                if p == 0 && self.acpl1 == ACPL1_PAIR {
                    pr.acpl_on = 2;
                }
                if p == 0 && self.acpl1 == ACPL1_5X && self.n_ch == 6 && self.element == ELEMENT_5X
                {
                    pr.acpl_on = 3;
                }
                if (p == 1 || p == 3) && self.acpl1 == ACPL1_ICE && self.n_ch > 2 {
                    pr.acpl_on = 4;
                    pr.acpl_dec = if p == 1 { 0 } else { 1 };
                }
                if self.cfg.de_level != 0.0 {
                    pr.de_level = self.cfg.de_level;
                    if p == 0 && pr.acpl_on != 0 {
                        pr.de_on = 2;
                    } else if self.pair_ch[p][0] <= CH_C && self.pair_ch[p][1] <= CH_C {
                        pr.de_on = 1;
                        pr.de_ch = [self.pair_ch[p][0] as i32, self.pair_ch[p][1] as i32];
                    }
                }
            }
            if self.pair_active[p] {
                let mut x1 = self.pair_ch[p][1];
                if p == 0 && self.acpl1 == ACPL1_PAIR {
                    x1 = CH_L;
                }
                let x0 = self.pair_ch[p][0];
                if p == 0 && self.pair[0].acpl_on >= 2 {
                    let on2 = self.pair[0].acpl_on == 2;
                    let res: [Option<&[f64]>; 2] = if on2 {
                        [Some(&self.core[CH_R][..]), None]
                    } else {
                        [Some(&self.core[CH_LS][..]), Some(&self.core[CH_RS][..])]
                    };
                    self.pair[0].residual(&self.qmf, res);
                }
                let r = &mut self.recs[s].i;
                r.af[p].de = r.de;
                have[p] = self.pair[p].push(
                    &self.qmf,
                    [&self.core[x0][..], &self.core[x1][..]],
                    &r.af[p],
                    &mut self.hf[p],
                    &mut self.dcore[p],
                );
            }
        }
        if self.n_synth >= 1 {
            self.assemble(&have);
        }
        for k in 0..NCH {
            self.core_prev[k].copy_from_slice(&self.core[k]);
        }
        self.prev_info = self.recs[s].i;
        self.n_synth += 1;
        self.rec_first += 1;
        self.rec_n -= 1;
    }

    /// end of stream: the last frame
    pub(super) fn finish(&mut self) {
        let mut have = [false; NPAIR];
        if self.finished {
            return;
        }
        self.finished = true;
        if self.n_synth < 1 {
            return;
        }
        for p in 0..NPAIR {
            if self.pair_active[p] {
                have[p] = self.pair[p].finish(&self.qmf, &mut self.hf[p], &mut self.dcore[p]);
            }
        }
        self.assemble(&have);
    }

    // ------------------------------------------------------------ guard
    pub(super) fn ring_at(&self, f: usize) -> &OutF {
        &self.ring[((self.ring_first + f as i64) % self.ring_cap as i64) as usize]
    }

    pub(super) fn sustained(&self, f: usize, rf: f64) -> bool {
        let o = self.ring_at(f);
        let thr = if rf > o.pk / G_SPREAD {
            rf
        } else {
            o.pk / G_SPREAD
        };
        if f + G_L >= self.ring_n {
            return false;
        }
        let mut n = 0;
        for i in 1..=G_L {
            let a = self.ring_at(f + i);
            if a.pk > thr && a.ok {
                n += 1;
            }
        }
        n >= G_S
    }
}
