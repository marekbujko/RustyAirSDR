// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Copyright (C) 2003-2005 M. Bakker, Nero AG, http://www.nero.com (FAAD2: libfaad/syntax.c, sbr_syntax.c, sbr_huff.c, sbr_fbt.c, sbr_tf_grid.c)
//
// The DRM SBR reader follows FAAD2 2.11.2 (its DRM build), so that it takes and refuses the same SBR data. FAAD2 is GPL-2.0-or-later; this
// file keeps that licence (RustyAirSDR as a whole is GPL-3.0-or-later).
// FAAD2's notice: "Commercial non-GPL licensing of this software is possible. For more info contact Nero AG through Mpeg4AAClicense@nero.com."

//! The SBR frequency band tables (FAAD2 sbr_fbt.c, float build): QMF start and stop bands, the master table and the derived tables.

use super::*;

pub(super) fn sr_index(rate: u32) -> usize {
    const R: [u32; 12] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000,
    ];
    // FAAD2 get_sr_index: the first rate the value is not below the midpoint to the next lower one
    for i in 0..11 {
        if rate >= (R[i] + R[i + 1]) / 2 {
            return i;
        }
    }
    11
}

pub(super) fn qmf_start(start: u32, rate: u32) -> u32 {
    const START_MIN: [u32; 12] = [7, 7, 10, 11, 12, 16, 16, 17, 24, 32, 35, 48];
    const OFFSET_INDEX: [usize; 12] = [5, 5, 4, 4, 4, 3, 2, 1, 0, 6, 6, 6];
    const OFFSET: [[i32; 16]; 7] = [
        [-8, -7, -6, -5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7],
        [-5, -4, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13],
        [-5, -3, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16],
        [-6, -4, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16],
        [-4, -2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20],
        [-2, -1, 0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20, 24],
        [0, 1, 2, 3, 4, 5, 6, 7, 9, 11, 13, 16, 20, 24, 28, 33],
    ];
    let i = sr_index(rate);
    // bs_samplerate_mode = 1
    (START_MIN[i] as i32 + OFFSET[OFFSET_INDEX[i]][start as usize]) as u8 as u32
}

pub(super) fn qmf_stop(stop: u32, rate: u32, k0: u32) -> u32 {
    if stop == 15 {
        return 64.min(k0 * 3);
    }
    if stop == 14 {
        return 64.min(k0 * 2);
    }
    const STOP_MIN: [u32; 12] = [13, 15, 20, 21, 23, 32, 32, 35, 48, 64, 70, 96];
    const OFFSET: [[i32; 14]; 12] = [
        [0, 2, 4, 6, 8, 11, 14, 18, 22, 26, 31, 37, 44, 51],
        [0, 2, 4, 6, 8, 11, 14, 18, 22, 26, 31, 36, 42, 49],
        [0, 2, 4, 6, 8, 11, 14, 17, 21, 25, 29, 34, 39, 44],
        [0, 2, 4, 6, 8, 11, 14, 17, 20, 24, 28, 33, 38, 43],
        [0, 2, 4, 6, 8, 11, 14, 17, 20, 24, 28, 32, 36, 41],
        [0, 2, 4, 6, 8, 10, 12, 14, 17, 20, 23, 26, 29, 32],
        [0, 2, 4, 6, 8, 10, 12, 14, 17, 20, 23, 26, 29, 32],
        [0, 1, 3, 5, 7, 9, 11, 13, 15, 17, 20, 23, 26, 29],
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 16],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        [0, -1, -2, -3, -4, -5, -6, -6, -6, -6, -6, -6, -6, -6],
        [
            0, -3, -6, -9, -12, -15, -18, -20, -22, -24, -26, -28, -30, -32,
        ],
    ];
    let i = sr_index(rate);
    64.min((STOP_MIN[i] as i32 + OFFSET[i][stop.min(13) as usize]) as u32)
}

/// FAAD2 find_bands (float build).
pub(super) fn find_bands(warp: bool, bands: u32, a0: u32, a1: u32) -> i32 {
    let mut div = 2f64.ln() as f32;
    if warp {
        div *= 1.3f32;
    }
    (bands as f64 * ((a1 as f32 / a0 as f32) as f64).ln() / div as f64 + 0.5) as i32
}

/// FAAD2 find_initial_power (float build).
pub(super) fn find_initial_power(bands: u32, a0: u32, a1: u32) -> f32 {
    ((a1 as f32 / a0 as f32) as f64).powf(1.0 / bands as f32 as f64) as f32
}

/// The master frequency table (FAAD2 master_frequency_table_fs0 / master_frequency_table).
pub(super) fn master(k0: u32, k2: u32, freq_scale: u32, alter: u32) -> Option<Vec<u32>> {
    if k2 <= k0 {
        return None;
    }
    if freq_scale == 0 {
        let dk: i32 = if alter != 0 { 2 } else { 1 };
        let nr = if alter != 0 {
            ((k2 - k0 + 2) >> 2) << 1
        } else {
            ((k2 - k0) >> 1) << 1
        } as i32;
        let nr = nr.min(63);
        if nr <= 0 {
            return None;
        }
        let mut vdk = vec![dk; nr as usize];
        let mut diff = k2 as i32 - (k0 as i32 + nr * dk);
        if diff != 0 {
            let incr: i32 = if diff > 0 { -1 } else { 1 };
            let mut k: i32 = if diff > 0 { nr - 1 } else { 0 };
            while diff != 0 {
                if !(0..nr).contains(&k) {
                    return None;
                }
                vdk[k as usize] -= incr;
                k += incr;
                diff += incr;
            }
        }
        let mut f = vec![k0];
        for d in vdk {
            f.push((*f.last().unwrap() as i32 + d) as u8 as u32);
        }
        return Some(f);
    }
    let bands = [6, 5, 4][(freq_scale - 1) as usize];
    let two = (k2 as f32 / k0 as f32) as f64 > 2.2449;
    let k1 = if two { k0 << 1 } else { k2 };
    let nr0 = ((2 * find_bands(false, bands, k0, k1)) as u8).min(63) as usize;
    if nr0 == 0 {
        return None;
    }
    let q = find_initial_power(nr0 as u32, k0, k1);
    let mut qk = k0 as f32;
    let mut a1 = (qk as f64 + 0.5) as i32;
    let mut vdk0 = vec![0i32; 64];
    for k in 0..=nr0 {
        let a0 = a1;
        qk *= q;
        a1 = (qk as f64 + 0.5) as i32;
        vdk0[k] = a1 - a0;
    }
    vdk0[..nr0].sort_unstable();
    let mut vk0 = vec![k0 as i32];
    for k in 1..=nr0 {
        vk0.push(vk0[k - 1] + vdk0[k - 1]);
        if vdk0[k - 1] == 0 {
            return None;
        }
    }
    if !two {
        return Some(vk0.iter().map(|&v| v as u8 as u32).collect());
    }
    let nr1 = ((2 * find_bands(true, bands, k1, k2)) as u8).min(63) as usize;
    let q = find_initial_power(nr1 as u32, k1, k2);
    let mut qk = k1 as f32;
    let mut a1 = (qk as f64 + 0.5) as i32;
    let mut vdk1 = vec![0i32; 64];
    for k in 0..nr1 {
        let a0 = a1;
        qk *= q;
        a1 = (qk as f64 + 0.5) as i32;
        vdk1[k] = a1 - a0;
    }
    if nr1 == 0 {
        return None;
    }
    if vdk1[0] < vdk0[nr0 - 1] {
        vdk1[..nr1 + 1].sort_unstable();
        let change = vdk0[nr0 - 1] - vdk1[0];
        vdk1[0] = vdk0[nr0 - 1];
        vdk1[nr1 - 1] -= change;
    }
    vdk1[..nr1].sort_unstable();
    let mut vk1 = vec![k1 as i32];
    for k in 1..=nr1 {
        vk1.push(vk1[k - 1] + vdk1[k - 1]);
        if vdk1[k - 1] == 0 {
            return None;
        }
    }
    let n = (nr0 + nr1).min(64);
    let mut f: Vec<u32> = vk0.iter().map(|&v| v as u8 as u32).collect();
    for k in nr0 + 1..=n {
        f.push(vk1[k - nr0] as u8 as u32);
    }
    Some(f)
}

/// FAAD2 calc_sbr_tables; None on an error.
pub(super) fn calc_tables(h: &Header, rate: u32) -> Option<Tables> {
    let k0 = qmf_start(h.start, rate);
    let k2 = qmf_stop(h.stop, rate, k0);
    let mut bad = false;
    if rate >= 48000 {
        bad |= k2 as i32 - k0 as i32 > 32;
    } else if rate <= 32000 {
        bad |= k2 as i32 - k0 as i32 > 48;
    } else {
        bad |= k2 as i32 - k0 as i32 > 45;
    }
    let fm = master(k0, k2, h.freq_scale, h.alter_scale);
    let fm = fm?;
    let n_master = (fm.len() as u32 - 1).min(64);
    // derived_frequency_table
    if n_master <= h.xover {
        return None;
    }
    let n_high = n_master - h.xover;
    let n_low = (n_high >> 1) + (n_high - ((n_high >> 1) << 1));
    let hi: Vec<u32> = (0..=n_high).map(|k| fm[(k + h.xover) as usize]).collect();
    let m = hi[n_high as usize] as i32 - hi[0] as i32;
    if m > 49 {
        return None;
    }
    let kx = hi[0];
    if kx > 32 || kx as i32 + m > 64 {
        return None;
    }
    let nq = if h.noise_bands == 0 {
        1
    } else {
        (find_bands(false, h.noise_bands, kx, k2).max(1) as u8).min(5) as u32
    };
    if bad {
        return None;
    }
    Some(Tables {
        n: [n_low, n_high],
        nq,
        n_high,
    })
}

pub(super) fn log2_small(v: u32) -> u32 {
    const T: [u32; 10] = [0, 0, 1, 2, 2, 3, 3, 3, 3, 4];
    T.get(v as usize).copied().unwrap_or(0)
}
