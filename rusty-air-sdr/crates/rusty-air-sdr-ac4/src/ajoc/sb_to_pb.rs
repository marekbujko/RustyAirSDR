// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub(super) fn sb_to_pb(nb: u8) -> [usize; NSB] {
    let mut code = 0;
    while code < 7 && NBANDS[code] != nb {
        code += 1;
    }
    let mut map = [0usize; NSB];
    for r in 0..23 {
        for sb in T28_SB[r]..T28_SB[r + 1] {
            map[sb] = T28[code][r] as usize;
        }
    }
    map
}

#[inline]
pub(super) fn ix3(a: usize, b: usize, sb: usize) -> usize {
    (a * ND + b) * NSB + sb
}

impl Targets {
    pub(super) fn new() -> Targets {
        Targets {
            dry: vec![0.0; NU * ND * NSB],
            wet: vec![0.0; NU * ND * NSB],
            pre: vec![0.0; ND * ND * NSB],
        }
    }
    pub(super) fn clear(&mut self) {
        self.dry.fill(0.0);
        self.wet.fill(0.0);
        self.pre.fill(0.0);
    }
}

/// objrender.bed_of: the bed (render id mask) of the bed channels in have (a mask).
pub fn bed_of(have: u32) -> u32 {
    let mut m = 0u32;
    let mut n = 0;
    let mut one = -1;
    for &c in &BED_FULL {
        if have & (1u32 << c) != 0 {
            m |= 1u32 << c;
            n += 1;
            one = c;
        }
    }
    if n == 1 && one != RN_C && one != RN_LFE {
        if one == RN_L || one == RN_R {
            return (1 << RN_L) | (1 << RN_R);
        }
        if one == RN_LS || one == RN_RS {
            return (1 << RN_L)
                | (1 << RN_R)
                | (1 << RN_C)
                | (1 << RN_LFE)
                | (1 << RN_LS)
                | (1 << RN_RS);
        }
        m = 0;
        for &c in &BED_FULL {
            m |= 1u32 << c;
        }
    }
    m
}

pub fn bed_mask_types(types: &[i8]) -> u32 {
    let mut have = 0u32;
    for &t in types {
        if t >= 0 && (t as usize) < RN_N {
            have |= 1u32 << t;
        }
    }
    bed_of(have)
}

/// objrender.matrix with the bed given and the ISF configuration -> m (layout channels x n, row-major).
pub fn obj_matrix_ex(
    types: &[i8],
    st: Option<&[Obj]>,
    lay: i32,
    bed: u32,
    isf_cfg: i32,
    m: &mut [f64],
) {
    let n = types.len();
    let no = layout_channels(lay);
    let out = layout_ids(lay);
    let mut bid = [0i32; 12];
    let mut nb = 0;
    let mut r = [0.0f64; MAX_CHANNELS * 12];
    for x in m.iter_mut().take(no * n) {
        *x = 0.0;
    }
    for &c in &BED_FULL {
        if bed & (1u32 << c) != 0 {
            bid[nb] = c;
            nb += 1;
        }
    }
    if nb > 0 {
        render_matrix(&bid[..nb], lay, None, &mut r);
    }
    for j in 0..n {
        let t = types[j] as i32;
        let s = st.map(|s| &s[j]);
        let mut gdb = s.map(|s| s.gain).unwrap_or(0.0);
        if let Some(s) = s {
            if !s.active {
                gdb = f64::NEG_INFINITY;
            }
        }
        let g = if gdb == f64::NEG_INFINITY {
            0.0
        } else {
            10f64.powf(gdb / 20.0)
        };
        if t == RN_LFE {
            for c in 0..no {
                if out[c] == RN_LFE {
                    m[c * n + j] = g;
                }
            }
        } else if t <= obj_isf_i(0) as i32 {
            let mm = AC4T_ISF[isf_cfg as usize][lay as usize - 1];
            let i = (obj_isf_i(0) as i32 - t) as usize;
            let ns = out.iter().filter(|&&o| o != RN_LFE).count();
            let mut k = 0;
            for c in 0..no {
                if out[c] != RN_LFE {
                    m[c * n + j] = g * mm[i * ns + k];
                    k += 1;
                }
            }
        } else if t == OBJ_DYN as i32 || t == OBJ_ISF as i32 {
            let mut gg = [0.0f64; MAX_CHANNELS];
            match s {
                Some(s) => obj_gains(s.x, s.y, s.z, out, &mut gg),
                None => obj_gains(0.5, 0.0, 0.0, out, &mut gg),
            }
            for c in 0..no {
                m[c * n + j] = g * gg[c];
            }
        } else if t >= 0 && (t as usize) < RN_N && bed & (1u32 << t) != 0 {
            let mut k = 0;
            while k < nb && bid[k] != t {
                k += 1;
            }
            for c in 0..no {
                m[c * n + j] = g * r[c * nb + k];
            }
        } else {
            let (x, y, z) = bed_position(t);
            let mut gg = [0.0f64; MAX_CHANNELS];
            obj_gains(x, y, z, out, &mut gg);
            for c in 0..no {
                m[c * n + j] = g * gg[c];
            }
        }
    }
}

pub fn obj_matrix(types: &[i8], st: Option<&[Obj]>, lay: i32, m: &mut [f64]) {
    obj_matrix_ex(types, st, lay, bed_mask_types(types), 0, m);
}

pub(super) fn dq(q: u8, nq: i32, mx: f64) -> f64 {
    let mid = (nq - 1) / 2;
    (q as i32 - mid) as f64 * (mx / mid as f64)
}
