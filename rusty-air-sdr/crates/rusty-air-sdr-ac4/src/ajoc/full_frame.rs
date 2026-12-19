// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl AjocFull {
    /// One output frame of nts slots: x re / im per input (None: silent) in A-JOC input order; fr: the frame's
    /// data (None: none or concealed); lfe: the LFE track (577 late) or None -> out[layout channel][nts * 64].
    #[allow(clippy::too_many_arguments)]
    pub fn frame(
        &mut self,
        q: &QmfTables,
        xr: &[Option<&[Slot]>; ND],
        xi: &[Option<&[Slot]>; ND],
        nts: usize,
        tso: usize,
        fr: Option<&AjocFrame>,
        lfe: Option<&[f64]>,
        out: &mut [Vec<f64>],
    ) {
        let base = self.slot;
        self.run(xr, xi, 0, tso, base);
        if let Some(fr) = fr {
            self.install(base + tso as i64, fr);
        }
        self.run(xr, xi, tso, nts, base);
        let mut n = 0;
        for k in 0..self.n_pend {
            if self.pend_slot[k] >= base + nts as i64 {
                if n != k {
                    self.pend_slot[n] = self.pend_slot[k];
                    self.pend_ramp[n] = self.pend_ramp[k];
                    self.tg[n] = self.tg[k].clone();
                }
                n += 1;
            }
        }
        self.n_pend = n;
        n = 0;
        for k in 0..self.n_gev {
            if self.gev_slot[k] >= base + nts as i64 {
                if n != k {
                    self.gev_slot[n] = self.gev_slot[k];
                    self.gev_ramp[n] = self.gev_ramp[k];
                    let m = self.gev_m[k].clone();
                    self.gev_m[n] = m;
                }
                n += 1;
            }
        }
        self.n_gev = n;
        for c in 0..self.n_out {
            for ts in 0..nts {
                qmf_synth(
                    q,
                    &mut self.syn[c],
                    &self.yr[c][ts],
                    &self.yi[c][ts],
                    &mut out[c][64 * ts..64 * ts + 64],
                );
            }
            if self.lfe == 1 {
                if let Some(l) = lfe {
                    for ts in 0..nts {
                        for i in 0..64 {
                            out[c][64 * ts + i] =
                                out[c][64 * ts + i] + self.lfe_g[c][ts] * l[64 * ts + i];
                        }
                    }
                }
            }
        }
        self.slot = base + nts as i64;
    }
}
