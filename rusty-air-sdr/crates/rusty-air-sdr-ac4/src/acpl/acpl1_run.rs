// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

/// acpl.render_1ch for one frame of n slots and nm (1 or 2) modules. Module m's core channel is w.xr / w.xi[m],
/// its residual w.zr / w.zi[m] (has_res false: none); z0 goes to w.zr / w.zi[2 + m], z1 to z1r / z1i[m].
#[allow(clippy::too_many_arguments)]
pub fn acpl1_run(
    s: &mut AcplState,
    w: &mut AcplWork,
    frames: Option<&[Acpl1Frame; 2]>,
    kind: i32,
    nm: usize,
    n: usize,
    nts: i32,
    split: bool,
    dec: i32,
    has_res: bool,
    z1r: &mut [Vec<Slot>],
    z1i: &mut [Vec<Slot>],
) {
    if kind == GRP_NONE || (kind == GRP_CONCEALED && !s.warm) {
        s.clear();
        for m in 0..nm {
            for t in 0..n {
                for sb in 0..NSB {
                    let ar = w.xr[m][t][sb];
                    let ai = w.xi[m][t][sb];
                    let br = if has_res { w.zr[m][t][sb] } else { 0.0 };
                    let bi = if has_res { w.zi[m][t][sb] } else { 0.0 };
                    if split {
                        w.zr[2 + m][t][sb] = ar + br;
                        w.zi[2 + m][t][sb] = ai + bi;
                        z1r[m][t][sb] = ar - br;
                        z1i[m][t][sb] = ai - bi;
                    } else {
                        w.zr[2 + m][t][sb] = ar;
                        w.zi[2 + m][t][sb] = ai;
                        z1r[m][t][sb] = 0.0;
                        z1i[m][t][sb] = 0.0;
                    }
                }
            }
        }
        return;
    }
    if n == 0 {
        return;
    }
    for m in 0..nm {
        let mut interp = 0;
        let mut n_sets = 1;
        let mut tsl = [0i32; 2];
        if kind == GRP_DATA {
            let f = &frames.unwrap()[m];
            let map = sb_to_pb(f.cfg.num_param_bands);
            let mut av = [0.0f64; ACPL_NB];
            let mut bv = [0.0f64; ACPL_NB];
            n_sets = f.n_sets;
            for ps in 0..n_sets as usize {
                band_values_1ch(f, ps, &mut av, &mut bv);
                for sb in 0..NSB {
                    w.sets[2 * m][ps][sb] = av[map[sb]];
                    w.sets[2 * m + 1][ps][sb] = bv[map[sb]];
                }
            }
            if !s.warm {
                for k in 0..2 {
                    s.prev[2 * m + k] = w.sets[2 * m + k][0];
                }
            }
            interp = f.interp;
            tsl = f.ts;
        } else {
            for k in 0..2 {
                w.sets[2 * m + k][0] = s.prev[2 * m + k];
            }
        }
        for k in 0..2 {
            interpolate(
                &s.prev[2 * m + k],
                &w.sets[2 * m + k],
                n_sets,
                interp,
                &tsl,
                n,
                nts,
                &mut w.ip[2 * m + k],
            );
        }
        if kind == GRP_DATA {
            for k in 0..2 {
                s.prev[2 * m + k] = w.sets[2 * m + k][n_sets as usize - 1];
            }
            s.qb[m] = frames.unwrap()[m].cfg.qmf_band;
        }
    }
    s.warm = true;
    for m in 0..nm {
        for t in 0..n {
            for sb in 0..NSB {
                w.vr[m][HIST + t][sb] = 2.0 * w.xr[m][t][sb];
                w.vi[m][HIST + t][sb] = 2.0 * w.xi[m][t][sb];
            }
        }
        let cd = if dec >= 0 { dec as usize } else { m };
        decorr_run(
            &mut s.d[m],
            cd,
            n,
            &mut w.vr[m],
            &mut w.vi[m],
            &mut w.ur[m],
            &mut w.ui[m],
        );
    }
    for m in 0..nm {
        let qb = s.qb[m];
        for t in 0..n {
            for sb in 0..NSB {
                let xr2 = 2.0 * w.xr[m][t][sb];
                let xi2 = 2.0 * w.xi[m][t][sb];
                if (sb as i32) < qb {
                    let br = if has_res { 2.0 * w.zr[m][t][sb] } else { 0.0 };
                    let bi = if has_res { 2.0 * w.zi[m][t][sb] } else { 0.0 };
                    w.zr[2 + m][t][sb] = 0.5 * (xr2 + br);
                    w.zi[2 + m][t][sb] = 0.5 * (xi2 + bi);
                    z1r[m][t][sb] = 0.5 * (xr2 - br);
                    z1i[m][t][sb] = 0.5 * (xi2 - bi);
                } else {
                    let a = w.ip[2 * m][t][sb];
                    let b = w.ip[2 * m + 1][t][sb];
                    let yr = w.ur[m][MAXL + t][sb];
                    let yi = w.ui[m][MAXL + t][sb];
                    w.zr[2 + m][t][sb] = 0.5 * (xr2 * (1.0 + a) + yr * b);
                    w.zi[2 + m][t][sb] = 0.5 * (xi2 * (1.0 + a) + yi * b);
                    z1r[m][t][sb] = 0.5 * (xr2 * (1.0 - a) - yr * b);
                    z1i[m][t][sb] = 0.5 * (xi2 * (1.0 - a) - yi * b);
                }
            }
        }
    }
}
