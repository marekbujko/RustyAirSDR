// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

/// the tracks to dequantise
pub(super) fn need_mask(e: &Element, mask: u32) -> u32 {
    let mut m = mask;
    for i in 0..e.n_steps {
        let mut km = 0u32;
        for j in 0..e.steps[i].nk as usize {
            km |= 1 << e.steps[i].key[j];
        }
        if km & mask != 0 {
            m |= km;
        }
    }
    for i in 0..e.n_side {
        let km = (1u32 << e.side[i].ka) | (1u32 << e.side[i].kb);
        if km & m != 0 {
            m |= km;
        }
    }
    m
}

/// substream idx of a frame (its bytes; None when outside the table)
pub(super) fn sub_bytes<'a>(t: &Toc, data: &'a [u8], idx: i64) -> Option<&'a [u8]> {
    if idx < 0 || idx >= t.n_sizes as i64 || idx as usize >= toc::MAX_SIZES {
        return None;
    }
    let len = data.len();
    let mut o = t.toc_bytes.wrapping_add(t.payload_base as usize);
    for i in 0..idx as usize {
        o = o.wrapping_add(t.sizes[i] as usize);
    }
    if o > len {
        o = len;
    }
    let sl = (t.sizes[idx as usize] as usize).min(len - o);
    Some(&data[o..o + sl])
}

pub(super) fn np_frame_stats(x: &[f64], sq: &mut [f64]) -> (f64, f64) {
    let n = x.len();
    let mut m = 0.0f64;
    let mut nan = false;
    for i in 0..n {
        let a = x[i].abs();
        sq[i] = x[i] * x[i];
        if a.is_nan() {
            nan = true;
        } else if a > m {
            m = a;
        }
    }
    let rms = (np_sum(&sq[..n]) / n as f64).sqrt();
    (rms, if nan { f64::NAN } else { m })
}

pub(super) fn mix_db(x: f64) -> f64 {
    if x.is_infinite() && x < 0.0 {
        0.0
    } else {
        10f64.powf(x / 20.0)
    }
}

/// mix.pan_gains over the element's loudspeakers (slot mask)
pub(super) fn pan_gains(angle: f64, mask: u32, g: &mut [f64; NOUT]) {
    const SL: [usize; 5] = [CH_LS, CH_L, CH_C, CH_R, CH_RS];
    const AZ: [f64; 5] = [-110.0, -30.0, 0.0, 30.0, 110.0];
    let mut sp = [0usize; 6];
    let mut az = [0.0f64; 6];
    let mut n = 0;
    g.iter_mut().for_each(|v| *v = 0.0);
    for i in 0..5 {
        if mask & (1 << SL[i]) != 0 {
            sp[n] = SL[i];
            az[n] = AZ[i];
            n += 1;
        }
    }
    if n == 0 {
        return;
    }
    if n == 1 {
        g[sp[0]] = 1.0;
        return;
    }
    let a = (angle + 180.0) % 360.0 - 180.0;
    sp[n] = sp[0];
    az[n] = az[0] + 360.0;
    for i in 0..n {
        let x = if a >= az[i] { a } else { a + 360.0 };
        if az[i] <= x && x <= az[i + 1] {
            let t = if az[i + 1] > az[i] {
                (x - az[i]) / (az[i + 1] - az[i])
            } else {
                0.0
            };
            g[sp[i]] = 1.0 - t;
            g[sp[i + 1]] += t;
            return;
        }
    }
    g[sp[0]] = 1.0;
}

/// two different rows of a Vec<Vec<f64>>, both mutable
pub(super) fn two_mut<T>(v: &mut [T], a: usize, b: usize) -> (&mut T, &mut T) {
    assert!(a != b);
    if a < b {
        let (x, y) = v.split_at_mut(b);
        (&mut x[a], &mut y[0])
    } else {
        let (x, y) = v.split_at_mut(a);
        (&mut y[0], &mut x[b])
    }
}

pub(super) fn huff(b: &crate::tables::Book) -> Huff {
    Huff::build(b).expect("AC-4 table")
}
