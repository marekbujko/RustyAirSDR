// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

/// Pseudocodes 94..101 (aspx_envadj.adjust)
#[allow(clippy::too_many_arguments)]
pub(super) fn adjust(
    t: &AspxTab,
    n_sb: usize,
    n_env: usize,
    sig: &Mat,
    est: &Mat,
    noise: &Mat,
    fr: &AspxFraming,
    sidx: &[[u8; MAX_ENV]; NSB],
    area: &[[u8; MAX_ENV]; NSB],
    gain_out: &mut Mat,
    noise_out: &mut Mat,
    sine_out: &mut Mat,
) {
    let mut tr = [false; MAX_ENV];
    let mut gain = [[0.0f64; MAX_ENV]; NSB];
    let mut noise_lev = [[0.0f64; MAX_ENV]; NSB];
    let mut maxg = [[0.0f64; MAX_ENV]; NSB];
    let mut lim_gain = [[0.0f64; MAX_ENV]; NSB];
    let mut noise_lim = [[0.0f64; MAX_ENV]; NSB];
    let mut boost = [[0.0f64; MAX_ENV]; NSB];
    let mut sine_lev = [[0.0f64; MAX_ENV]; NSB];
    for e in 0..n_env {
        tr[e] = e as i32 == fr.tsg_ptr || e as i32 == fr.sine_at_end;
    }
    for k in 0..n_sb {
        for e in 0..n_env {
            gain[k][e] = if tr[e] {
                (sig[k][e] / (EPSILON + est[k][e])).sqrt()
            } else {
                (sig[k][e] / (EPSILON + est[k][e]) / (1.0 + noise[k][e])).sqrt()
            };
            let snf = sig[k][e] / (1.0 + noise[k][e]);
            noise_lev[k][e] = (snf * noise[k][e]).sqrt();
            sine_lev[k][e] = (snf * sidx[k][e] as f64).sqrt();
            if area[k][e] != 0 {
                gain[k][e] = (sig[k][e] * noise[k][e]
                    / ((EPSILON + est[k][e]) * (1.0 + noise[k][e])))
                    .sqrt();
            }
            maxg[k][e] = 0.0;
            boost[k][e] = 1.0;
        }
    }
    let groups = |i: usize| -> Option<(usize, usize)> {
        let mut lo = t.lim[i] - t.sbx;
        let mut hi = t.lim[i + 1] - t.sbx;
        if lo < 0 {
            lo = 0;
        }
        if hi > n_sb as i32 {
            hi = n_sb as i32;
        }
        if hi <= lo {
            None
        } else {
            Some((lo as usize, hi as usize))
        }
    };
    for i in 0..(t.n_lim - 1).max(0) as usize {
        let Some((lo, hi)) = groups(i) else { continue };
        for e in 0..n_env {
            let mut nom = 0.0;
            let mut den = 0.0;
            for k in lo..hi {
                nom += sig[k][e];
            }
            for k in lo..hi {
                den += est[k][e];
            }
            den = EPSILON0 + den;
            let v = np_min((nom / den).sqrt() * LIM_GAIN, MAX_SIG_GAIN);
            for k in lo..hi {
                maxg[k][e] = v;
            }
        }
    }
    for k in 0..n_sb {
        for e in 0..n_env {
            if maxg[k][e] == 0.0 {
                maxg[k][e] = MAX_SIG_GAIN;
            }
            lim_gain[k][e] = np_min(gain[k][e], maxg[k][e]);
            let ratio = if gain[k][e] > 0.0 {
                maxg[k][e] / np_max(gain[k][e], 1e-30)
            } else {
                1.0
            };
            noise_lim[k][e] = np_min(noise_lev[k][e], noise_lev[k][e] * ratio);
        }
    }
    for i in 0..(t.n_lim - 1).max(0) as usize {
        let Some((lo, hi)) = groups(i) else { continue };
        for e in 0..n_env {
            let mut nom = 0.0;
            let mut den = 0.0;
            let mut dn = 0.0;
            let mut ds = 0.0;
            for k in lo..hi {
                nom += sig[k][e];
            }
            nom = EPSILON0 + nom;
            for k in lo..hi {
                den += est[k][e] * (lim_gain[k][e] * lim_gain[k][e]);
            }
            den = EPSILON0 + den;
            for k in lo..hi {
                ds += sine_lev[k][e] * sine_lev[k][e];
            }
            den = den + ds;
            for k in lo..hi {
                dn += if sine_lev[k][e] == 0.0 && !tr[e] {
                    noise_lim[k][e] * noise_lim[k][e]
                } else {
                    0.0
                };
            }
            den = den + dn;
            let v = np_min((nom / den).sqrt(), MAX_BOOST_FACT);
            for k in lo..hi {
                boost[k][e] = v;
            }
        }
    }
    for k in 0..n_sb {
        for e in 0..n_env {
            gain_out[k][e] = lim_gain[k][e] * boost[k][e];
            noise_out[k][e] = noise_lim[k][e] * boost[k][e];
            sine_out[k][e] = sine_lev[k][e] * boost[k][e];
        }
    }
}
