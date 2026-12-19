// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! IMDCT, KBD windows with block switching, overlap-add (TS 103 190-1 5.5.2, 5.5.3, Table 185). Port of
//! libac4dec `filterbank.c`: a DCT-IV through an N/2-point complex FFT (N/2 = R 2^k, R = 1, 3 or 15), scaled
//! as (2 sum) / N * IMDCT_K / 2 with IMDCT_K = sqrt(2 * 1536).

use crate::MAX_FRAME;
use std::f64::consts::PI;

const N_LEN: usize = 15;
const LENS: [i32; N_LEN] = [
    2048, 1920, 1536, 1024, 960, 768, 512, 480, 384, 256, 240, 192, 128, 120, 96,
];

fn len_index(n: i32) -> Option<usize> {
    LENS.iter().position(|&l| l == n)
}

fn alpha_for(n: i32) -> f64 {
    match n {
        2048 | 1920 | 1536 => 3.0,
        1024 | 960 | 768 => 4.0,
        512 | 480 | 384 => 4.5,
        256 | 240 | 192 => 5.0,
        128 | 120 | 96 => 6.0,
        _ => 4.0,
    }
}

pub(crate) fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = 0.25 * x * x;
    for k in 1..500 {
        term *= q / (k as f64 * k as f64);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

/// KBD_LEFT(n, alpha): the rising half, length n.
fn kbd_left(n: usize, alpha: f64, w: &mut [f64]) {
    let mut c = vec![0.0f64; n + 1];
    let i0a = bessel_i0(PI * alpha);
    let mut acc = 0.0;
    for p in 0..=n {
        let r = 2.0 * p as f64 / n as f64 - 1.0;
        let mut v = 1.0 - r * r;
        if v < 0.0 {
            v = 0.0;
        }
        acc += bessel_i0(PI * alpha * v.sqrt()) / i0a;
        c[p] = acc;
    }
    for p in 0..n {
        w[p] = (c[p] / c[n]).sqrt();
    }
}

struct Dct4Plan {
    n: usize,
    m: usize,
    p: usize,
    r: usize,
    pre_re: Vec<f64>,
    pre_im: Vec<f64>,
    post_re: Vec<f64>,
    post_im: Vec<f64>,
    tw_p_re: Vec<f64>,
    tw_p_im: Vec<f64>,
    tw_m_re: Vec<f64>,
    tw_m_im: Vec<f64>,
    rev: Vec<usize>,
}

impl Dct4Plan {
    fn new(n: usize) -> Dct4Plan {
        let m = n / 2;
        let r = if m % 15 == 0 {
            15
        } else if m % 3 == 0 {
            3
        } else {
            1
        };
        let p = m / r;
        let mut log_p = 0;
        while (1usize << log_p) < p {
            log_p += 1;
        }
        assert!(1usize << log_p == p);
        let mut pl = Dct4Plan {
            n,
            m,
            p,
            r,
            pre_re: vec![0.0; m],
            pre_im: vec![0.0; m],
            post_re: vec![0.0; m],
            post_im: vec![0.0; m],
            tw_p_re: vec![0.0; p / 2],
            tw_p_im: vec![0.0; p / 2],
            tw_m_re: vec![0.0; m],
            tw_m_im: vec![0.0; m],
            rev: vec![0; p],
        };
        for k in 0..m {
            let a = -PI * (4.0 * k as f64 + 1.0) / (4.0 * n as f64);
            let b = -PI * k as f64 / n as f64;
            let c = -2.0 * PI * k as f64 / m as f64;
            pl.pre_re[k] = a.cos();
            pl.pre_im[k] = a.sin();
            pl.post_re[k] = b.cos();
            pl.post_im[k] = b.sin();
            pl.tw_m_re[k] = c.cos();
            pl.tw_m_im[k] = c.sin();
        }
        for k in 0..p / 2 {
            let a = -2.0 * PI * k as f64 / p as f64;
            pl.tw_p_re[k] = a.cos();
            pl.tw_p_im[k] = a.sin();
        }
        for k in 0..p {
            let (mut rr, mut x) = (0, k);
            for _ in 0..log_p {
                rr = (rr << 1) | (x & 1);
                x >>= 1;
            }
            pl.rev[k] = rr;
        }
        pl
    }

    fn fft2(&self, re: &mut [f64], im: &mut [f64]) {
        let p = self.p;
        let mut len = 2;
        while len <= p {
            let half = len >> 1;
            let step = p / len;
            let mut i = 0;
            while i < p {
                for j in 0..half {
                    let wr = self.tw_p_re[j * step];
                    let wi = self.tw_p_im[j * step];
                    let (a, b) = (i + j, i + j + half);
                    let tr = re[b] * wr - im[b] * wi;
                    let ti = re[b] * wi + im[b] * wr;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
                i += len;
            }
            len <<= 1;
        }
    }

    /// DCT-IV of x into y (N values); tmp >= 4 M.
    fn dct4(&self, x: &[f64], y: &mut [f64], tmp: &mut [f64]) {
        let (nn, m, p, r) = (self.n, self.m, self.p, self.r);
        let (v, z) = tmp.split_at_mut(2 * m);
        let (vr, vi) = v.split_at_mut(m);
        let (zr, zi) = z.split_at_mut(m);
        for rr in 0..r {
            let br = &mut vr[rr * p..rr * p + p];
            let bi = &mut vi[rr * p..rr * p + p];
            for n in 0..p {
                let mm = r * n + rr;
                let a = x[2 * mm];
                let b = x[nn - 1 - 2 * mm];
                let pr = self.pre_re[mm];
                let pi = self.pre_im[mm];
                let d = self.rev[n];
                br[d] = a * pr - b * pi;
                bi[d] = a * pi + b * pr;
            }
            self.fft2(br, bi);
        }
        if r == 1 {
            zr[..m].copy_from_slice(&vr[..m]);
            zi[..m].copy_from_slice(&vi[..m]);
        } else if r == 3 {
            let c3 = -0.5;
            let s3 = -0.86602540378443864676;
            for k in 0..p {
                let (f0r, f0i) = (vr[k], vi[k]);
                let (w1r, w1i) = (self.tw_m_re[k], self.tw_m_im[k]);
                let (w2r, w2i) = (self.tw_m_re[(2 * k) % m], self.tw_m_im[(2 * k) % m]);
                let f1r = vr[p + k] * w1r - vi[p + k] * w1i;
                let f1i = vr[p + k] * w1i + vi[p + k] * w1r;
                let f2r = vr[2 * p + k] * w2r - vi[2 * p + k] * w2i;
                let f2i = vr[2 * p + k] * w2i + vi[2 * p + k] * w2r;
                let (sr, si) = (f1r + f2r, f1i + f2i);
                let (dr, di) = (f1r - f2r, f1i - f2i);
                zr[k] = f0r + sr;
                zi[k] = f0i + si;
                zr[k + p] = f0r + c3 * sr - s3 * di;
                zi[k + p] = f0i + c3 * si + s3 * dr;
                zr[k + 2 * p] = f0r + c3 * sr + s3 * di;
                zi[k + 2 * p] = f0i + c3 * si - s3 * dr;
            }
        } else {
            for k in 0..p {
                for q in 0..r {
                    let (mut ar, mut ai) = (0.0, 0.0);
                    let kk = k + p * q;
                    for rr in 0..r {
                        let e = (rr * kk) % m;
                        let (wr, wi) = (self.tw_m_re[e], self.tw_m_im[e]);
                        ar += vr[rr * p + k] * wr - vi[rr * p + k] * wi;
                        ai += vr[rr * p + k] * wi + vi[rr * p + k] * wr;
                    }
                    zr[kk] = ar;
                    zi[kk] = ai;
                }
            }
        }
        for k in 0..m {
            let cr = zr[k] * self.post_re[k] - zi[k] * self.post_im[k];
            let ci = zr[k] * self.post_im[k] + zi[k] * self.post_re[k];
            y[2 * k] = cr;
            y[nn - 1 - 2 * k] = -ci;
        }
    }
}

/// The IMDCT plans and windows of every AC-4 transform length.
pub struct FbTables {
    plan: Vec<Dct4Plan>,
    /// left_window(n, n_prev): lw[i][j] of length LENS[i]
    lw: Vec<Vec<Vec<f64>>>,
}

impl FbTables {
    pub fn new() -> FbTables {
        let plan = LENS.iter().map(|&n| Dct4Plan::new(n as usize)).collect();
        let mut lw = Vec::with_capacity(N_LEN);
        for i in 0..N_LEN {
            let mut row = Vec::with_capacity(N_LEN);
            for j in 0..N_LEN {
                let (n, np) = (LENS[i] as usize, LENS[j] as usize);
                let nw = n.min(np);
                let nskip = (n - nw) / 2;
                let mut w = vec![1.0; n];
                for v in w.iter_mut().take(nskip) {
                    *v = 0.0;
                }
                kbd_left(nw, alpha_for(nw as i32), &mut w[nskip..]);
                row.push(w);
            }
            lw.push(row);
        }
        FbTables { plan, lw }
    }
}

impl Default for FbTables {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
pub struct FbState {
    pub overlap: Vec<f64>,
    /// 0 = no block yet
    pub n_prev: i32,
    /// the frame length (0: 1536)
    pub n_full: i32,
}

impl Default for FbState {
    fn default() -> Self {
        FbState {
            overlap: vec![0.0; MAX_FRAME],
            n_prev: 0,
            n_full: 0,
        }
    }
}

impl FbState {
    pub fn clear(&mut self) {
        self.overlap.iter_mut().for_each(|v| *v = 0.0);
        self.n_prev = 0;
        self.n_full = 0;
    }
}

/// One block of n spectral lines -> n output samples. tmp: >= 3 MAX_FRAME.
pub fn fb_block(
    t: &FbTables,
    s: &mut FbState,
    x: &[f64],
    n: i32,
    out: &mut [f64],
    tmp: &mut [f64],
) {
    let nf = if s.n_full != 0 {
        s.n_full
    } else {
        crate::DEFAULT_FRAME as i32
    };
    let i = len_index(n);
    let Some(i) = i.filter(|_| n <= nf) else {
        for v in out.iter_mut().take(n.max(0) as usize) {
            *v = 0.0;
        }
        return;
    };
    if s.n_prev == 0 {
        s.n_prev = n;
    }
    let n_prev = s.n_prev as usize;
    let ip = len_index(s.n_prev).unwrap_or(i);
    let (folded, work) = tmp.split_at_mut(MAX_FRAME);
    t.plan[i].dct4(x, folded, work);
    let n = n as usize;
    let nf = nf as usize;
    let h = n / 2;
    let scale = (2.0f64 * 1536.0).sqrt() / 2.0;
    for k in 0..n {
        folded[k] = 2.0 * folded[k] / n as f64 * scale;
    }
    let w = &t.lw[i][ip];
    let wrv = &t.lw[ip][i];
    let nskip = (nf - n) / 2;
    let nskip_prev = (nf - n_prev) / 2;
    let ov = &mut s.overlap;
    for k in 0..n_prev {
        ov[nskip_prev + k] *= wrv[n_prev - 1 - k];
    }
    for k in 0..h {
        ov[nskip + k] += folded[h + k] * w[k];
    }
    for k in 0..h {
        ov[nskip + h + k] += -folded[n - 1 - k] * w[h + k];
    }
    out[..n].copy_from_slice(&ov[..n]);
    ov.copy_within(n..nf, 0);
    for v in &mut ov[nf - n..nf] {
        *v = 0.0;
    }
    for k in 0..h {
        ov[nskip + k] = -folded[h - 1 - k];
    }
    for k in 0..h {
        ov[nskip + h + k] = -folded[k];
    }
    s.n_prev = n as i32;
}
