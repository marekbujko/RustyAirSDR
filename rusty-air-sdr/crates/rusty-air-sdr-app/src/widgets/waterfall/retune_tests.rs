// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tests of the waterfall while the radio goes to other frequencies.

use super::*;

const RATE: f64 = 1.024e6;
/// The band: 1024 bins of 1 kHz. The detail: an FFT of 16384 (62.5 Hz), 2048 bins, an eighth of the band.
const FFT: usize = 16384;
const BINS: usize = 2048;

/// A band with a carrier at `f`.
fn band(center: f64, f: f64) -> Vec<f32> {
    let mut v = vec![-90.0; 1024];
    let k = (f - center + RATE / 2.0) / 1e3;
    if (0.0..1024.0).contains(&k) {
        v[k as usize] = -20.0;
    }
    v
}

fn detail(center: f64, lo: f64, f: f64) -> Vec<f32> {
    let mut v = vec![-102.0; BINS];
    let k = (f - (center + (lo - 0.5) * RATE)) / (RATE / FFT as f64);
    if (0.0..BINS as f64).contains(&k) {
        v[k as usize] = -20.0;
    }
    v
}

/// The frequencies of the columns over -50 dB of each row (newest first).
fn carriers(ring: &Ring, span: (f64, f64), center: f64, rows: usize) -> Vec<Vec<f64>> {
    let col = (span.1 - span.0) / ring.width() as f64;
    let freq = |i: usize| center + (span.0 + (i as f64 + 0.5) * col - 0.5) * RATE;
    (0..rows).map(|a| ring.row_by_age(a).iter().enumerate().filter(|(_, v)| **v > -50.0).map(|(i, _)| freq(i)).collect()).collect()
}

fn fine_carriers(w: &Waterfall, center: f64, rows: usize) -> Vec<Vec<f64>> {
    let f = w.fine.as_ref().unwrap();
    // the whole history as a part of the band
    let (a, b) = f.local((0.47, 0.48), w.pos).unwrap();
    let width = 0.01 / (b - a);
    carriers(&f.ring, (0.47 - a * width, 0.47 - a * width + width), center, rows)
}

#[test]
fn the_rows_keep_their_frequencies_over_many_retunes() {
    let mut w = Waterfall::default();
    let f = 100.0305e6;
    let mut center = 100e6;
    // a drag: 60 steps of a part of a column or of some columns, and a frame at each centre
    for k in 0..60u64 {
        center += [330.0, 2_710.0, -450.0][k as usize % 3];
        w.follow(center, RATE);
        let db = detail(center, 0.4375, f);
        w.feed(&band(center, f), k, Some(DetailRow { db: &db, span: (0.4375, 0.5625), fft: FFT, fresh: true, moved: 0.0 }));
    }
    let rows = w.ring.height().min(16);
    for (age, c) in carriers(&w.ring, (0.0, 1.0), center, rows).iter().enumerate() {
        assert!(c.len() == 1 && (c[0] - f).abs() <= 1.1e3, "band, row {age}: {c:?}");
    }
    // the finer rows are as sharp as they came, and none drifted
    for (age, c) in fine_carriers(&w, center, rows).iter().enumerate() {
        assert!(c.len() == 1 && (c[0] - f).abs() <= 63.0, "detail, row {age}: {c:?}");
    }
}

#[test]
fn a_retune_moves_the_finer_history() {
    let mut w = Waterfall::default();
    let f = 100.01e6;
    let old = detail(100e6, 0.4375, f);
    let d = DetailRow { db: &old, span: (0.4375, 0.5625), fft: FFT, fresh: true, moved: 0.0 };
    w.follow(100e6, RATE);
    for seq in 1..4 {
        w.feed(&band(100e6, f), seq, Some(d));
    }
    // the radio goes up by 20 kHz: the picture is there at once, sharp where it was
    let center = 100.02e6;
    w.follow(center, RATE);
    for c in fine_carriers(&w, center, 3) {
        assert!(c.len() == 1 && (c[0] - f).abs() <= 63.0, "{c:?}");
    }
    // no detail of the new place yet: the old one is not a row of now. The row is from the band
    w.feed(&band(center, f), 4, Some(DetailRow { fresh: false, moved: (100e6 - center) / RATE, ..d }));
    let c = fine_carriers(&w, center, 4);
    assert!(c[0].len() >= 15 && c[0].iter().all(|x| (x - f).abs() <= 1e3), "{:?}", c[0]);
    assert!(c[1..].iter().all(|c| c.len() == 1), "{c:?}");
    // the next detail: its rows are sharp and the ones of before stay
    let new = detail(center, 0.4375, f);
    w.feed(&band(center, f), 5, Some(DetailRow { db: &new, span: (0.4375, 0.5625), fft: FFT, fresh: true, moved: 0.0 }));
    let lens: Vec<usize> = fine_carriers(&w, center, 5).iter().map(Vec::len).collect();
    assert!(lens[0] == 1 && lens[1] >= 15 && lens[2..] == [1, 1, 1], "{lens:?}");
}

#[test]
fn a_pan_keeps_narrow_carriers() {
    let mut w = Waterfall::default();
    let f = 100.01e6;
    w.follow(100e6, RATE);
    // the view goes to and fro: the part of the band that the engine sends moves by odd counts of bins
    for (seq, bins) in (1u64..).zip([0i32, 333, -700, 95, 0, 411]) {
        let lo = 0.4375 + f64::from(bins) / FFT as f64;
        let db = detail(100e6, lo, f);
        w.feed(&band(100e6, f), seq, Some(DetailRow { db: &db, span: (lo, lo + 0.125), fft: FFT, fresh: true, moved: 0.0 }));
    }
    let c = fine_carriers(&w, 100e6, 6);
    assert!(c.iter().all(|c| c.len() == 1 && (c[0] - f).abs() <= 63.0), "{c:?}");
}

#[test]
fn another_rate_starts_a_new_history() {
    let mut w = Waterfall::default();
    w.follow(100e6, RATE);
    w.feed(&band(100e6, 100.1e6), 1, None);
    w.follow(100e6, RATE);
    assert_eq!(carriers(&w.ring, (0.0, 1.0), 100e6, 1)[0].len(), 1);
    w.follow(100e6, RATE * 2.0);
    assert!(carriers(&w.ring, (0.0, 1.0), 100e6, 1)[0].is_empty());
}

#[test]
fn a_pan_does_not_make_the_texture_again() {
    let none = (0..0, 0);
    let held = hold_columns(4096, (0.4, 0.5), 400, 4096, &none);
    assert!(held.0.start <= 1434 && held.0.end >= 2252 && held.1 >= 400, "{held:?}");
    // a small pan stays inside, a long one does not
    assert_eq!(hold_columns(4096, (0.42, 0.52), 400, 4096, &held), held);
    assert_ne!(hold_columns(4096, (0.6, 0.7), 400, 4096, &held), held);
    // a deep zoom into it is too coarse, the whole band is held as it is
    assert_ne!(hold_columns(4096, (0.44, 0.45), 400, 4096, &held), held);
    let all = hold_columns(4096, (0.0, 1.0), 400, 4096, &none);
    assert_eq!(all, (0..4096, 400));
    assert_eq!(hold_columns(4096, (0.05, 1.05), 400, 4096, &all), all);
}

#[test]
fn the_texture_goes_with_the_finer_history() {
    let mut w = Waterfall::default();
    let f = 100.01e6;
    w.follow(100e6, RATE);
    let feed = |w: &mut Waterfall, seq, lo: f64| {
        let db = detail(100e6, lo, f);
        w.feed(&band(100e6, f), seq, Some(DetailRow { db: &db, span: (lo, lo + 0.125), fft: FFT, fresh: true, moved: 0.0 }));
    };
    feed(&mut w, 1, 0.4375);
    // the picture shows the finer history, and its texture holds columns 500..1500
    (w.fine_on, w.full_upload, w.held) = (true, false, (500..1500, 1000));
    let at = |w: &Waterfall| {
        let ring = &w.fine.as_ref().unwrap().ring;
        w.held.0.clone().map(|c| ring.row_by_age(1)[c]).collect::<Vec<f32>>()
    };
    feed(&mut w, 2, 0.4375);
    let before = at(&w);
    // the part moves by 300 bins: the same picture is 300 columns to the left
    feed(&mut w, 3, 0.4375 + 300.0 / FFT as f64);
    assert_eq!((w.held.clone(), w.full_upload), ((200..1200, 1000), false));
    assert_eq!(at(&w), before);
    // a part without some of the columns
    feed(&mut w, 4, 0.4375 + 600.0 / FFT as f64);
    assert!(w.full_upload);
}

#[test]
fn a_drag_does_not_change_the_colours_of_the_rows() {
    // the lowest 12 % of the band are quieter, too little for a filter edge: a row's noise floor is there
    let db: Vec<f32> = (0..1024).map(|i| if i < 123 { -96.0 } else { -90.0 }).collect();
    let per = WfLevels::PerRow { below: 3.0, span: 40.0 };
    let mut w = Waterfall { held: (0..1024, 512), ..Waterfall::default() };
    w.follow(100e6, RATE);
    w.feed(&db, 1, None);
    w.render_row(w.ring.head(), per);
    let before = w.scratch[300];
    // a retune that takes the quiet part out of the row
    w.follow(100.15e6, RATE);
    w.render_row(w.ring.head(), per);
    assert_eq!(w.scratch[300], before);
    // the next row has its own
    w.feed(&vec![-90.0; 1024], 2, None);
    w.render_row(w.ring.head(), per);
    assert_ne!(w.scratch[300], before);
}
