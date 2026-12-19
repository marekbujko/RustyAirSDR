// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl AspxPair {
    /// acpl.render_1ch for one frame (ASPX_ACPL_1 / _2).
    pub(super) fn acpl1_frame(&mut self, fr: &AspxFrame, f: i64, nts: i64) {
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
    pub(super) fn acpl_lead(&mut self) {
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
    pub(super) fn de_frame(&mut self, fr: &AspxFrame, f: i64, nts_lim: i64) {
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

    pub(super) fn synth_frame(&mut self, q: &QmfTables, slot0: i64, y: &mut [Vec<f64>; 2]) {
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

    pub(super) fn delayed_core(&self, dc: &mut [Vec<f64>; 2]) {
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
