// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What an Airspy HF+ gave at 912 kS/s, with the edges that the radio tells
//! and with those that are looked for (a recording of the same).

use super::*;
use crate::widgets::auto_levels::AutoLevels;
use crate::widgets::auto_levels_probe::{FPS, Frames};
use crate::widgets::waterfall::reduce_max;
use rusty_air_sdr_sdr::airspyhf::band::USABLE;

const RATE: f64 = 912e3;
const N: usize = 2048;
/// The band that the app shows is this far above the radio's (tune beside).
const SHIFT: f64 = 30e3;

/// 5870 kHz, 30 kHz beside: dBFS in a bin of 2048, over the part 0..0.9671.
const HF_5870: [i16; 128] = [
    -127, -127, -127, -127, -127, -126, -122, -116, -112, -109, -108, -108, -108, -107, -107, -107,
    -107, -107, -107, -107, -106, -106, -106, -105, -105, -105, -105, -106, -106, -106, -106, -106,
    -106, -107, -107, -106, -106, -106, -107, -106, -106, -106, -106, -105, -106, -106, -105, -105,
    -105, -105, -105, -104, -105, -105, -105, -105, -105, -105, -104, -97, -84, -104, -104, -104,
    -88, -84, -78, -101, -104, -104, -104, -104, -103, -104, -103, -104, -102, -102, -102, -102,
    -102, -103, -103, -103, -101, -100, -103, -103, -103, -96, -101, -101, -97, -100, -103, -92,
    -91, -101, -103, -88, -89, -102, -103, -98, -102, -102, -103, -104, -104, -103, -103, -103,
    -104, -105, -105, -106, -108, -112, -118, -125, -127, -127, -127, -127, -127, -127, -127, -127,
];
/// 6100 kHz, the same.
const HF_6100: [i16; 128] = [
    -127, -127, -127, -127, -127, -126, -120, -114, -110, -107, -106, -106, -106, -105, -105, -105,
    -105, -105, -105, -105, -105, -105, -105, -105, -104, -104, -85, -82, -104, -104, -104, -90,
    -83, -88, -103, -104, -105, -104, -104, -104, -104, -104, -103, -101, -103, -102, -103, -102,
    -103, -102, -103, -99, -102, -101, -103, -96, -95, -101, -98, -98, -102, -102, -90, -100,
    -102, -102, -85, -93, -104, -102, -102, -102, -101, -104, -104, -103, -104, -104, -104, -104,
    -104, -105, -105, -105, -105, -105, -105, -105, -104, -105, -104, -104, -104, -104, -104, -104,
    -103, -103, -103, -102, -102, -102, -102, -103, -102, -102, -102, -102, -101, -102, -101, -101,
    -101, -103, -103, -103, -106, -109, -116, -123, -127, -127, -127, -127, -127, -127, -127, -127,
];
/// 100 MHz with 12 dB of attenuation, all of the band: dBFS in 1 Hz.
const VHF_12: [i16; 128] = [
    -157, -157, -157, -157, -156, -156, -156, -156, -156, -156, -153, -149, -145, -144, -143, -143,
    -143, -142, -141, -142, -142, -141, -141, -141, -139, -138, -136, -136, -137, -138, -140, -141,
    -142, -142, -142, -142, -142, -142, -142, -142, -143, -142, -143, -142, -142, -142, -142, -141,
    -140, -139, -137, -134, -132, -130, -129, -130, -132, -134, -136, -138, -139, -140, -140, -140,
    -140, -140, -140, -139, -139, -139, -138, -137, -137, -137, -136, -136, -136, -136, -135, -134,
    -133, -132, -133, -134, -135, -137, -137, -138, -138, -138, -139, -139, -139, -139, -139, -139,
    -139, -136, -139, -139, -138, -138, -136, -137, -136, -133, -131, -129, -128, -128, -129, -131,
    -134, -136, -137, -139, -140, -144, -150, -154, -156, -156, -156, -156, -156, -157, -157, -156,
];

/// A measured row: its levels in the bins of the part `valid`, and that part.
struct Row {
    name: &'static str,
    shape: Vec<f32>,
    valid: (f64, f64),
    told: (f64, f64),
}

fn rows() -> Vec<Row> {
    let (_, lo, hi) = USABLE[0];
    let bin = 10.0 * (RATE as f32 / N as f32).log10();
    let top = 1.0 - SHIFT / RATE;
    let shifted = (lo - SHIFT / RATE, (hi - SHIFT / RATE).min(top));
    [("5870", &HF_5870, 0.0, (0.0, top), shifted), ("6100", &HF_6100, 0.0, (0.0, top), shifted), ("100 MHz", &VHF_12, bin, WHOLE, (lo, hi))]
        .into_iter()
        .map(|(name, levels, add, valid, told)| {
            let end = (valid.1 * N as f64) as usize;
            // the end without signal holds next to nothing
            let shape = (0..N).map(|i| if i < end { f32::from(levels[(i * 128 / end).min(127)]) + add } else { -127.0 }).collect();
            Row { name, shape, valid, told }
        })
        .collect()
}

/// What ten seconds of frames give, after the first second.
#[derive(Debug)]
struct Seen {
    /// Moves of an edge.
    moves: usize,
    /// How far the floors (trace, row of the waterfall) are from the noise, dB.
    err: [f32; 2],
    /// Moves of the scale.
    scale: usize,
    part: (f64, f64),
}

/// The noise goes slowly up and down by `wave` dB, not evenly over the band.
fn watch(row: &Row, told: bool, wave: f32) -> Seen {
    let mut fr = Frames::new(row.shape.clone(), 14);
    let (mut e, mut levels) = (BandEdges::default(), AutoLevels::default());
    let mut seen = Seen { moves: 0, err: [0.0; 2], scale: 0, part: WHOLE };
    let mut scale = None;
    for i in 0..FPS * 11 {
        let t = i as f32 / FPS as f32;
        for (k, (v, s)) in fr.shape.iter_mut().zip(&row.shape).enumerate() {
            let x = k as f32 / N as f32;
            // (the bottom of the filter is the rounding of the samples: it stays)
            let noise = ((s + 127.0) / 10.0).clamp(0.0, 1.0);
            *v = s + noise * wave * (t * 1.7 + x * 5.0).sin();
        }
        let v = fr.next(0.0);
        let part = e.inner(told.then_some(row.told), &v, row.valid, RATE, 0.0, 1);
        let (f, pk) = floor_and_peak(&v, WHOLE, part).unwrap();
        levels.update(f, pk, 1);
        if i > FPS {
            seen.moves += usize::from(part.0 != seen.part.0) + usize::from(part.1 != seen.part.1);
            seen.scale += usize::from(scale != levels.shown());
            // the noise between the true edges
            let drawn = reduce_max(&v, 540);
            for (err, (db, share)) in seen.err.iter_mut().zip([(&v, TRACE_SHARE), (&drawn, ROW_SHARE)]) {
                let of = |p| floor_of(&db[part_bins(db.len(), WHOLE, p)], share).unwrap();
                let d = of(part) - of((row.told.0 + 0.01, row.told.1 - 0.01));
                *err = if d.abs() > err.abs() { d } else { *err };
            }
        }
        seen.part = part;
        scale = levels.shown();
    }
    seen
}

fn check(told: bool) {
    let mut bad = Vec::new();
    for row in rows() {
        for wave in [0.0, 0.5, 1.0] {
            let s = watch(&row, told, wave);
            println!("{} told {told} wave {wave}: {s:?}", row.name);
            if s.moves > 0 || s.err.iter().any(|e| e.abs() > 1.5) {
                bad.push(format!("{} wave {wave}: {s:?}", row.name));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_edges_that_the_radio_tells_stand_still() {
    check(true);
}

#[test]
fn the_edges_of_a_recording_stand_still() {
    check(false);
}
