// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! How much the automatic scale moves on a radio with deep filter edges:
//! ten seconds of steady noise and signals through the levels as they were
//! and as they are.
//!
//! The frames have the statistics of the engine's: complex Gaussian noise
//! in each bin, the mean of the blocks of a frame (Welch), averaged over
//! the frames with weight 0.5. `cargo test -p rusty-air-sdr-app
//! auto_levels_probe -- --nocapture` prints the table.

use super::auto_levels::{AutoLevels, FLOOR_STEP_DB, auto_ranges};
use super::band_edges::{BandEdges, ROW_SHARE, TRACE_SHARE, WHOLE, floor_and_peak, floor_of, part_bins};
use super::waterfall::reduce_max;
use super::waterfall_look::WfLook;

pub const FPS: usize = 30;
const SECONDS: usize = 11;
/// Mean noise of a bin of the synthetic band, dB.
pub const NOISE: f32 = -100.0;

pub struct Rng(pub u64);
impl Rng {
    fn uniform(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    }
    /// The power of a complex Gaussian of mean 1.
    fn power(&mut self) -> f32 {
        -self.uniform().ln()
    }
}

/// Frames of a band with the levels `shape` (dB, a bin each).
pub struct Frames {
    pub shape: Vec<f32>,
    /// Blocks a frame.
    pub blocks: usize,
    /// A carrier: its bin and level, dB.
    pub tone: Option<(usize, f32)>,
    avg: Vec<f32>,
    rng: Rng,
}

impl Frames {
    pub fn new(shape: Vec<f32>, blocks: usize) -> Frames {
        Frames { avg: Vec::new(), shape, blocks, tone: None, rng: Rng(0x5eed) }
    }

    /// The next frame, `gain` dB up.
    pub fn next(&mut self, gain: f32) -> Vec<f32> {
        let first = self.avg.is_empty();
        self.avg.resize(self.shape.len(), 0.0);
        for (i, (a, s)) in self.avg.iter_mut().zip(&self.shape).enumerate() {
            let tone = self.tone.filter(|t| t.0 == i).map_or(0.0, |t| 10f32.powf(t.1 / 10.0));
            let p = tone + (0..self.blocks).map(|_| self.rng.power()).sum::<f32>() / self.blocks as f32 * 10f32.powf((s + gain) / 10.0);
            *a = if first { p } else { 0.5 * (*a + p) };
        }
        self.avg.iter().map(|p| 10.0 * p.log10()).collect()
    }
}

/// Noise with a filter edge of `share` of the band on each side, `deep` dB
/// down, that slopes over `slope` of the band.
pub fn band(n: usize, share: f32, slope: f32, deep: f32) -> Vec<f32> {
    (0..n)
        .map(|i| {
            let x = (i.min(n - 1 - i) as f32 + 0.5) / n as f32;
            NOISE - deep * ((share - x) / slope.max(1e-6)).clamp(0.0, 1.0)
        })
        .collect()
}

/// How a line of the scale moved.
#[derive(Default)]
struct Moves {
    last: Option<f32>,
    lo: f32,
    hi: f32,
    /// Frames with a move of more than 0.1 dB, and of 1 dB or more.
    moved: usize,
    jumped: usize,
}

impl Moves {
    fn add(&mut self, v: f32) {
        let Some(last) = self.last.replace(v) else {
            (self.lo, self.hi) = (v, v);
            return;
        };
        (self.lo, self.hi) = (self.lo.min(v), self.hi.max(v));
        self.moved += usize::from((v - last).abs() > 0.1);
        self.jumped += usize::from((v - last).abs() >= 1.0);
    }

    fn text(&self) -> String {
        let s = (SECONDS - 1) as f32;
        format!("{:5.1} moves/s {:4.1} jumps/s {:5.1} dB span", self.moved as f32 / s, self.jumped as f32 / s, self.hi - self.lo)
    }
}

/// The scale of the program before this file: the 20 % of all the bins,
/// smoothed, and a move of the bottom of 3 dB taken at once.
fn old_scale(old: &mut Option<(f32, f32)>, new: (f32, f32)) -> (f32, f32) {
    let v = match *old {
        Some((a, _)) if (new.0 - a).abs() >= FLOOR_STEP_DB => new,
        Some((a, b)) => (a + (new.0 - a) * 0.2, b + (new.1 - b) * 0.2),
        None => new,
    };
    *old = Some(v);
    v
}

#[test]
fn the_scale_stands_still_on_steady_signals() {
    let mut out = Vec::new();
    // bins, blocks a frame, edge, its slope, depth: 912 and 192 kHz
    let cases = [
        ("edges 8 %, -45 dB", 4096, 7, 0.08, 0.002, 45.0),
        ("edges 10 %, -45 dB", 4096, 1, 0.10, 0.004, 45.0),
        ("slope 4..10 %, -45 dB", 4096, 1, 0.10, 0.06, 45.0),
        ("slope 9..13 %, -45 dB", 8192, 1, 0.13, 0.04, 45.0),
        ("no edges", 4096, 3, 0.0, 0.0, 0.0),
    ];
    for (name, n, blocks, share, slope, deep) in cases {
        let look = WfLook::default();
        // what the floor would be without the edges
        let mut flat = Frames::new(vec![NOISE; n], blocks);
        let flat = (0..10).map(|_| flat.next(0.0)).last().unwrap();
        let (want, want_row) = (floor_of(&flat, TRACE_SHARE).unwrap(), floor_of(&reduce_max(&flat, 1024), ROW_SHARE).unwrap());
        let mut fr = Frames::new(band(n, share, slope, deep), blocks);
        let carrier = n / 2 + n / 9;
        let (mut old, mut edges, mut levels) = (None, BandEdges::default(), AutoLevels::default());
        let mut m: [Moves; 4] = Default::default();
        let mut err = [0.0f32; 4];
        let mut inner = Moves::default();
        for i in 0..FPS * SECONDS {
            // an FM signal whose peak wanders 5 dB, and one click in the noise
            let t = i as f32 / FPS as f32;
            fr.tone = Some((carrier, NOISE + 45.0 + 2.5 * (t * 0.7).sin() + 1.0 * (t * 9.0).sin()));
            let v = fr.next(if i == 150 { 9.0 } else { 0.0 });
            let (f0, pk) = floor_and_peak(&v, WHOLE, WHOLE).unwrap();
            let s0 = old_scale(&mut old, auto_ranges(f0, pk, &look).0);
            let part = edges.update(&v, WHOLE, 1e6, 0.0, 1);
            let (f1, pk) = floor_and_peak(&v, WHOLE, part).unwrap();
            levels.update(f1, pk, 1);
            let (f, p) = levels.shown().unwrap();
            let s1 = auto_ranges(f, p, &look).0;
            // the first second: the average of the frames settles
            if i < FPS {
                continue;
            }
            for (m, v) in m.iter_mut().zip([s0.0, s0.1, s1.0, s1.1]) {
                m.add(v);
            }
            inner.add((part.1 - part.0) as f32 * 100.0);
            let row = reduce_max(&v, 1024);
            let r0 = floor_of(&row, ROW_SHARE).unwrap();
            let r1 = floor_of(&row[part_bins(row.len(), WHOLE, part)], ROW_SHARE).unwrap();
            if !(150..165).contains(&i) {
                for (e, d) in err.iter_mut().zip([f0 - want, r0 - want_row, f1 - want, r1 - want_row]) {
                    *e = if d.abs() > e.abs() { d } else { *e };
                }
            }
        }
        out.push(format!("{name}\n  before  bottom {}  top {}  floor error: trace {:+.1} dB, rows {:+.1} dB", m[0].text(), m[1].text(), err[0], err[1]));
        out.push(format!("  after   bottom {}  top {}  floor error: trace {:+.1} dB, rows {:+.1} dB; edges {:.1} %", m[2].text(), m[3].text(), err[2], err[3], 100.0 - inner.lo));
        println!("{}", out[out.len() - 2..].join("\n"));
        assert_eq!((m[2].jumped, m[3].jumped), (0, 0), "{name}");
        assert!(m[2].hi - m[2].lo < 0.1 && m[3].hi - m[3].lo < 0.1, "{name}: the scale moved");
        assert!(err[2].abs() < 1.5 && err[3].abs() < 1.5, "{name}: {err:?}");
        assert_eq!(inner.jumped, 0, "{name}: the edges flicker");
    }
}

#[test]
fn a_click_of_any_strength_moves_nothing() {
    for (n, blocks) in [(256, 20), (1024, 1), (4096, 1), (4096, 7)] {
        let mut fr = Frames::new(band(n, 0.08, 0.004, 45.0), blocks);
        fr.tone = Some((n / 3, NOISE + 40.0));
        let (mut edges, mut levels) = (BandEdges::default(), AutoLevels::default());
        let mut held = None;
        for i in 0..60 * 30 {
            // one frame in 60 has a click, from 3 to 32 dB over the noise
            let click = if i % 60 == 59 { 3.0 + (i / 60) as f32 } else { 0.0 };
            let v = fr.next(click);
            let part = edges.update(&v, WHOLE, 1e6, 0.0, 1);
            let (f, pk) = floor_and_peak(&v, WHOLE, part).unwrap();
            levels.update(f, pk, 1);
            if i > 30 {
                let now = levels.shown().unwrap();
                let was = *held.get_or_insert(now);
                // the noise of a small FFT wanders by itself
                let some = if n < 1024 { 1.2 } else { 0.3 };
                assert!((now.0 - was.0).abs() < some && (now.1 - was.1).abs() < 0.3, "{n}/{blocks}, frame {i}: {was:?} -> {now:?}");
            }
        }
    }
}
