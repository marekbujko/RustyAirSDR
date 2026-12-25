// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The filter width moves while one listens: no click, no gap, and after it the sound of a receiver that was built
//! with that width.

use super::*;

const BLOCK: usize = 1_024;

/// A tone of `hz`: a carrier that far from the dial for the sidebands, the modulation for AM and FM.
fn tone(mode: ModeId, hz: f64, secs: f64) -> Vec<Complex32> {
    let w = std::f64::consts::TAU * hz / 48_000.0;
    // the FM deviation: a low tone is for a narrow channel
    let fm = if hz < 400.0 { 150.0 } else { 2_000.0 };
    (0..(secs * 48_000.0) as usize)
        .map(|n| {
            let p = w * n as f64;
            match mode.0 {
                "am" => Complex32::new((0.1 * (1.0 + 0.5 * p.sin())) as f32, 0.0),
                "nfm" => Complex32::from_polar(0.1, (fm / hz * p.sin()) as f32),
                "lsb" => Complex32::from_polar(0.1, -(p % std::f64::consts::TAU) as f32),
                _ => Complex32::from_polar(0.1, (p % std::f64::consts::TAU) as f32),
            }
        })
        .collect()
}

/// Largest step between two samples, and the lowest and the highest level over two periods of the tone.
fn measure(a: &[f32], hz: f64) -> (f32, f32, f32) {
    let step = a.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    let n = (2.0 * 48_000.0 / hz) as usize;
    let rms = |c: &[f32]| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt();
    let (lo, hi) = a
        .chunks_exact(n)
        .map(rms)
        .fold((f32::MAX, 0.0f32), |(l, h), v| (l.min(v), h.max(v)));
    (step, lo, hi)
}

struct Sweep {
    mode: ModeId,
    key: &'static str,
    /// The tone, Hz.
    hz: f64,
    /// The first setting and the values that come after it, one every `every` blocks.
    from: f64,
    to: Vec<f64>,
    every: usize,
}

/// The values from `a` to `b` in `n` equal ratios (or equal steps, from 0).
fn ramp(a: f64, b: f64, n: usize) -> Vec<f64> {
    (1..=n)
        .map(|i| {
            let u = i as f64 / n as f64;
            if a > 0.0 && b > 0.0 { a * (b / a).powf(u) } else { a + (b - a) * u }
        })
        .collect()
}

/// Run the sweep: the steady sound before it, and the sound from its start to 0.2 s after it.
fn sweep(s: &Sweep) -> ((f32, f32, f32), (f32, f32, f32)) {
    let mut rx = receiver(s.mode);
    rx.set_param(s.key, &s.from.to_string()).unwrap();
    let before = 3 * 48_000usize.next_multiple_of(BLOCK);
    let blocks = s.to.len() * s.every + 10;
    let x = tone(s.mode, s.hz, (before + blocks * BLOCK) as f64 / 48_000.0);
    let steady = run(&mut *rx, &x[..before], BLOCK).audio;
    let mut audio = Vec::new();
    for (i, c) in x[before..].chunks(BLOCK).enumerate() {
        if i % s.every == 0
            && let Some(v) = s.to.get(i / s.every)
        {
            rx.set_param(s.key, &v.to_string()).unwrap();
        }
        audio.extend(run(&mut *rx, c, BLOCK).audio);
        assert!(rx.status().locked, "{} {}: lock lost: {}", s.mode, s.key, rx.status().text);
    }
    (measure(&steady[steady.len() - 24_000..], s.hz), measure(&audio, s.hz))
}

fn no_click(name: &str, s: &Sweep) {
    let (steady, live) = sweep(s);
    println!("{name}: steady step {:.4} level {:.4}..{:.4}, sweep step {:.4} level {:.4}..{:.4}", steady.0, steady.1, steady.2, live.0, live.1, live.2);
    assert!(live.0 < 1.35 * steady.0, "{name}: a step of {} against {}", live.0, steady.0);
    assert!(live.1 > 0.8 * steady.1 && live.2 < 1.2 * steady.2, "{name}: level {}..{} against {}..{}", live.1, live.2, steady.1, steady.2);
}

#[test]
fn a_width_that_moves_makes_no_click() {
    let s = |mode, key, hz, from, to: Vec<f64>, every| Sweep { mode, key, hz, from, to, every };
    // as from a slider, one value in 43 ms and one in each block
    for every in [2, 1] {
        no_click("AM 8 to 12", &s(AM, "bandwidth_khz", 1_000.0, 8.0, ramp(8.0, 12.0, 25), every));
        no_click("AM 12 to 4", &s(AM, "bandwidth_khz", 1_000.0, 12.0, ramp(12.0, 4.0, 25), every));
        no_click("NFM 12 to 20", &s(NFM, "bandwidth_khz", 1_000.0, 12.5, ramp(12.5, 20.0, 25), every));
        no_click("NFM 20 to 13", &s(NFM, "bandwidth_khz", 1_000.0, 20.0, ramp(20.0, 12.5, 25), every));
        for mode in [USB, LSB] {
            no_click("SSB high", &s(mode, "high_cut_hz", 1_000.0, 2_700.0, ramp(2_700.0, 1_600.0, 25), every));
            no_click("SSB high up", &s(mode, "high_cut_hz", 1_000.0, 1_600.0, ramp(1_600.0, 6_000.0, 25), every));
            no_click("SSB low", &s(mode, "low_cut_hz", 1_000.0, 200.0, ramp(200.0, 600.0, 25), every));
        }
    }
    // the ends of the ranges
    no_click("AM to 20", &s(AM, "bandwidth_khz", 1_000.0, 10.0, ramp(10.0, 20.0, 10), 2));
    no_click("AM through 2 kHz", &s(AM, "bandwidth_khz", 300.0, 3.0, ramp(3.0, 1.2, 25), 3));
    no_click("AM back through 2 kHz", &s(AM, "bandwidth_khz", 300.0, 1.2, ramp(1.2, 3.0, 25), 3));
    no_click("NFM to 1", &s(NFM, "bandwidth_khz", 350.0, 2.0, ramp(2.0, 1.0, 15), 2));
    no_click("NFM to 40", &s(NFM, "bandwidth_khz", 1_000.0, 25.0, ramp(25.0, 40.0, 10), 2));
}

/// One large change (a typed value, a button).
#[test]
fn a_large_change_of_the_width_makes_no_click() {
    let s = |mode, key, hz, from, to| Sweep { mode, key, hz, from, to: vec![to], every: 1 };
    no_click("AM 20 to 3", &s(AM, "bandwidth_khz", 1_000.0, 20.0, 3.0));
    no_click("AM 3 to 20", &s(AM, "bandwidth_khz", 1_000.0, 3.0, 20.0));
    no_click("AM 10 to 0.5", &s(AM, "bandwidth_khz", 100.0, 10.0, 0.5));
    no_click("AM 0.5 to 10", &s(AM, "bandwidth_khz", 100.0, 0.5, 10.0));
    no_click("AM 0.5 to 0.3", &s(AM, "bandwidth_khz", 100.0, 0.5, 0.3));
    no_click("USB 3000 to 1500", &s(USB, "high_cut_hz", 1_000.0, 3_000.0, 1_500.0));
    no_click("LSB 1500 to 6000", &s(LSB, "high_cut_hz", 1_000.0, 1_500.0, 6_000.0));
}

/// Audio of `rx` for `x`, with `sets` (sample number, key, value) on the way.
fn heard(rx: &mut dyn Receiver, x: &[Complex32], sets: &[(usize, &str, &str)]) -> Vec<f32> {
    let mut audio = Vec::new();
    for (i, c) in x.chunks(BLOCK).enumerate() {
        for (_, k, v) in sets.iter().filter(|s| s.0 / BLOCK == i) {
            rx.set_param(k, v).unwrap();
        }
        audio.extend(run(rx, c, BLOCK).audio);
    }
    audio
}

/// After the change nothing is left of it: the same samples as a receiver that had the width from its start.
#[test]
fn after_the_change_it_is_a_receiver_of_that_width() {
    for (mode, first, sets, tolerance) in [
        (AM, vec![], vec![("bandwidth_khz", "6"), ("bandwidth_khz", "4.5")], 1e-3),
        (AM, vec![("bandwidth_khz", "3")], vec![("bandwidth_khz", "18")], 1e-3),
        (AM, vec![], vec![("bandwidth_khz", "0.7")], 1e-3),
        (AM, vec![("bandwidth_khz", "0.7")], vec![("bandwidth_khz", "7")], 1e-3),
        (AM, vec![], vec![("bandwidth_khz", "0.04")], 2e-2),
        (NFM, vec![], vec![("width", "25 kHz"), ("bandwidth_khz", "8.3")], 1e-3),
        (NFM, vec![], vec![("bandwidth_khz", "1")], 1e-3),
        (NFM, vec![], vec![("bandwidth_khz", "40")], 1e-3),
        (USB, vec![], vec![("low_cut_hz", "0"), ("high_cut_hz", "2400")], 1e-3),
        (LSB, vec![], vec![("high_cut_hz", "6000"), ("low_cut_hz", "317")], 1e-3),
        (USB, vec![("detector", "CW")], vec![("cw_width_hz", "100"), ("cw_width_hz", "1000")], 1e-3),
        (LSB, vec![("detector", "CW")], vec![("cw_width_hz", "1000"), ("cw_width_hz", "250")], 1e-3),
    ] {
        let hz = if sets.last().unwrap().1 == "0.04" { 10.0 } else { 400.0 };
        let hz = if sets == [("bandwidth_khz", "1")] { 350.0 } else { hz };
        let hz = if first.first().is_some_and(|f| f.0 == "detector") { 20.0 } else { hz };
        let x = noisy(tone(mode, hz, 12.0), 30.0, 5);
        let at_once: Vec<_> = first.iter().chain(&sets).map(|s| (0, s.0, s.1)).collect();
        let mut later: Vec<_> = first.iter().map(|s| (0, s.0, s.1)).collect();
        // the second value comes while the change to the first one is on its way
        later.extend(sets.iter().enumerate().map(|(i, s)| (30 * BLOCK + i * BLOCK, s.0, s.1)));
        let (mut a, mut b) = (receiver(mode), receiver(mode));
        let fresh = heard(&mut *a, &x, &at_once);
        let live = heard(&mut *b, &x, &later);
        assert!(fresh.len().abs_diff(live.len()) < 200, "{mode} {sets:?}: {} {}", fresh.len(), live.len());
        let n = fresh.len().min(live.len());
        let tail = n - 9_600..n;
        let worst = fresh[tail.clone()].iter().zip(&live[tail]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        let level = measure(&fresh[n - 9_600..n], hz).1;
        println!("{mode} {sets:?}: {worst:.2e} at level {level:.3}");
        let snr = |r: &dyn Receiver| r.status().snr_db.unwrap_or(-1.0);
        assert!((snr(&*a) - snr(&*b)).abs() < 0.2, "{mode} {sets:?}: SNR {} {}", snr(&*a), snr(&*b));
        assert!(level > 0.005, "{mode} {sets:?}: no sound to compare");
        assert!(worst < tolerance, "{mode} {first:?} {sets:?}: {worst}");
    }
}

/// The level of the squelch, the carrier and the gain stay: the sound of an open squelch has no gap when the noise
/// filter changes too, and the SNR goes on.
#[test]
fn the_state_stays_when_the_width_moves() {
    let mut rx = receiver(NFM);
    let x = noisy(tone(NFM, 1_000.0, 3.0), 25.0, 3);
    let widths = ["6.25 kHz", "25 kHz", "12.5 kHz", "6.25 kHz"];
    let a = heard(&mut *rx, &x[..48_000], &[]);
    let level = measure(&a[24_000..], 1_000.0).1;
    for w in widths {
        rx.set_param("width", w).unwrap();
        for c in x[48_000..48_000 + 20 * BLOCK].chunks(BLOCK) {
            let r = run(&mut *rx, c, BLOCK);
            assert!(r.status.locked && r.status.snr_db.is_some(), "{w}: {}", r.status.text);
            assert!(measure(&r.audio, 1_000.0).1 > 0.5 * level, "{w}: a gap");
        }
    }
}

/// The narrowest AM channels are 0.3 s late, so the tone cannot be lined up; there is still no click.
#[test]
fn am_to_40_hz_and_back_makes_no_click() {
    for (from, to) in [(0.5, 0.04), (0.04, 0.5), (10.0, 0.04), (0.04, 10.0)] {
        let s = Sweep { mode: AM, key: "bandwidth_khz", hz: 10.0, from, to: ramp(from, to, 12), every: 8 };
        let (steady, live) = sweep(&s);
        println!("AM {from} to {to}: {steady:.4?} {live:.4?}");
        assert!(live.0 < 0.01, "{from} to {to}: {live:?} against {steady:?}");
    }
}

/// Opening the high cut admits a much louder tone. Check the actual samples
/// during the transition as well as the settled audio after it.
#[test]
fn a_loud_sideband_entering_the_filter_keeps_headroom() {
    for mode in [USB, LSB] {
        let mut rx = receiver(mode);
        rx.set_param("high_cut_hz", "1500").unwrap();
        let mut x = tone(mode, 2600.0, 1.0);
        for (v, quiet) in x.iter_mut().zip(tone(mode, 800.0, 1.0)) {
            *v += quiet * 0.025;
        }
        run(&mut *rx, &x[..24_000], BLOCK);
        rx.set_param("high_cut_hz", "3600").unwrap();
        let a = run(&mut *rx, &x[24_000..], BLOCK).audio;
        let peak = a.iter().map(|v| v.abs()).fold(0.0, f32::max);
        assert!(peak < 0.96, "{mode} peak {peak}");
        let level = measure(&a[18_000..], 2600.0).1;
        assert!((0.28..0.45).contains(&level), "{mode} level {level}");
    }
}
