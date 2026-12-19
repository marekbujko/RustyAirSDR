// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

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

    pub(super) fn targets(&self, fr: &AjocFrame, dp: usize, t: &mut Targets) {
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

    pub(super) fn p_event(&mut self, k: usize, n: i32) {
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

    pub(super) fn p_step(&mut self) {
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

    pub(super) fn g_event(&mut self, k: usize, n: i32) {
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

    pub(super) fn g_step(&mut self) {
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

    pub(super) fn install(&mut self, slot: i64, fr: &AjocFrame) {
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

    pub(super) fn run(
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
}
