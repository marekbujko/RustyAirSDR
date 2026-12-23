// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Short ranges (1, 2 and 5 MHz): a signal at the edge of the range or on
//! the border of two steps is found, once and at its own frequency, and no
//! step is tuned far outside the range. (Review item: range 97-99 never
//! listed 98.9 MHz and its second step sat at 99.7 MHz.)

use super::*;
use rusty_air_sdr_core::Complex32;

/// 5 carriers over `w` Hz around `f`, as the band simulator makes them.
fn carriers(signals: &[(f64, f64)]) -> Vec<(f64, f32)> {
    let amp = 10f32.powf(-35.0 / 20.0) / 5f32.sqrt();
    let mut v = Vec::new();
    for &(mhz, w) in signals {
        for k in 0..5 {
            v.push((mhz * 1e6 - w * 0.4 + w * 0.2 * f64::from(k), amp));
        }
    }
    v
}

/// The plan, and the channels after three passes of `bands` on radio
/// `radio` (2.4 MS/s), with the radio tuned `lo_shift` Hz below each
/// centre (tune beside the DC spike), the scanner told so with `tell`.
fn scan(
    radio: &str,
    bands: &str,
    signals: &[(f64, f64)],
    lo_shift: f64,
    tell: bool,
) -> (FastPlan, Vec<ChannelInfo>) {
    let mut r = radio_profile(radio);
    r.rate_hz = 2.4e6;
    let c = to_config(
        &ScanProfile {
            bands: bands.into(),
            min_dur_s: 0.0,
            ..ScanProfile::default()
        },
        false,
    );
    let mut sc = FastScanner::new(&c, &r).unwrap();
    if tell {
        sc.set_lo_shift(lo_shift);
    }
    let hops = sc.plan().hops.clone();
    let cs = carriers(signals);
    let (mut seed, mut t, mut n0) = (7u32, 10.0, 0u64);
    for _ in 0..3 {
        sc.begin_pass();
        for (i, h) in hops.iter().enumerate() {
            let x: Vec<Complex32> = (0..sc.plan().samples_per_hop)
                .map(|n| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    let a = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    let b = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                    // the radio's DC spot: what the DC removal leaves
                    let mut v = Complex32::new(a, b) * 1e-4;
                    if lo_shift != 0.0 {
                        let ph = std::f64::consts::TAU * -lo_shift * n as f64 / r.rate_hz;
                        v += Complex32::from_polar(1e-4, ph as f32);
                    }
                    let tn = (n0 + n as u64) as f64 / r.rate_hz;
                    for &(f, amp) in &cs {
                        let d = f - h.center_hz;
                        if d.abs() < r.rate_hz * 0.5 {
                            let ph =
                                (std::f64::consts::TAU * d * tn).rem_euclid(std::f64::consts::TAU);
                            v += Complex32::from_polar(amp, ph as f32);
                        }
                    }
                    v
                })
                .collect();
            n0 += x.len() as u64;
            sc.process_hop(i, &x, h.center_hz, t);
            t += 0.01;
        }
    }
    (sc.plan().clone(), sc.channels(true))
}

/// Each signal is one reliable channel within 5 kHz, and nothing else is
/// listed. A signal cut by the range edge is allowed to read off centre.
fn check(what: &str, ch: &[ChannelInfo], want: &[f64], cut: &[f64]) {
    let f: Vec<f64> = ch.iter().map(|c| c.hit.freq_hz / 1e6).collect();
    for &m in want {
        let n = ch
            .iter()
            .filter(|c| (c.hit.freq_hz - m * 1e6).abs() <= 5e3)
            .count();
        assert_eq!(n, 1, "{what}: {m} MHz listed {n} times in {f:?}");
    }
    for &m in cut {
        assert!(
            ch.iter().any(|c| (c.hit.freq_hz - m * 1e6).abs() <= 80e3),
            "{what}: {m} MHz (cut by the edge) not in {f:?}"
        );
    }
    assert_eq!(
        ch.len(),
        want.len() + cut.len(),
        "{what}: extra channels in {f:?}"
    );
}

/// The steps cover the range without gaps, none is thin, and every centre
/// is in the range or (a radio with a DC spike) less than half a step out.
fn check_plan(what: &str, p: &FastPlan, lo: f64, hi: f64) {
    let bph = p.bins_per_hop;
    let mut next = 0;
    for h in &p.hops {
        assert_eq!(h.first_bin, next, "{what}: gap before {h:?}");
        next = h.first_bin + h.n_bins;
        assert!(h.n_bins <= bph, "{what}: {h:?}");
        if p.hops.len() > 1 {
            assert!(h.n_bins * 2 >= bph, "{what}: thin step {h:?}");
        }
        let half = bph as f64 * p.bin_hz / 2.0;
        assert!(
            h.center_hz >= lo && h.center_hz <= hi + half,
            "{what}: centre {} outside {lo}-{hi}",
            h.center_hz
        );
    }
    assert_eq!(next, p.total_bins, "{what}: the end is not covered");
}

/// A range (text, low and high Hz), the signals in it and those cut by
/// its edge (MHz).
type Case<'a> = (&'a str, f64, f64, &'a [f64], &'a [f64]);

#[test]
fn short_ranges_find_signals_at_edges_and_borders() {
    let cases: [Case; 4] = [
        ("97-99", 97e6, 99e6, &[97.4, 98.0, 98.9], &[]),
        ("100-101", 100e6, 101e6, &[100.5, 100.9], &[100.05]),
        ("100-102", 100e6, 102e6, &[100.1, 101.0, 101.9], &[]),
        ("100-105", 100e6, 105e6, &[100.1, 101.65, 103.3, 104.9], &[]),
    ];
    for radio in ["bandsim", "rtlsdr"] {
        for (bands, lo, hi, want, cut) in cases {
            let sig: Vec<(f64, f64)> = want.iter().chain(cut).map(|&m| (m, 150e3)).collect();
            let what = format!("{radio} {bands}");
            let (p, ch) = scan(radio, bands, &sig, 0.0, false);
            check_plan(&what, &p, lo, hi);
            check(&what, &ch, want, cut);
        }
    }
}

#[test]
fn the_tuned_beside_dc_spot_is_not_a_channel() {
    // the radio is tuned 125 kHz under each centre (the engine's tune
    // beside the DC spike): what its DC removal leaves there is no channel
    let sig = [(97.2, 150e3), (98.9, 150e3)];
    for radio in ["bandsim", "rtlsdr"] {
        let (p, ch) = scan(radio, "97-99", &sig, 125e3, true);
        for h in &p.hops {
            let spot = h.center_hz - 125e3;
            assert!(
                !ch.iter().any(|c| (c.hit.freq_hz - spot).abs() < 20e3),
                "{radio}: a channel on the DC spot {spot}"
            );
        }
        check(radio, &ch, &[97.2, 98.9], &[]);
    }
    // not told, the spot reads as a channel (the test's spot is real)
    let (_, ch) = scan("bandsim", "97-99", &sig, 125e3, false);
    assert!(
        ch.len() > 2,
        "{:?}",
        ch.iter().map(|c| c.hit.freq_hz).collect::<Vec<_>>()
    );
}

#[test]
fn the_dc_spot_leaves_no_flat_stripe_in_noise() {
    // 2 % of the rate was drawn over with a straight line in the middle of
    // each step: a dark stripe of 66 kHz at 3.2 MS/s in the waterfall
    // (12.5 kHz: the Sweep page's own step, where even 5 bins are 47 kHz)
    let cases = [(2.4e6, 300.0), (2.56e6, 1e3), (3.2e6, 1e3), (2.4e6, 12.5e3), (3.2e6, 12.5e3)];
    for ((rate_hz, bin_hz), shift) in cases.into_iter().flat_map(|c| [(c, 0.0), (c, 125e3)]) {
        let r = RadioProfile {
            rate_hz,
            ..radio_profile("rtlsdr")
        };
        let mut c = to_config(
            &ScanProfile {
                bands: "453-457".into(),
                ..ScanProfile::default()
            },
            false,
        );
        c.bin_hz = bin_hz;
        let mut sc = FastScanner::new(&c, &r).unwrap();
        sc.set_lo_shift(shift);
        let hops = sc.plan().hops.clone();
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
        };
        sc.begin_pass();
        for (i, h) in hops.iter().enumerate() {
            let x: Vec<Complex32> = (0..sc.plan().samples_per_hop)
                .map(|_| Complex32::new(rnd(), rnd()) * 1e-3)
                .collect();
            sc.process_hop(i, &x, h.center_hz, 1.0 + i as f64 * 0.01);
        }
        // the longest run of bins on a straight line
        let (mut run, mut longest) = (0, 0);
        for w in sc.traces().cur.windows(3) {
            let straight = (w[2] - 2.0 * w[1] + w[0]).abs() < 1e-3;
            run = if straight { run + 1 } else { 0 };
            longest = longest.max(run);
        }
        // `longest` windows are `longest + 2` bins on one line
        let most = if bin_hz > 5e3 { 2 } else { 8 };
        assert!(longest <= most, "{rate_hz} {bin_hz} {shift}: {longest} bins in a straight line");
    }
}
