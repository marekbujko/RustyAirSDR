// SPDX-License-Identifier: GPL-3.0-or-later
//! FM stereo blend by the noise (`wfm_blend`, GitHub issue 121).

use super::*;

/// A station with no program (only pilot and RDS), or with loud treble near
/// the 15 kHz edge of both channels.
fn station(music: bool, snr_db: f64, secs: f64) -> Vec<Complex32> {
    let cfg = FmGenConfig {
        left: if music {
            vec![(300.0, 0.3), (14_000.0, 0.1)]
        } else {
            vec![]
        },
        right: if music {
            vec![(5_000.0, 0.3), (12_000.0, 0.15)]
        } else {
            vec![]
        },
        swell: if music { 0.4 } else { 0.0 },
        ..FmGenConfig::default()
    };
    noisy(generate(&mut FmGenerator::new(cfg), secs), snr_db, 7)
}

/// Audio SNR (dB, full-scale sine against the output power) of the last second.
fn hiss(rx: &mut WfmReceiver, x: &[Complex32]) -> f64 {
    let r = run(rx, x, 4096);
    let t = &r.audio[r.audio.len() - 2 * 48_000..];
    let p = t.iter().map(|v| (v * v) as f64).sum::<f64>() / t.len() as f64;
    10.0 * (0.5 / p).log10()
}

#[test]
fn weak_station_with_a_locked_pilot_blends_to_mono() {
    // A 9 % pilot locks at 12 dB, and full stereo there was ~19 dB noisier than mono.
    let x = station(false, 12.0, 2.0);
    let mut rx = WfmReceiver::new();
    let stereo = hiss(&mut rx, &x);
    assert!(rx.pilot_locked());
    assert!(rx.stereo_blend() < 0.1, "{}", rx.stereo_blend());
    let mut m = WfmReceiver::new();
    m.set_param("mono", "true").unwrap();
    let mono = hiss(&mut m, &x);
    assert!(
        mono - stereo < 1.0,
        "stereo {stereo:.1} dB, mono {mono:.1} dB"
    );
}

#[test]
fn middling_station_keeps_low_stereo_and_drops_the_treble_difference() {
    let x = station(false, 30.0, 2.5);
    let mut rx = WfmReceiver::new();
    let snr = hiss(&mut rx, &x);
    assert!(rx.stereo_blend() > 0.95, "{}", rx.stereo_blend());
    let hi = rx.stereo_high_blend();
    assert!((0.2..0.6).contains(&hi), "{hi}");
    // full stereo gave 46 dB here
    assert!(snr > 48.0, "{snr:.1} dB");
}

#[test]
fn strong_station_is_full_stereo() {
    let x = station(true, 50.0, 2.5);
    let mut rx = WfmReceiver::new();
    run(&mut rx, &x, 4096);
    assert!(rx.stereo_blend() > 0.95, "{}", rx.stereo_blend());
    assert!(rx.stereo_high_blend() > 0.95, "{}", rx.stereo_high_blend());
}

#[test]
fn treble_near_the_pilot_does_not_read_as_noise() {
    // The lock gate's noise bands cap near 28 dB with this program; the blend's must not.
    let (mut a, mut b) = (WfmReceiver::new(), WfmReceiver::new());
    run(&mut a, &station(false, 40.0, 1.5), 4096);
    run(&mut b, &station(true, 40.0, 1.5), 4096);
    let (q, m) = (a.blend_snr_db(), b.blend_snr_db());
    assert!(
        q > 55.0 && (q - m).abs() < 2.0,
        "quiet {q:.1} dB, music {m:.1} dB"
    );
}
