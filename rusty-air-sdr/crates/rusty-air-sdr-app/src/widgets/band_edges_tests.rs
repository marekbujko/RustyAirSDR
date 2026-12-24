// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;
use crate::widgets::auto_levels_probe::{Frames, NOISE, band};

/// The part between the edges after some frames of `shape`.
fn inner_of(shape: Vec<f32>) -> (f64, f64) {
    let (mut f, mut e) = (Frames::new(shape, 2), BandEdges::default());
    (0..30).map(|_| e.update(&f.next(0.0), WHOLE, 1e6, 0.0, 1)).last().unwrap()
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 0.02 && (a.1 - b.1).abs() < 0.02
}

#[test]
fn floor_and_peak_of_a_trace() {
    let mut s = vec![-90.0f32; 100];
    s[50] = -20.0;
    s[3] = f32::NAN;
    assert_eq!(floor_and_peak(&s, WHOLE, WHOLE), Some((-90.0, -20.0)));
    assert_eq!(floor_and_peak(&[], WHOLE, WHOLE), None);
    assert_eq!(floor_and_peak(&[f32::NAN], WHOLE, WHOLE), None);
    // a peak in the edge counts, its floor does not
    s[..10].fill(-140.0);
    s[90..].fill(-140.0);
    s[95] = -10.0;
    assert_eq!(floor_and_peak(&s, WHOLE, (0.1, 0.9)), Some((-90.0, -10.0)));
    // the part between the edges has no data
    s[10..90].fill(f32::NEG_INFINITY);
    assert_eq!(floor_and_peak(&s, WHOLE, (0.1, 0.9)), Some((-140.0, -10.0)));
}

#[test]
fn finds_the_edges_of_filters_and_not_of_signals() {
    assert!(near(inner_of(band(4096, 0.08, 0.03, 45.0)), (0.08, 0.92)));
    assert!(near(inner_of(band(4096, 0.12, 0.05, 45.0)), (0.12, 0.88)));
    assert!(near(inner_of(band(256, 0.08, 0.03, 45.0)), (0.08, 0.92)));
    // one side only
    let mut one = band(4096, 0.08, 0.03, 45.0);
    one[2048..].fill(NOISE);
    assert!(near(inner_of(one), (0.08, 1.0)));
    // flat noise, a slope of the tuner's filter, silence
    assert_eq!(inner_of(vec![NOISE; 4096]), WHOLE);
    assert_eq!(inner_of(band(4096, 0.15, 0.15, 8.0)), WHOLE);
    assert_eq!(inner_band(&vec![f32::NEG_INFINITY; 4096], WHOLE, 1e6), WHOLE);
    assert_eq!(inner_band(&vec![-200.0; 4096], WHOLE, 1e6), WHOLE);
    assert_eq!(inner_band(&[], WHOLE, 1e6), WHOLE);
    assert_eq!(inner_band(&[-90.0; 40], WHOLE, 1e6), WHOLE);
}

#[test]
fn signals_do_not_hide_or_make_an_edge() {
    // a wide signal fills the band but for the noise beside it: DAB in
    // 2.048 MS/s (12.5 % a side), 30 dB strong, and one of 80 %, 20 dB
    for (quiet, snr) in [(0.125, 30.0), (0.10, 20.0), (0.2, 50.0)] {
        assert_eq!(inner_of(band(4096, quiet, 0.002, snr)), WHOLE, "{quiet} {snr}");
    }
    // the shoulders of a strong transmitter fall to the noise beside it
    for (quiet, snr) in [(0.125, 38.0), (0.10, 24.0), (0.2, 50.0)] {
        for shoulder in [5.0, 10.0, 15.0] {
            let mut s = band(4096, quiet, 0.002, snr);
            for (i, v) in s.iter_mut().enumerate() {
                let x = i.min(4095 - i) as f32 / 4096.0;
                *v += if x < quiet - 0.002 { shoulder * (x / quiet).powi(2) } else { 0.0 };
            }
            assert_eq!(inner_of(s), WHOLE, "{quiet} {snr} {shoulder}");
        }
    }
    // a strong signal just inside one edge, a DC spike, a spur in an edge
    let mut s = band(4096, 0.08, 0.03, 45.0);
    s[340..700].fill(-40.0);
    s[2046..2050].fill(-30.0);
    s[4000] = -90.0;
    assert!(near(inner_of(s.clone()), (0.08, 0.92)));
    // the band filled by signals: the edges are still not the floor
    s[340..3760].fill(-60.0);
    assert!(near(inner_of(s), (0.08, 0.92)));
}

#[test]
fn the_edges_stay_over_steps_retunes_and_short_losses() {
    let mut f = Frames::new(band(4096, 0.08, 0.03, 45.0), 1);
    let mut e = BandEdges::default();
    let first = e.update(&f.next(0.0), WHOLE, 1e6, 0.0, 1);
    assert!(near(first, (0.08, 0.92)));
    for i in 0..200 {
        let v = match i {
            // muted for half a second
            100..115 => vec![-200.0; 4096],
            _ => f.next(if i > 50 { 20.0 } else { 0.0 }),
        };
        let got = e.update(&v, WHOLE, 1e6, if i > 150 { 1e6 } else { 0.0 }, 1);
        assert_eq!(got, first, "frame {i}");
    }
    // another rate, a flat band: nothing is left of the old edges
    assert_eq!(e.update(&[NOISE; 4096], WHOLE, 2e6, 0.0, 1), WHOLE);
    // the same band becomes flat (another source): gone after a second or two
    for _ in 0..3 {
        e.update(&f.next(0.0), WHOLE, 1e6, 0.0, 1);
    }
    let last = (0..90).map(|_| e.update(&[NOISE; 4096], WHOLE, 1e6, 0.0, 1)).last().unwrap();
    assert_eq!(last, WHOLE);
}

#[test]
fn the_part_without_signal_is_left_out() {
    // tuned beside the DC spike: the top 10 % hold the other end of the capture
    let mut s = band(4096, 0.08, 0.03, 45.0);
    s.rotate_left(410);
    let got = BandEdges::default().update(&Frames::new(s, 3).next(0.0), (0.0, 0.9), 1e6, 0.0, 1);
    assert!(near(got, (0.0, 0.82)), "{got:?}");
}

#[test]
fn a_view_takes_its_part_of_the_inner_band() {
    let inner = (0.1, 0.9);
    assert_eq!(part_bins(1000, WHOLE, WHOLE), 0..1000);
    assert_eq!(part_bins(1000, WHOLE, inner), 100..900);
    // one edge, none, only an edge (its own level is then the floor)
    assert_eq!(part_bins(1000, (0.0, 0.2), inner), 500..1000);
    assert_eq!(part_bins(1000, (0.4, 0.6), inner), 0..1000);
    assert_eq!(part_bins(1000, (0.0, 0.05), inner), 0..1000);
    assert_eq!(part_bins(1000, (0.95, 1.0), inner), 0..1000);
    assert_eq!(part_bins(0, WHOLE, inner), 0..0);
    assert_eq!(part_bins(10, (0.5, 0.5), inner), 0..10);
}
