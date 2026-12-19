// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! Dequantisation into the packed spectrum, spectral noise fill, stereo processing (sap_mode 1, 2 and full SAP)
//! and ungrouping (TS 103 190-1 5.1.3, 5.1.4, 5.3, Pseudocodes 21-25, 57, 59). Port of libac4dec `spectra.c`.

use crate::asf::{Chan, Framing, SF_NONE, Stereo};
use crate::bits::{R, e, np_sum};
use crate::tables::AC4T_RANDOM_NOISE;
use crate::{MAX_FRAME, MAX_SFB, MAX_WIN};
use std::sync::OnceLock;

const SF_OFFSET: i32 = 100;
const MAX_SPECTRAL_LINE: f64 = 1e9;

struct Tabs {
    pow43: Vec<f64>,
    sf_gain: [f64; 256],
}

fn tabs() -> &'static Tabs {
    static T: OnceLock<Tabs> = OnceLock::new();
    T.get_or_init(|| {
        let pow43 = (0..8192)
            .map(|i| std::hint::black_box(i as f64).powf(std::hint::black_box(4.0 / 3.0)))
            .collect();
        let mut sf_gain = [0.0; 256];
        for (i, g) in sf_gain.iter_mut().enumerate() {
            *g = std::hint::black_box(2.0f64)
                .powf(std::hint::black_box(0.25 * (i as i32 - SF_OFFSET) as f64));
        }
        Tabs { pow43, sf_gain }
    })
}

/// Dequantise into the packed spectrum; returns its length. asf.level when a line exceeds the sanity bound.
pub fn packed_spectrum(f: &Framing, ch: &Chan, spec: &mut [f64]) -> R<usize> {
    let t = tabs();
    let total = ch.n_lines as usize;
    spec[..total].iter_mut().for_each(|v| *v = 0.0);
    for g in 0..f.num_groups as usize {
        let tb = f.tab(g);
        let nw = f.nwin[g];
        let base = f.gbase[g];
        for sfb in 0..f.gmax[g] {
            let sf = ch.sfs[g][sfb as usize] as i32;
            if sf == SF_NONE as i32 || sfb + 1 > tb.num_sfb {
                continue;
            }
            let lo = base + tb.off[sfb as usize] as i32 * nw;
            let hi = (base + tb.off[sfb as usize + 1] as i32 * nw).min(total as i32);
            if hi <= lo {
                continue;
            }
            let gain = t.sf_gain[(sf & 255) as usize];
            for k in lo as usize..hi as usize {
                let q = ch.lines[k];
                if q == 0 {
                    spec[k] = 0.0;
                    continue;
                }
                let mut v = if q > 0 {
                    t.pow43[q as usize]
                } else {
                    -t.pow43[(-q) as usize]
                };
                v *= gain;
                if !(v.abs() <= MAX_SPECTRAL_LINE) {
                    return Err(e::LEVEL);
                }
                spec[k] = v;
            }
        }
    }
    Ok(total)
}

/// nRndStateSnf (Pseudocodes 24, 57).
#[derive(Clone, Copy, Default)]
pub struct SnfRng {
    a: u32,
    b: u32,
    state: u32,
    cur: u32,
}

impl SnfRng {
    pub fn reset(&mut self, sequence_counter: i32) {
        let start: i64 = 255 * (sequence_counter % 256) as i64;
        let a = start % 255;
        let b = (start / 255) % 256;
        let mut state = (a + 1) * ((a + 2) + 2 * b) / 2 + 255 * b * (255 + b) / 2;
        if start % 130560 >= 65280 {
            state += 128;
        }
        let cur = a * (a + 1) / 2 + b * 32386;
        self.a = (a & 255) as u32;
        self.b = (b & 255) as u32;
        self.state = state.rem_euclid(256) as u32;
        self.cur = cur.rem_euclid(256) as u32;
    }

    pub fn next(&mut self) -> f64 {
        let v: f32 = AC4T_RANDOM_NOISE[self.cur as usize] + AC4T_RANDOM_NOISE[self.state as usize];
        self.a = (self.a + 1) & 255;
        self.state = (self.state + 1) & 255;
        if self.a == 255 {
            self.cur = (self.cur + 1) & 255;
            self.b = (self.b + 1) & 255;
            self.a = 0;
        }
        self.cur = (self.cur + self.a) & 255;
        self.state = (self.state + self.b + self.a) & 255;
        v as f64
    }
}

fn band_level(spec: &[f64], lo: usize, hi: usize) -> Option<f64> {
    let mut sq = [0.0f64; MAX_FRAME];
    for k in lo..hi {
        sq[k - lo] = spec[k] * spec[k];
    }
    let en = np_sum(&sq[..hi - lo]);
    if !(en > 0.0) {
        return None;
    }
    Some(1.44269504 * (en / (hi - lo) as f64).ln())
}

/// Spectral noise fill of channel ch's packed spectrum (n lines); spec None only advances the generator.
pub fn noise_fill(
    f: &Framing,
    ch: &Chan,
    mut spec: Option<&mut [f64]>,
    n: i32,
    r: &mut SnfRng,
) -> R<()> {
    let mut prev = -1000.0;
    if !ch.has_snf {
        return Ok(());
    }
    if let Some(sp) = spec.as_deref() {
        'outer: for g in 0..f.num_groups as usize {
            let t = f.tab(g);
            let nw = f.nwin[g];
            let base = f.gbase[g];
            let m = f.gmax[g].min(t.num_sfb);
            for sfb in 0..m as usize {
                let lo = base + t.off[sfb] as i32 * nw;
                let hi = (base + t.off[sfb + 1] as i32 * nw).min(n);
                if hi > lo {
                    if let Some(l) = band_level(sp, lo as usize, hi as usize) {
                        prev = l;
                        break 'outer;
                    }
                }
            }
        }
    }
    for g in 0..f.num_groups as usize {
        let t = f.tab(g);
        let nw = f.nwin[g];
        let base = f.gbase[g];
        let m = f.gmax[g].min(t.num_sfb);
        for sfb in 0..m as usize {
            let lo = base + t.off[sfb] as i32 * nw;
            let mut hi = base + t.off[sfb + 1] as i32 * nw;
            let d = ch.snf[g][sfb];
            if spec.is_some() && hi > n {
                hi = n;
            }
            if hi <= lo {
                continue;
            }
            if let Some(sp) = spec.as_deref() {
                if let Some(l) = band_level(sp, lo as usize, hi as usize) {
                    prev = l;
                    continue;
                }
            } else if d == SF_NONE {
                continue;
            }
            if d == SF_NONE || d == -17 {
                continue;
            }
            prev += d as f64;
            let Some(sp) = spec.as_deref_mut() else {
                for _ in lo..hi {
                    r.next();
                }
                continue;
            };
            let amp = 2.0f64.powf(0.5 * prev);
            for k in lo as usize..hi as usize {
                let v = r.next() * amp;
                if !(v.abs() <= MAX_SPECTRAL_LINE) {
                    return Err(e::LEVEL);
                }
                sp[k] = v;
            }
        }
    }
    Ok(())
}

fn sap_alpha_q(st: &Stereo, f: &Framing, out: &mut [[i32; MAX_SFB]; MAX_WIN]) {
    let mut prev_q = [0i32; MAX_SFB];
    let mut q = [0i32; MAX_SFB];
    let mut max_sfb_prev = if f.num_groups != 0 { f.gmax[0] } else { 0 };
    for g in 0..f.num_groups as usize {
        let m = f.gmax[g] as usize;
        for sfb in 0..m {
            q[sfb] = 0;
            out[g][sfb] = SF_NONE as i32;
        }
        for sfb in 0..m {
            if st.coeff_used[g][sfb] == 0 {
                continue;
            }
            if sfb % 2 == 1 {
                q[sfb] = q[sfb - 1];
            } else {
                let delta = st.dpcm[g][sfb] as i32 - 60;
                let code_delta = if g == 0 || m as i32 != max_sfb_prev {
                    0
                } else {
                    st.delta_code_time
                };
                q[sfb] = if code_delta != 0 {
                    prev_q[sfb] + delta
                } else if sfb == 0 {
                    delta
                } else {
                    q[sfb - 2] + delta
                };
            }
            out[g][sfb] = q[sfb];
        }
        prev_q[..m].copy_from_slice(&q[..m]);
        max_sfb_prev = m as i32;
    }
}

/// The stereo operation on packed spectra m, s (n lines).
pub fn unmix(m: &mut [f64], s: &mut [f64], n: usize, st: &Stereo, f: &Framing) {
    if st.sap_mode == 2 {
        for k in 0..n {
            let (a, b) = (m[k], s[k]);
            m[k] = a + b;
            s[k] = a - b;
        }
        return;
    }
    if st.sap_mode == 1 || st.sap_mode == 3 {
        let mut alpha = [[0i32; MAX_SFB]; MAX_WIN];
        if st.sap_mode == 3 {
            sap_alpha_q(st, f, &mut alpha);
        }
        for g in 0..f.num_groups as usize {
            let t = f.tab(g);
            let nw = f.nwin[g];
            let base = f.gbase[g];
            for sfb in 0..f.gmax[g] as usize {
                if sfb as i32 + 1 >= t.num_sfb + 1 {
                    continue;
                }
                let (a, b, c, d);
                if st.sap_mode == 1 {
                    if st.ms_used[g][sfb] == 0 {
                        continue;
                    }
                    (a, b, c, d) = (1.0, 1.0, 1.0, -1.0);
                } else {
                    let q = alpha[g][sfb];
                    if q == SF_NONE as i32 {
                        continue;
                    }
                    a = 1.0 + 0.1 * q as f64;
                    b = 1.0;
                    c = 1.0 - 0.1 * q as f64;
                    d = -1.0;
                }
                let lo = (base + t.off[sfb] as i32 * nw) as usize;
                let hi = ((base + t.off[sfb + 1] as i32 * nw) as usize).min(n);
                for k in lo..hi {
                    let (x, y) = (m[k], s[k]);
                    if st.sap_mode == 1 {
                        m[k] = x + y;
                        s[k] = x - y;
                    } else {
                        m[k] = a * x + b * y;
                        s[k] = c * x + d * y;
                    }
                }
            }
        }
    }
}

/// Packed -> per-window spectra into win_buf; lens receives the window lengths.
pub fn ungroup(packed: &[f64], n: usize, f: &Framing, win_buf: &mut [f64], lens: &mut [i32]) {
    let mut off = [0usize; MAX_WIN + 1];
    for w in 0..f.num_windows as usize {
        lens[w] = f.glen[f.w2g[w] as usize];
        off[w + 1] = off[w] + lens[w] as usize;
    }
    win_buf[..off[f.num_windows as usize]]
        .iter_mut()
        .for_each(|v| *v = 0.0);
    let mut k = 0usize;
    let mut win = 0usize;
    for g in 0..f.num_groups as usize {
        let t = f.tab(g);
        let nw = f.nwin[g] as usize;
        let m = f.gmax[g].min(t.num_sfb) as usize;
        for sfb in 0..m {
            let lo = t.off[sfb] as usize;
            let hi = t.off[sfb + 1] as usize;
            for w in 0..nw {
                let len = hi - lo;
                if k + len > n {
                    return;
                }
                let o = off[win + w] + lo;
                win_buf[o..o + len].copy_from_slice(&packed[k..k + len]);
                k += len;
            }
        }
        win += nw;
    }
}

const MP: usize = 3;
const MQ: usize = 4;
const MR: usize = 5;
const MS: usize = 6;
const MATSEL3: [[usize; 7]; 12] = [
    [0, 1, MP, 2, MR, MQ, MS],
    [1, 0, MP, 2, MQ, MR, MS],
    [0, 2, MP, 1, MR, MS, MQ],
    [1, 2, 0, MQ, MR, MP, MS],
    [0, 2, 1, MQ, MP, MR, MS],
    [2, 1, 0, MQ, MR, MS, MP],
    [1, 0, 2, MQ, MS, MP, MR],
    [0, 1, 2, MQ, MP, MS, MR],
    [2, 0, 1, MQ, MS, MR, MP],
    [2, 1, MP, 0, MS, MQ, MR],
    [2, 0, MP, 1, MQ, MS, MR],
    [1, 2, MP, 0, MS, MR, MQ],
];

/// Two distinct rows of tr as mutable slices.
fn two_mut(tr: &mut [Vec<f64>], i: usize, j: usize) -> (&mut [f64], &mut [f64]) {
    assert!(i != j);
    if i < j {
        let (a, b) = tr.split_at_mut(j);
        (&mut a[i][..], &mut b[0][..])
    } else {
        let (a, b) = tr.split_at_mut(i);
        (&mut b[0][..], &mut a[j][..])
    }
}

fn matrix3(tr: &mut [Vec<f64>], n: usize, matsel: usize, st: &[Stereo], f: &Framing) {
    let m = MATSEL3[matsel];
    // buf[name] = which row of tr holds it
    let mut buf = [0usize, 1, 2, 0, 0, 0, 0];
    {
        let (x, y) = two_mut(tr, buf[m[0]], buf[m[1]]);
        unmix(x, y, n, &st[0], f);
    }
    buf[MP] = buf[m[0]];
    buf[MQ] = buf[m[1]];
    {
        let (x, y) = two_mut(tr, buf[m[2]], buf[m[3]]);
        unmix(x, y, n, &st[1], f);
    }
    buf[MR] = buf[m[2]];
    buf[MS] = buf[m[3]];
    let tmp: Vec<Vec<f64>> = (0..3).map(|i| tr[buf[m[4 + i]]][..n].to_vec()).collect();
    for i in 0..3 {
        tr[i][..n].copy_from_slice(&tmp[i]);
    }
}

/// The matrix of a two / three / four / five_channel_data element (kind 2 - 5) on packed spectra sharing framing f.
pub fn matrix(tr: &mut [Vec<f64>], n: usize, kind: i32, matsel: i32, st: &[Stereo], f: &Framing) {
    match kind {
        3 => matrix3(tr, n, matsel as usize, st, f),
        4 => {
            let (a, b) = two_mut(tr, 0, 1);
            unmix(a, b, n, &st[0], f);
            let (a, b) = two_mut(tr, 2, 3);
            unmix(a, b, n, &st[1], f);
            let (a, b) = two_mut(tr, 0, 2);
            unmix(a, b, n, &st[2], f);
            let (a, b) = two_mut(tr, 1, 3);
            unmix(a, b, n, &st[3], f);
        }
        5 => {
            matrix3(tr, n, matsel as usize, st, f);
            let (a, b) = two_mut(tr, 3, 4);
            unmix(a, b, n, &st[2], f);
            let (a, b) = two_mut(tr, 0, 3);
            unmix(a, b, n, &st[3], f);
            let (a, b) = two_mut(tr, 1, 4);
            unmix(a, b, n, &st[4], f);
        }
        _ => {
            let (a, b) = two_mut(tr, 0, 1);
            unmix(a, b, n, &st[0], f);
        }
    }
}

/// The stereo operation per window (after ungrouping; f the framing the chparam_info was read with).
pub fn unmix_windows(
    wa: &mut [f64],
    wb: &mut [f64],
    lens: &[i32],
    nwin: usize,
    st: &Stereo,
    f: &Framing,
) {
    let mut alpha = [[0i32; MAX_SFB]; MAX_WIN];
    if st.sap_mode <= 0 {
        return;
    }
    if st.sap_mode == 3 {
        sap_alpha_q(st, f, &mut alpha);
    }
    let mut off = 0usize;
    for w in 0..nwin {
        let len = lens[w] as usize;
        let x = &mut wa[off..off + len];
        let y = &mut wb[off..off + len];
        let g = f.w2g[w] as usize;
        off += len;
        if st.sap_mode == 2 {
            for k in 0..len {
                let (a, b) = (x[k], y[k]);
                x[k] = a + b;
                y[k] = a - b;
            }
            continue;
        }
        if g >= f.num_groups as usize {
            continue;
        }
        let t = f.tab(g);
        let mut sfb = 0usize;
        while (sfb as i32) < f.gmax[g] && (sfb as i32) < t.num_sfb {
            let lo = t.off[sfb] as usize;
            let hi = (t.off[sfb + 1] as usize).min(len);
            let (a, b, c, d);
            if st.sap_mode == 1 {
                if st.ms_used[g][sfb] == 0 {
                    sfb += 1;
                    continue;
                }
                (a, b, c, d) = (1.0, 1.0, 1.0, -1.0);
            } else {
                let q = alpha[g][sfb];
                if q == SF_NONE as i32 {
                    sfb += 1;
                    continue;
                }
                a = 1.0 + 0.1 * q as f64;
                b = 1.0;
                c = 1.0 - 0.1 * q as f64;
                d = -1.0;
            }
            for k in lo..hi {
                let (u, v) = (x[k], y[k]);
                x[k] = a * u + b * v;
                y[k] = c * u + d * v;
            }
            sfb += 1;
        }
    }
}
