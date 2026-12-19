// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! The output resampler (TS 103 190-1 Tables 83 / 84: up / down = 1001/960, 25/24 or 15/16; 1 passes through).
//! Port of libac4dec `resample.c`: scipy's resample_poly (Kaiser window, beta 5, 2 half + 1 taps with
//! half = 10 max(up, down), cutoff 1 / max(up, down)) on the input delayed by 16 samples, as a direct polyphase
//! convolution. After n input samples in total exactly ceil(n up / down) outputs have been given.

use std::f64::consts::PI;

const DELAY: i64 = 16;
pub const RS_HIST: usize = 64;

pub struct RsFilter {
    up: i32,
    down: i32,
    half: i32,
    nph: usize,
    /// ph[phi * nph + j] = h[phi + up j] (0 past the end)
    ph: Vec<f64>,
}

fn bessel_i0(x: f64) -> f64 {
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

fn gcd(mut a: i32, mut b: i32) -> i32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

impl Default for RsFilter {
    fn default() -> RsFilter {
        RsFilter::new()
    }
}

impl RsFilter {
    pub fn new_ratio(up: i32, down: i32) -> Option<RsFilter> {
        if up < 1 || down < 1 {
            return None;
        }
        let g = gcd(up, down);
        let (up, down) = (up / g, down / g);
        let mut f = RsFilter {
            up,
            down,
            half: 0,
            nph: 0,
            ph: Vec::new(),
        };
        if up == down {
            return Some(f);
        }
        let mx = up.max(down);
        f.half = 10 * mx;
        let ntaps = 2 * f.half + 1;
        let mut nph = (ntaps + up - 1) / up;
        nph = (nph + 2) / 3 * 3;
        f.nph = nph as usize;
        let beta = 5.0;
        let i0b = bessel_i0(beta);
        let fc = 1.0 / mx as f64;
        let alpha = 0.5 * (ntaps - 1) as f64;
        let mut h = vec![0.0f64; ntaps as usize];
        for n in 0..ntaps {
            let m = n as f64 - alpha;
            let x = fc * m;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (PI * x).sin() / (PI * x)
            };
            let r = (n as f64 - alpha) / alpha;
            let a = 1.0 - r * r;
            let win = bessel_i0(beta * (if a > 0.0 { 1.0 - r * r } else { 0.0 }).sqrt()) / i0b;
            h[n as usize] = fc * sinc * win;
        }
        let mut s = 0.0;
        for v in &h {
            s += *v;
        }
        for v in h.iter_mut() {
            *v = *v / s * up as f64;
        }
        f.ph = vec![0.0; up as usize * f.nph];
        for n in 0..up as usize {
            for j in 0..f.nph {
                let k = n + up as usize * j;
                f.ph[n * f.nph + j] = if k < ntaps as usize { h[k] } else { 0.0 };
            }
        }
        Some(f)
    }

    pub fn new() -> RsFilter {
        RsFilter::new_ratio(1001, 960).expect("ratio")
    }

    /// (up, down, passes through)
    pub fn ratio(&self) -> (i32, i32, bool) {
        (self.up, self.down, self.up == self.down)
    }
}

#[derive(Clone)]
pub struct RsState {
    hist: [f64; RS_HIST],
    n_in: i64,
    n_out: i64,
}

impl Default for RsState {
    fn default() -> Self {
        RsState {
            hist: [0.0; RS_HIST],
            n_in: DELAY,
            n_out: 0,
        }
    }
}

impl RsState {
    /// Push the input samples x; appends the outputs to out and returns their count.
    pub fn push(&mut self, f: &RsFilter, x: &[f64], out: &mut Vec<f64>) -> usize {
        let n = x.len();
        if f.up == f.down {
            out.extend_from_slice(x);
            self.n_out += n as i64;
            return n;
        }
        let (up, down, nph) = (f.up as i64, f.down as i64, f.nph);
        let mut buf = [0.0f64; RS_HIST + 4096];
        let mut nout = 0;
        let mut done = 0;
        while done < n {
            let chunk = (n - done).min(4096);
            buf[..RS_HIST].copy_from_slice(&self.hist);
            buf[RS_HIST..RS_HIST + chunk].copy_from_slice(&x[done..done + chunk]);
            let silent = buf[..RS_HIST + chunk].iter().all(|v| *v == 0.0);
            let base = self.n_in - RS_HIST as i64;
            self.n_in += chunk as i64;
            let n_real = self.n_in - DELAY;
            let m_hi = (n_real * up + down - 1) / down;
            if silent {
                for _ in self.n_out..m_hi {
                    out.push(0.0);
                    nout += 1;
                }
            } else if self.n_out < m_hi {
                let c = self.n_out * down + f.half as i64;
                let mut nh = c / up;
                let mut phi = c % up;
                for _ in self.n_out..m_hi {
                    let hp = &f.ph[phi as usize * nph..];
                    let xi = (nh - base) as usize;
                    let (mut a0, mut a1, mut a2) = (0.0, 0.0, 0.0);
                    let mut j = 0;
                    while j < nph {
                        a0 += hp[j] * buf[xi - j];
                        a1 += hp[j + 1] * buf[xi - j - 1];
                        a2 += hp[j + 2] * buf[xi - j - 2];
                        j += 3;
                    }
                    out.push((a0 + a1) + a2);
                    nout += 1;
                    phi += down;
                    while phi >= up {
                        phi -= up;
                        nh += 1;
                    }
                }
            }
            self.n_out = m_hi;
            self.hist.copy_from_slice(&buf[chunk..chunk + RS_HIST]);
            done += chunk;
        }
        nout
    }
}
