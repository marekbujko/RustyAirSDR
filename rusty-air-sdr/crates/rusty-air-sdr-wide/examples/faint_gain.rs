// SPDX-License-Identifier: GPL-3.0-or-later
//! How faint a signal the faint-signal detector finds, against the signal
//! finder of the identifier (`sigid::find_regions`, what Wide search and
//! "Identify all signals" use).
//!
//! Synthetic: `cargo run --release -p rusty-air-sdr-wide --example faint_gain -- sweep [seconds]`
//! prints, for signals 2, 12.5 and 200 kHz wide in white noise at 2.4 MS/s,
//! the weakest SNR (signal power over the noise in its own width) that
//! each finds in 3 of 3 tries, and the false finds on noise alone.
//!
//! A recording: `... -- file <path> <rate> <cs8|cu8|cs16|cf32> [seconds]`
//! lists what each finds in it (frequencies as offsets from the centre).

use rusty_air_sdr_core::Complex32;
use rusty_air_sdr_dsp::faint::{FaintDetector, FaintParams};
use rusty_air_sdr_dsp::spectrum::Spectrum;
use rusty_air_sdr_wide::sigid::find_regions;
use std::f64::consts::TAU;

const FS: f64 = 2.4e6;
const FFT: usize = 8192;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn uni(&mut self) -> f64 {
        ((self.next() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    /// Complex Gaussian of power 1.
    fn gauss(&mut self) -> Complex32 {
        let r = (-self.uni().ln()).sqrt();
        let a = TAU * self.uni();
        Complex32::new((r * a.cos()) as f32, (r * a.sin()) as f32)
    }
}

/// Noise-like signal of about `bw` Hz (white noise through three moving
/// averages) at `f0`, power `p`; returns its noise-equivalent width too.
struct Sig {
    len: usize,
    rings: [Vec<Complex32>; 3],
    sums: [Complex32; 3],
    pos: usize,
    gain: f32,
    ph: f64,
    dph: f64,
}
impl Sig {
    fn new(bw: f64, f0: f64, p: f64) -> (Sig, f64) {
        let len = (FS / bw).round().max(1.0) as usize;
        // impulse response of the three averages: its noise width and power
        let mut h = vec![1.0f64; len];
        for _ in 0..2 {
            let mut g = vec![0.0; h.len() + len - 1];
            for (i, &v) in h.iter().enumerate() {
                for k in 0..len {
                    g[i + k] += v;
                }
            }
            h = g;
        }
        let s1: f64 = h.iter().sum();
        let s2: f64 = h.iter().map(|v| v * v).sum();
        let enbw = FS * s2 / (s1 * s1);
        // output power of unit white noise through h / len^3
        let pout = s2 / (len as f64).powi(6);
        let gain = (p / pout).sqrt() as f32 / (len as f32).powi(3);
        let z = Complex32::default();
        let sig = Sig {
            len,
            rings: [vec![z; len], vec![z; len], vec![z; len]],
            sums: [z; 3],
            pos: 0,
            gain,
            ph: 0.0,
            dph: TAU * f0 / FS,
        };
        (sig, enbw)
    }
    fn next(&mut self, w: Complex32) -> Complex32 {
        let mut v = w;
        for k in 0..3 {
            self.sums[k] += v - self.rings[k][self.pos];
            self.rings[k][self.pos] = v;
            v = self.sums[k];
        }
        self.pos = (self.pos + 1) % self.len;
        self.ph = (self.ph + self.dph) % TAU;
        v * self.gain * Complex32::new(self.ph.cos() as f32, self.ph.sin() as f32)
    }
}

fn bin_of(hz: f64) -> f64 {
    hz / FS * FFT as f64 + (FFT / 2) as f64
}

/// One try: (faint finds it, find_regions finds it, false faint finds,
/// false find_regions finds).
fn trial(seed: u64, bw: f64, snr_db: f64, seconds: f64, with_sig: bool) -> (bool, bool, usize, usize) {
    let f0 = 310e3;
    let mut rng = Rng(seed | 1);
    let (mut sig, enbw) = Sig::new(bw, f0, 0.0);
    let (s2, _) = Sig::new(bw, f0, enbw / FS * 10f64.powf(snr_db / 10.0));
    sig.gain = if with_sig { s2.gain } else { 0.0 };
    let mut spec = Spectrum::new(FFT, FS, 10.0);
    spec.set_averaging(1.0);
    let mut det = FaintDetector::new(FFT, 1e9);
    let total = (seconds * FS) as usize;
    let cap = (2.0 * FS) as usize;
    let mut first = Vec::with_capacity(cap);
    let mut buf = vec![Complex32::default(); 24_000];
    let mut done = 0;
    while done < total {
        let n = buf.len().min(total - done);
        for v in &mut buf[..n] {
            let w = rng.gauss();
            let s = sig.next(rng.gauss());
            *v = w + s;
        }
        if first.len() < cap {
            let k = (cap - first.len()).min(n);
            first.extend_from_slice(&buf[..k]);
        }
        spec.push(&buf[..n]);
        if spec.take().is_some() {
            let (p, b) = spec.frame_power();
            det.add(p, b);
        }
        done += n;
    }
    let (lo, hi) = (bin_of(f0 - bw), bin_of(f0 + bw));
    let finds = det.detect(&FaintParams::default());
    let hit = |a: f64, b: f64| a < hi && b > lo;
    let f_hit = finds.iter().any(|f| hit(f.lo as f64, f.hi as f64));
    let f_false = finds.iter().filter(|f| !hit(f.lo as f64, f.hi as f64)).count();
    let regs = find_regions(&first, FS, 64, 8.0);
    let r_hit = regs.iter().any(|r| hit(bin_of(r.lo_hz), bin_of(r.hi_hz)));
    let r_false = regs.iter().filter(|r| !hit(bin_of(r.lo_hz), bin_of(r.hi_hz))).count();
    (f_hit, r_hit, f_false, r_false)
}

/// Three tries at once (one thread each): does each detector find it in
/// all three, and their false finds.
fn three(bw: f64, snr: f64, seconds: f64, with_sig: bool) -> ([bool; 2], [usize; 2]) {
    let r: Vec<_> = std::thread::scope(|sc| {
        let h: Vec<_> = (0..3u64)
            .map(|t| sc.spawn(move || trial(1000 * t + (snr * 10.0 + 1000.0) as u64, bw, snr, seconds, with_sig)))
            .collect();
        h.into_iter().map(|h| h.join().expect("try")).collect()
    });
    let ok = [r.iter().all(|t| t.0), r.iter().all(|t| t.1)];
    let fa = [r.iter().map(|t| t.2).sum(), r.iter().map(|t| t.3).sum()];
    (ok, fa)
}

fn sweep(seconds: f64) {
    println!("signal width | faint detector, {seconds} s | identifier find_regions, 2 s | gain");
    let mut false_f = 0;
    let mut tries = 0;
    for bw in [2e3, 12.5e3, 200e3] {
        // the weakest SNR (1 dB steps) found in 3 of 3 tries, by bisection
        let mut best = [0.0f64; 2];
        for (k, b) in best.iter_mut().enumerate() {
            let (mut lo, mut hi) = (-36.0f64, 24.0f64); // lo misses, hi finds
            while hi - lo > 1.0 {
                let mid = ((lo + hi) / 2.0).round();
                let (ok, fa) = three(bw, mid, if k == 0 { seconds } else { 2.0 }, true);
                false_f += fa[0];
                tries += 3;
                if ok[k] {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            *b = hi;
        }
        println!(
            "{:>8.1} kHz | {:+.0} dB | {:+.0} dB | {:.0} dB",
            bw / 1e3,
            best[0],
            best[1],
            best[1] - best[0]
        );
    }
    let (_, fa) = three(12.5e3, 0.0, seconds, false);
    println!("noise only, 3 tries: faint false finds {}, find_regions false finds {}", fa[0], fa[1]);
    println!("faint false finds beside the signal in {tries} tries: {false_f}");
}

fn read_file(path: &str, fmt: &str, max: usize) -> Vec<Complex32> {
    let raw = std::fs::read(path).expect("read the file");
    let mut out = Vec::new();
    match fmt {
        "cs8" => raw.chunks_exact(2).take(max).for_each(|c| {
            out.push(Complex32::new(c[0] as i8 as f32 / 128.0, c[1] as i8 as f32 / 128.0))
        }),
        "cu8" => raw.chunks_exact(2).take(max).for_each(|c| {
            out.push(Complex32::new((c[0] as f32 - 127.5) / 128.0, (c[1] as f32 - 127.5) / 128.0))
        }),
        "cs16" => raw.chunks_exact(4).take(max).for_each(|c| {
            let i = i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0;
            let q = i16::from_le_bytes([c[2], c[3]]) as f32 / 32768.0;
            out.push(Complex32::new(i, q))
        }),
        _ => raw.chunks_exact(8).take(max).for_each(|c| {
            let i = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            let q = f32::from_le_bytes([c[4], c[5], c[6], c[7]]);
            out.push(Complex32::new(i, q))
        }),
    }
    out
}

fn file(path: &str, rate: f64, fmt: &str, seconds: f64) {
    let x = read_file(path, fmt, (seconds * rate) as usize);
    // the DC offset of the radio (as the engine removes it)
    let n = x.len() as f32;
    let dc = x.iter().fold(Complex32::default(), |a, &v| a + v) / n;
    let x: Vec<Complex32> = x.iter().map(|&v| v - dc).collect();
    println!("{} samples, {:.1} s at {} MS/s", x.len(), x.len() as f64 / rate, rate / 1e6);
    let mut spec = Spectrum::new(FFT, rate, 10.0);
    let mut det = FaintDetector::new(FFT, 1e9);
    for c in x.chunks(24_000) {
        spec.push(c);
        if spec.take().is_some() {
            let (p, b) = spec.frame_power();
            det.add(p, b);
        }
    }
    let bin = rate / FFT as f64;
    let hz = |b: usize| (b as f64 - (FFT / 2) as f64) * bin;
    let finds = det.detect(&FaintParams::default());
    let spurs = finds.iter().filter(|f| f.spur).count();
    println!(
        "faint detector ({:.0} blocks): {} signals, {} of them faint, {} radio spurs (not listed)",
        det.blocks(),
        finds.len() - spurs,
        finds.iter().filter(|f| !f.spur && f.is_faint()).count(),
        spurs
    );
    let mut sorted = finds.clone();
    sorted.retain(|f| !f.spur);
    sorted.sort_by_key(|f| f.lo);
    for f in &sorted {
        println!(
            "  {:+9.1} kHz  {:7.1} kHz wide  {:+6.1} dB in its width  {:6.1} sigma{}",
            (hz(f.lo) + hz(f.hi)) / 2e3,
            f.bins() as f64 * bin / 1e3,
            f.snr_db,
            f.sigma,
            if f.is_faint() { "  faint" } else { "" }
        );
    }
    let cap = ((2.0 * rate) as usize).min(x.len());
    let regs = find_regions(&x[..cap], rate, 64, 8.0);
    println!("find_regions (first 2 s, 8 dB): {} signals", regs.len());
    let mut regs = regs;
    regs.sort_by(|a, b| a.lo_hz.total_cmp(&b.lo_hz));
    for r in &regs {
        println!("  {:+9.1} kHz  {:7.1} kHz wide", r.centre_hz / 1e3, r.bw_hz / 1e3);
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(String::as_str) {
        Some("file") => file(
            &a[2],
            a[3].parse().expect("rate"),
            &a[4],
            a.get(5).and_then(|s| s.parse().ok()).unwrap_or(30.0),
        ),
        _ => sweep(a.get(2).and_then(|s| s.parse().ok()).unwrap_or(10.0)),
    }
}
