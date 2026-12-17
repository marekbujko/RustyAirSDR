// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Copyright (C) 2003-2005 M. Bakker, Nero AG, http://www.nero.com (FAAD2: libfaad/syntax.c, sbr_syntax.c, sbr_huff.c, sbr_fbt.c, sbr_tf_grid.c)
//
// The DRM SBR reader follows FAAD2 2.11.2 (its DRM build), so that it takes and refuses the same SBR data. FAAD2 is GPL-2.0-or-later; this
// file keeps that licence (RustyAirSDR as a whole is GPL-3.0-or-later).
// FAAD2's notice: "Commercial non-GPL licensing of this software is possible. For more info contact Nero AG through Mpeg4AAClicense@nero.com."

//! The SBR channel data: time grid, delta coding directions, inverse filtering, envelopes, noise floors, sinusoids (FAAD2 sbr_syntax.c).

use super::*;

impl DrmSbr {
    pub(super) fn grid(&mut self, r: &mut BitIn, ch: usize) -> bool {
        let class = r.get(2);
        let mut f = [0u32; 6];
        let n_env;
        let (lead, trail);
        let mut rel0 = Vec::new();
        let mut rel1 = Vec::new();
        match class {
            FIXFIX => {
                let i = r.get(2);
                n_env = (1u32 << i).min(5);
                let fr = r.get(1);
                for e in 0..n_env as usize {
                    f[e] = fr;
                }
                lead = 0;
                trail = self.slots;
            }
            FIXVAR | VARFIX => {
                let abs = r.get(2) + if class == FIXVAR { self.slots } else { 0 };
                n_env = r.get(2) + 1;
                for _ in 0..n_env - 1 {
                    rel0.push(2 * r.get(2) + 2);
                }
                r.get(log2_small(n_env + 1));
                for e in 0..n_env as usize {
                    let v = r.get(1);
                    if class == FIXVAR {
                        f[n_env as usize - e - 1] = v;
                    } else {
                        f[e] = v;
                    }
                }
                if class == FIXVAR {
                    lead = 0;
                    trail = abs;
                } else {
                    lead = abs;
                    trail = self.slots;
                }
            }
            _ => {
                let a0 = r.get(2);
                let a1 = r.get(2) + self.slots;
                let n0 = r.get(2);
                let n1 = r.get(2);
                n_env = (n0 + n1 + 1).min(5);
                for _ in 0..n0 {
                    rel0.push(2 * r.get(2) + 2);
                }
                for _ in 0..n1 {
                    rel1.push(2 * r.get(2) + 2);
                }
                r.get(log2_small(n0 + n1 + 2));
                for e in 0..n_env as usize {
                    f[e] = r.get(1);
                }
                lead = a0;
                trail = a1;
            }
        }
        let le = if class == VARVAR {
            n_env.min(5)
        } else {
            n_env.min(4)
        };
        if le == 0 {
            return false;
        }
        // envelope_time_border_vector: the borders must stay inside the frame
        let _ = RATE;
        match class {
            FIXVAR if le > 1 => {
                let mut b = trail as i32;
                for &v in rel0.iter().take(le as usize - 1) {
                    if b < v as i32 {
                        return false;
                    }
                    b -= v as i32;
                }
            }
            VARFIX if le > 1 => {
                let mut b = lead;
                for &v in rel0.iter().take(le as usize - 1) {
                    b += v;
                    if b > trail {
                        return false;
                    }
                }
            }
            VARVAR => {
                let mut b = lead;
                for &v in &rel0 {
                    b += v;
                    if b > trail {
                        return false;
                    }
                }
                let mut b = trail as i32;
                for &v in &rel1 {
                    if b < v as i32 {
                        return false;
                    }
                    b -= v as i32;
                }
            }
            _ => {}
        }
        self.grid[ch] = Grid {
            class,
            le,
            lq: if le > 1 { 2 } else { 1 },
            f,
        };
        self.t(format_args!("g{ch}={class},{le},{:?}", &f[..le as usize]));
        true
    }

    pub(super) fn dtdf(&mut self, r: &mut BitIn, ch: usize) -> ([u32; 6], [u32; 2]) {
        let g = self.grid[ch];
        let mut e = [0; 6];
        let mut q = [0; 2];
        for v in e.iter_mut().take(g.le as usize) {
            *v = r.get(1);
        }
        for v in q.iter_mut().take(g.lq as usize) {
            *v = r.get(1);
        }
        (e, q)
    }

    pub(super) fn invf(&mut self, r: &mut BitIn) {
        let mut s = Vec::new();
        for _ in 0..self.tab.nq {
            s.push(r.get(2));
        }
        self.t(format_args!("invf={s:?}"));
    }

    pub(super) fn envelope(&mut self, r: &mut BitIn, ch: usize, df: &[u32; 6]) {
        let g = self.grid[ch];
        let amp = if g.le == 1 && g.class == FIXFIX {
            0
        } else {
            self.h.amp_res
        };
        let bal = self.coupling && ch == 1;
        let (t, f): (&[[i8; 2]], &[[i8; 2]]) = match (bal, amp != 0) {
            (true, true) => (&T_HUFFMAN_ENV_BAL_3_0DB, &F_HUFFMAN_ENV_BAL_3_0DB),
            (true, false) => (&T_HUFFMAN_ENV_BAL_1_5DB, &F_HUFFMAN_ENV_BAL_1_5DB),
            (false, true) => (&T_HUFFMAN_ENV_3_0DB, &F_HUFFMAN_ENV_3_0DB),
            (false, false) => (&T_HUFFMAN_ENV_1_5DB, &F_HUFFMAN_ENV_1_5DB),
        };
        let mut v = Vec::new();
        for env in 0..g.le as usize {
            let nb = self.tab.n[g.f[env] as usize];
            if df[env] == 0 {
                let bits = match (bal, amp != 0) {
                    (true, true) => 5,
                    (true, false) | (false, true) => 6,
                    (false, false) => 7,
                };
                v.push(r.get(bits) as i32);
                for _ in 1..nb {
                    v.push(huff(r, f));
                }
            } else {
                for _ in 0..nb {
                    v.push(huff(r, t));
                }
            }
        }
        self.t(format_args!("E{ch}={v:?}"));
    }

    pub(super) fn noise(&mut self, r: &mut BitIn, ch: usize, df: &[u32; 2]) {
        let g = self.grid[ch];
        let bal = self.coupling && ch == 1;
        let (t, f): (&[[i8; 2]], &[[i8; 2]]) = if bal {
            (&T_HUFFMAN_NOISE_BAL_3_0DB, &F_HUFFMAN_ENV_BAL_3_0DB)
        } else {
            (&T_HUFFMAN_NOISE_3_0DB, &F_HUFFMAN_ENV_3_0DB)
        };
        let mut v = Vec::new();
        for d in df.iter().take(g.lq as usize) {
            if *d == 0 {
                v.push(r.get(5) as i32);
                for _ in 1..self.tab.nq {
                    v.push(huff(r, f));
                }
            } else {
                for _ in 0..self.tab.nq {
                    v.push(huff(r, t));
                }
            }
        }
        self.t(format_args!("Q{ch}={v:?}"));
    }

    pub(super) fn harmonic(&mut self, r: &mut BitIn, ch: usize) {
        if r.get(1) != 0 {
            let mut v = 0u64;
            for _ in 0..self.tab.n_high {
                v = (v << 1) | r.get(1) as u64;
            }
            self.t(format_args!("H{ch}={v:x}"));
        }
    }
}
