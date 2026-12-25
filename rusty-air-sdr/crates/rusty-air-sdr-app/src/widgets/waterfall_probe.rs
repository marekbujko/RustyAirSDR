// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A weak steady carrier through the whole display path across two gain
//! steps (the probe of an outside review, run on the real code): the
//! engine's spectrum (Welch frames averaged with weight 0.5), the
//! automatic levels, the reduction of the bins to the screen's columns
//! and the colour index of each column.
//!
//! 2.4 MS/s at 30 rows a second, complex Gaussian noise and a bin-centred
//! carrier at +300 kHz, 3 dB over the mean noise of a bin at FFT 2048.
//! The gain goes up 20 dB at row 100 and down again at row 122 (signal and
//! noise together: the SNR stays). `cargo test -p rusty-air-sdr-app
//! waterfall_probe -- --nocapture` prints the table.

use super::auto_levels::{AutoLevels, auto_ranges};
use super::band_edges::{BandEdges, WHOLE, floor_and_peak, part_bins};
use super::waterfall::reduce_max;
use super::waterfall_look::WfLook;
use crate::colormap::level;
use rusty_air_sdr_core::Complex32;
use rusty_air_sdr_dsp::spectrum::{Spectrum, WINDOW_ENBW_BINS};

const RATE: f64 = 2.4e6;
const FPS: f32 = 30.0;
const ROWS: usize = 150;
const UP: usize = 100;
const DOWN: usize = 122;
const STEADY: std::ops::Range<usize> = 30..100;
const AFTER: std::ops::Range<usize> = 100..145;

/// How the colours are chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// One range for the view, smoothed 0.2 a frame (what it was at first).
    WholeOld,
    /// One range for the view, held (`AutoLevels`).
    WholeHeld,
    /// Each row from its own floor.
    PerRow,
}

#[derive(Debug)]
struct Score {
    /// Share of the noise columns with a colour index over 0 (steady rows).
    lit: f32,
    /// Steady rows where the carrier's index is over the 99th percentile of the noise's.
    over: usize,
    /// Rows after the steps where the carrier is lost: nearly black (index
    /// under 16 of 255) or less than 10 indices over the noise's median.
    lost: usize,
    /// Rows before the step that are black while the gain is up (coloured again).
    old_black: usize,
}

struct Rng(u64);
impl Rng {
    fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f64 {
        (-2.0 * self.uniform().ln()).sqrt() * (std::f64::consts::TAU * self.uniform()).cos()
    }
}

/// The rows of the engine (dBFS, every bin) for FFT `n`.
fn rows(n: usize) -> Vec<Vec<f32>> {
    let mut spec = Spectrum::new(n, RATE, FPS);
    spec.set_averaging(0.5);
    let sigma2 = 1e-6f64; // noise power of a sample
    // 3 dB over the noise of a bin at FFT 2048 (its noise is sigma2 * ENBW / N)
    let amp = (2.0 * sigma2 * WINDOW_ENBW_BINS / 2048.0).sqrt();
    let w = std::f64::consts::TAU * 300e3 / RATE;
    let mut rng = Rng(0x5eed);
    let per_row = (RATE / f64::from(FPS)) as usize;
    let mut t = 0u64;
    let mut out = Vec::new();
    while out.len() < ROWS {
        let g = if (UP..DOWN).contains(&out.len()) { 10.0 } else { 1.0 }; // 20 dB in power
        let block: Vec<Complex32> = (0..per_row)
            .map(|_| {
                let ph = w * t as f64;
                t += 1;
                let s = (sigma2 / 2.0).sqrt();
                let re = amp * ph.cos() + s * rng.gauss();
                let im = amp * ph.sin() + s * rng.gauss();
                Complex32::new((g * re) as f32, (g * im) as f32)
            })
            .collect();
        spec.push(&block);
        while let Some(r) = spec.take() {
            out.push(r);
        }
    }
    out.truncate(ROWS);
    out
}

fn index(v: f32, (lo, hi): (f32, f32)) -> u8 {
    (level(v, lo, hi) * 255.0 + 0.5) as u8
}

fn score(rows: &[Vec<f32>], cols: usize, way: Way) -> Score {
    let n = rows[0].len();
    let look = WfLook { per_row: way == Way::PerRow, ..WfLook::default() };
    let carrier = (n / 2 + n / 8) * cols / n;
    let noise = |c: usize| c.abs_diff(carrier) > 2;
    let mut range = None;
    let (mut held, mut edges) = (AutoLevels::default(), BandEdges::default());
    let (mut lit, mut cells, mut over, mut lost) = (0usize, 0usize, 0usize, 0usize);
    let mut shown = Vec::new();
    let mut levels_at = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let inner = edges.update(row, WHOLE, RATE, 0.0, 1);
        let (f, pk) = floor_and_peak(row, WHOLE, inner).unwrap();
        let (_, w) = auto_ranges(f, pk, &look);
        let w = match way {
            Way::WholeOld => {
                let v = range.map_or(w, |(a, b): (f32, f32)| (a + (w.0 - a) * 0.2, b + (w.1 - b) * 0.2));
                range = Some(v);
                v
            }
            _ => {
                held.update(f, pk, 1);
                let (f, pk) = held.shown().unwrap();
                auto_ranges(f, pk, &look).1
            }
        };
        let r = reduce_max(row, cols);
        let lv = look.levels(true, w).for_row(&r[part_bins(cols, WHOLE, inner)]);
        let idx: Vec<u8> = r.iter().map(|&v| index(v, lv)).collect();
        if STEADY.contains(&i) {
            let mut nz: Vec<u8> = (0..cols).filter(|&c| noise(c)).map(|c| idx[c]).collect();
            cells += nz.len();
            lit += nz.iter().filter(|&&v| v > 0).count();
            let k = nz.len() * 99 / 100;
            let (_, p99, _) = nz.select_nth_unstable(k);
            over += usize::from(idx[carrier] > *p99);
        }
        if std::env::var("PROBE_TRACE").is_ok() && cols == 1024 && n == 2048 && (95..135).contains(&i) {
            println!("{way:?} row {i} floor {f:.1} range {:.1}..{:.1} carrier {:.1} idx {} noise idx {}", lv.0, lv.1, r[carrier], idx[carrier], idx[10]);
        }
        if AFTER.contains(&i) {
            let mut nz: Vec<u8> = (0..cols).filter(|&c| noise(c)).map(|c| idx[c]).collect();
            let k = nz.len() / 2;
            let med = *nz.select_nth_unstable(k).1;
            lost += usize::from(idx[carrier] < 16 || idx[carrier] < med.saturating_add(10));
        }
        shown.push(r);
        levels_at.push(lv);
    }
    // the picture while the gain is up: a whole-view range colours all
    // the rows again with the newest range; per row keeps each row's own
    let now = levels_at[DOWN - 1];
    let old_black = STEADY
        .filter(|&i| {
            let lv = if way == Way::PerRow { levels_at[i] } else { now };
            let r = &shown[i];
            let mut v: Vec<u8> = r.iter().map(|&x| index(x, lv)).collect();
            let k = v.len() / 2;
            *v.select_nth_unstable(k).1 == 0 && index(r[carrier], lv) == 0
        })
        .count();
    Score { lit: lit as f32 / cells.max(1) as f32, over, lost, old_black }
}

#[test]
fn weak_carrier_across_gain_steps() {
    let mut lines = Vec::new();
    for n in [2048usize, 8192] {
        let rows = rows(n);
        for cols in [1024usize, 256] {
            for way in [Way::WholeOld, Way::WholeHeld, Way::PerRow] {
                let s = score(&rows, cols, way);
                lines.push(format!("FFT {n:5} / {cols:4} cols  {way:9?}  lit {:5.1} %  over p99 {:2}/70  lost after steps {:2}/45  old rows black {:2}/70", s.lit * 100.0, s.over, s.lost, s.old_black));
                if way == Way::PerRow {
                    // the carrier is never lost, the history keeps its colours
                    assert_eq!(s.lost, 0, "{n}/{cols}: {s:?}");
                    assert_eq!(s.old_black, 0, "{n}/{cols}: {s:?}");
                    // the carrier stands out of the noise in nearly every steady row
                    assert!(s.over >= 60, "{n}/{cols}: {s:?}");
                }
                if way == Way::WholeHeld {
                    assert!(s.lost <= 2, "{n}/{cols}: {s:?}");
                }
            }
        }
    }
    println!("{}", lines.join("\n"));
}
