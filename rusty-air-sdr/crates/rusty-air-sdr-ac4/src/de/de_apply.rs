// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

/// de.apply on one QMF slot of the channels ch (0 L, 1 R, 2 C) at frame position off, from prev to cur.
pub fn de_apply(
    prev: &DeMat,
    cur: &DeMat,
    ch: &[i32],
    re: &mut [[f64; 64]],
    im: &mut [[f64; 64]],
    off: i32,
    nts: i32,
) {
    let n = ch.len();
    if !cur.on && !prev.on {
        return;
    }
    let w = (off as f64 + 0.5) / nts as f64;
    let mut tr = [[0.0f64; 64]; 3];
    let mut ti = [[0.0f64; 64]; 3];
    tr[..n].copy_from_slice(&re[..n]);
    ti[..n].copy_from_slice(&im[..n]);
    if cur.nx > 0 || prev.nx > 0 {
        for i in 0..n {
            for sb in 0..64 {
                let mut h = (1.0 - w) * mat_el(prev, ch, i, i, sb) + w * mat_el(cur, ch, i, i, sb);
                let mut yr = h * tr[i][sb];
                let mut yi = h * ti[i][sb];
                for j in 0..n {
                    if j == i {
                        continue;
                    }
                    h = (1.0 - w) * mat_el(prev, ch, i, j, sb) + w * mat_el(cur, ch, i, j, sb);
                    yr = yr + h * tr[j][sb];
                    yi = yi + h * ti[j][sb];
                }
                re[i][sb] = yr;
                im[i][sb] = yi;
            }
        }
        return;
    }
    let pm = if cur.ms { cur } else { prev };
    let mut partner = [-1i32; 3];
    for i in 0..n {
        let mut other = -1;
        if pm.ms && (ch[i] == pm.msa || ch[i] == pm.msb) {
            other = if ch[i] == pm.msa { pm.msb } else { pm.msa };
        }
        for j in 0..n {
            if other >= 0 && ch[j] == other {
                partner[i] = j as i32;
            }
        }
    }
    for i in 0..n {
        for sb in 0..64 {
            let (o0, c0) = full(prev, ch[i], sb);
            let (o1, c1) = full(cur, ch[i], sb);
            let own = (1.0 - w) * o0 + w * o1;
            let mut yr = own * tr[i][sb];
            let mut yi = own * ti[i][sb];
            if partner[i] >= 0 {
                let cr = (1.0 - w) * c0 + w * c1;
                yr = yr + cr * tr[partner[i] as usize][sb];
                yi = yi + cr * ti[partner[i] as usize][sb];
            }
            re[i][sb] = yr;
            im[i][sb] = yi;
        }
    }
}
