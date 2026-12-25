// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The noise floor at the seven rates of an Airspy HF+: noise with the
//! levels that were measured on the radio, in frames with the statistics
//! of the engine's. `cargo test -p rusty-air-sdr-app band_edges -- --nocapture`
//! prints the table.

use super::*;
use crate::widgets::auto_levels::AutoLevels;
use crate::widgets::auto_levels_probe::{FPS, Frames};
use crate::widgets::waterfall::reduce_max;

/// Rate (kHz) and the median level (dBFS) of each fortieth of the band, at
/// 230 MHz; the last at 9.6 MHz.
const MEASURED: [(usize, [i16; 40]); 8] = [
    (912, [-127, -127, -125, -88, -80, -79, -79, -79, -79, -79, -80, -80, -80, -80, -80, -80, -80, -80, -79, -79, -79, -79, -79, -79, -79, -79, -79, -79, -79, -78, -78, -78, -78, -78, -78, -78, -81, -105, -127, -127]),
    (768, [-126, -113, -86, -78, -78, -78, -78, -78, -79, -79, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -77, -77, -77, -77, -77, -79, -95, -126]),
    (650, [-129, -111, -91, -82, -80, -80, -79, -79, -79, -79, -79, -79, -79, -79, -79, -79, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -78, -77, -77, -77, -78, -80, -87, -108, -129]),
    (456, [-99, -89, -84, -83, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -81, -82, -87, -97]),
    (384, [-122, -105, -94, -87, -84, -83, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -82, -81, -82, -82, -81, -81, -81, -81, -81, -81, -81, -82, -83, -86, -93, -104, -120]),
    (228, [-95, -92, -89, -87, -86, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -85, -84, -84, -85, -84, -84, -84, -84, -85, -85, -86, -88, -91, -94]),
    (192, [-111, -105, -99, -96, -93, -90, -89, -88, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -87, -88, -89, -90, -92, -95, -99, -104, -111]),
    (192, [-106, -100, -95, -91, -88, -86, -85, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -83, -84, -86, -88, -91, -95, -101, -106]),
];

/// The levels of `n` bins, between the measured ones on straight lines, with
/// a wave of `ripple` dB up and down.
fn shape(measured: &[i16; 40], n: usize, ripple: f32) -> Vec<f32> {
    (0..n)
        .map(|i| {
            let x = (i as f32 + 0.5) / n as f32;
            let at = x * 40.0 - 0.5;
            let a = (at.floor().max(0.0) as usize).min(38);
            let (lo, hi) = (f32::from(measured[a]), f32::from(measured[a + 1]));
            lo + (hi - lo) * (at - a as f32) + ripple * (x * 31.0).sin()
        })
        .collect()
}

/// Blocks of `n` samples in a frame at `khz`.
fn blocks(khz: usize, n: usize) -> usize {
    (khz * 1000 / FPS / n).max(1)
}

#[test]
fn the_floor_is_the_inner_noise_at_every_rate() {
    let mut bad = Vec::new();
    for (khz, measured) in &MEASURED {
        for (n, ripple) in [(2048, 0.0), (2048, 1.5), (8192, 1.0)] {
            let mut fr = Frames::new(shape(measured, n, ripple), blocks(*khz, n));
            fr.tone = Some((n * 6 / 10, -45.0));
            let (mut edges, mut levels) = (BandEdges::default(), AutoLevels::default());
            let (mut was, mut err, mut step) = ([0.0f32; 2], [[0.0f32; 2]; 2], 0.0f32);
            let (mut moved, mut parts, mut held) = (0, 0, None);
            let most = |e: &mut f32, d: f32| *e = if d.abs() > e.abs() { d } else { *e };
            for i in 0..FPS * 11 {
                let v = fr.next(0.0);
                let part = edges.update(&v, WHOLE, *khz as f64 * 1e3, 0.0, 1);
                let (f, pk) = floor_and_peak(&v, WHOLE, part).unwrap();
                levels.update(f, pk, 1);
                // the first second: the average of the frames settles
                if i < FPS {
                    (was, held) = ([f; 2], Some((levels.shown(), part)));
                    continue;
                }
                let row = reduce_max(&v, 540);
                for (k, (db, share)) in [(&v, TRACE_SHARE), (&row, ROW_SHARE)].into_iter().enumerate() {
                    // the middle half of the band is even
                    let want = floor_of(&db[db.len() / 4..db.len() * 3 / 4], share).unwrap();
                    most(&mut err[0][k], floor_of(db, share).unwrap() - want);
                    most(&mut err[1][k], floor_of(&db[part_bins(db.len(), WHOLE, part)], share).unwrap() - want);
                }
                step = step.max((f - was[0]).abs());
                was[0] = f;
                let now = Some((levels.shown(), part));
                moved += usize::from(held.map(|h| h.0) != now.map(|h| h.0));
                parts += usize::from(held.map(|h| h.1) != now.map(|h| h.1));
                held = now;
            }
            let part = held.unwrap().1;
            println!(
                "{khz} kHz, {n:4} bins, ripple {ripple}: all bins {:+5.1} / {:+5.1} dB, now {:+4.1} / {:+4.1} dB (trace / rows); step {step:.1} dB, scale moved {moved}, edges {parts} times; edges {:4.1} % {:4.1} %",
                err[0][0], err[0][1], err[1][0], err[1][1], part.0 * 100.0, 100.0 - part.1 * 100.0
            );
            if err[1].iter().any(|e| e.abs() > 1.0) || moved > 0 {
                bad.push(format!("{khz}/{n}/{ripple}: {:?}, moved {moved}", err[1]));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Edges, moves of the edges after the first second, and the worst errors of
/// the floor (trace, rows) of four seconds of `shape`; `rate` in kHz.
fn follow(e: &mut BandEdges, shape: Vec<f32>, khz: usize) -> ((f64, f64), usize, [f32; 2]) {
    let n = shape.len();
    let mut fr = Frames::new(shape, blocks(khz, n));
    let (mut held, mut moves, mut err) = (WHOLE, 0, [0.0f32; 2]);
    for i in 0..FPS * 5 {
        let v = fr.next(0.0);
        let part = e.update(&v, WHOLE, khz as f64 * 1e3, 0.0, 1);
        moves += usize::from(i > FPS && part != held);
        held = part;
        let row = reduce_max(&v, 540);
        for (e, (db, share)) in err.iter_mut().zip([(&v, TRACE_SHARE), (&row, ROW_SHARE)]) {
            let of = |part| floor_of(&db[part_bins(db.len(), WHOLE, part)], share).unwrap();
            if i > FPS {
                *e = e.max((of(part) - of((0.3, 0.7))).abs());
            }
        }
    }
    (held, moves, err)
}

/// Bins `at` (a part of the band) at `db`, falling 6 dB for each hundredth of the band beside it.
fn station(shape: &mut [f32], at: std::ops::Range<f32>, db: f32) {
    let n = shape.len() as f32;
    for (i, v) in shape.iter_mut().enumerate() {
        let x = i as f32 / n;
        let beside = (at.start - x).max(x - at.end).max(0.0);
        *v = v.max(db - 600.0 * beside);
    }
}

#[test]
fn a_station_on_a_slope_does_not_hide_the_edge() {
    let mut bad = Vec::new();
    for (khz, measured) in &MEASURED[2..] {
        for at in [0.0, 0.03, 0.06, 0.10, 0.14] {
            for db in [-80.0, -70.0, -40.0] {
                let quiet = shape(measured, 2048, 0.0);
                let mut s = quiet.clone();
                station(&mut s, at..at + 0.03, db);
                // it comes on a band that is known, or is there at the start
                for known in [true, false] {
                    let mut e = BandEdges::default();
                    if known {
                        follow(&mut e, quiet.clone(), *khz);
                    } else if at < 0.05 {
                        continue; // it hides the deep part: nothing is known of the edge
                    }
                    let (part, moves, err) = follow(&mut e, s.clone(), *khz);
                    // (there at the start, it can leave the edge in doubt: then all the bins count, and the floor is a little low)
                    if moves > 1 || err[0] > 1.0 || err[1] > if known { 1.5 } else { 2.0 } {
                        bad.push(format!("{khz} kHz, station at {at}, {db} dB, {known}: {part:?}, {moves} moves, {err:?}"));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_station_that_fills_the_band_is_not_an_edge_and_keeps_the_edges() {
    // a broadcast FM station: over the noise it falls to both sides
    let bell = |s: &mut [f32]| {
        let n = s.len() as f32;
        for (i, v) in s.iter_mut().enumerate() {
            let x = (i as f32 / n - 0.5) / 0.2;
            *v = v.max(-45.0 - 10.0 * x * x);
        }
    };
    let mut flat = vec![-85.0; 2048];
    bell(&mut flat);
    assert_eq!(follow(&mut BandEdges::default(), flat, 228).0, WHOLE);
    for k in [5, 6] {
        let (khz, measured) = &MEASURED[k];
        let mut e = BandEdges::default();
        let mut s = shape(measured, 2048, 0.0);
        let quiet = follow(&mut e, s.clone(), *khz).0;
        bell(&mut s);
        let (part, moves, _) = follow(&mut e, s, *khz);
        assert_eq!((part, moves), (quiet, 0), "{khz} kHz");
    }
}

#[test]
fn an_edge_at_a_limit_does_not_come_and_go() {
    let mut bad = Vec::new();
    // flat and falling edges about the least depth and the most width
    let mut cases = Vec::new();
    for d in 0..8 {
        let d = d as f32;
        for (share, slope, deep) in [(0.10, 0.10, 6.0 + d), (0.08, 0.002, 22.0 + d), (0.13, 0.002, 36.0 + d), (0.21 + d * 0.01, 0.23, 30.0), (0.10 + d * 0.003, 0.002, 30.0), (0.14 + d * 0.003, 0.01, 45.0)] {
            cases.push((share, slope, deep));
        }
    }
    for (share, slope, deep) in cases {
        let (part, moves, _) = follow(&mut BandEdges::default(), crate::widgets::auto_levels_probe::band(2048, share, slope, deep), 192);
        if moves > 2 {
            bad.push(format!("{share} {slope} {deep}: {part:?} {moves} moves"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// With the attenuator on, or with no antenna, the noise is lower and the bottom of the filter, the rounding of the
/// samples, stays.
#[test]
fn the_edges_at_912_khz_are_found_with_less_noise() {
    let mut bad = Vec::new();
    for less in [0.0f32, 6.0, 12.0, 16.0, 18.0, 20.0, 22.0] {
        for n in [2048, 4096, 8192] {
            let s: Vec<f32> = shape(&MEASURED[0].1, n, 0.0).into_iter().map(|v| (v - less).max(-127.0)).collect();
            let (part, _, err) = follow(&mut BandEdges::default(), s, 912);
            if err[1] > 1.5 {
                bad.push(format!("{less} dB less, {n} bins: {part:?} {err:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
