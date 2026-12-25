// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! "Auto", and what a recording tells about an empty file.

use super::*;
use rusty_air_sdr_core::ModeId;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rusty-air-sdr-iqfmt-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// A tone of `db` dBFS.
fn tone(db: f32, n: usize) -> Vec<Complex32> {
    let a = 10f32.powf(db / 20.0);
    (0..n).map(|i| Complex32::from_polar(a, i as f32 * 0.3)).collect()
}

/// Records one block of `x` from a radio of `bits` that runs at `rate`, at both points; gives what the file has.
fn record(o: IqRecOptions, dir: &Path, x: &[Complex32], bits: u8, rate: f64) -> (IqRecStats, IqFormat, Vec<Complex32>) {
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    let sigmf = o.sigmf;
    r.start(&dir.join("rec.cs8"), o).unwrap();
    let t = Tuning { mode: ModeId("am"), center: 7e6, offset: 0.0, source_rate: rate, channel_rate: 12e3, dc_shift: 0.0 };
    let mut ctx = TapCtx::default();
    ctx.bits = bits;
    tap.event(&TapEvent::Iq { samples: x, tuning: &t }, &mut ctx);
    tap.event(&TapEvent::ChannelIq { samples: x, tuning: &t }, &mut ctx);
    r.stop();
    let s = r.stats();
    assert_eq!(s.error, "");
    let open = rusty_air_sdr_source::FileOptions { rate: (!sigmf).then_some(rate), ..Default::default() };
    let f = rusty_air_sdr_source::probe(&s.path, &open).unwrap().format;
    let raw = std::fs::read(&s.path).unwrap();
    let mut out = vec![Complex32::default(); x.len()];
    assert_eq!(f.decode(&raw, &mut out), x.len());
    (s, f, out)
}

#[test]
fn a_weak_tone_survives_the_default_recording_at_both_points() {
    let d = tmp("weak");
    let x = tone(-70.0, 5000);
    for point in [IqTapPoint::Radio, IqTapPoint::Channel] {
        for (rate, sigmf) in [(384e3, true), (384e3, false), (10e6, true), (10e6, false)] {
            let o = IqRecOptions { point, sigmf, ..Default::default() };
            let (s, _, y) = record(o, &d, &x, 0, rate);
            let noise: f32 = x.iter().zip(&y).map(|(a, b)| (a - b).norm_sqr()).sum();
            let power: f32 = x.iter().map(|a| a.norm_sqr()).sum();
            assert!(noise < power / 100.0, "{point:?} {rate}: {noise} of {power}");
            assert_eq!(s.empty, None);
        }
    }
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn auto_goes_by_the_radio_the_rate_and_the_point() {
    use IqTapPoint::{Channel, Radio};
    for (bits, rate, point, want) in [
        (8, 2.4e6, Radio, IqFormat::Cs8),
        (8, 250e3, Radio, IqFormat::Cs8),
        (8, 12e3, Channel, IqFormat::CI16),
        (0, 384e3, Radio, IqFormat::CF32),
        (0, 1e6, Radio, IqFormat::CF32),
        (12, 10e6, Radio, IqFormat::CI16),
        (0, 0.0, Radio, IqFormat::CI16),
        (0, 48e3, Channel, IqFormat::CF32),
        (0, 9.14e6, Channel, IqFormat::CI16),
    ] {
        assert_eq!(auto_format(bits, rate, point), want, "{bits} {rate} {point:?}");
    }
    let phone = [(0, 192e3, IqFormat::CF32), (0, 250e3, IqFormat::CF32), (0, 384e3, IqFormat::CI16), (8, 250e3, IqFormat::Cs8)];
    for (bits, rate, want) in phone {
        assert_eq!(auto::auto_on_a_phone(bits, rate, Radio), want, "{bits} {rate}");
    }
}

/// The recording can start before the radio does: the first samples fix the format, and the name follows.
#[test]
fn the_name_of_a_raw_file_has_the_format_that_auto_took() {
    let d = tmp("name");
    let raw = || IqRecOptions { sigmf: false, ..Default::default() };
    let names: Vec<_> = [(0, 384e3), (0, 384e3), (8, 2.4e6), (0, 10e6)]
        .into_iter()
        .map(|(bits, rate)| {
            let (s, f, _) = record(raw(), &d, &tone(-20.0, 100), bits, rate);
            (s.path.file_name().unwrap().to_string_lossy().into_owned(), f)
        })
        .collect();
    let want = [("rec.cf32", IqFormat::CF32), ("rec_2.cf32", IqFormat::CF32), ("rec.cs8", IqFormat::Cs8), ("rec_2.cs16", IqFormat::CI16)];
    assert_eq!(names, want.map(|(n, f)| (n.to_owned(), f)));
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 4, "nothing else is left");
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn an_empty_file_says_why() {
    let d = tmp("empty");
    let of = |format, point| IqRecOptions { format, point, ..Default::default() };
    let (cs8, radio) = (Some(IqFormat::Cs8), IqTapPoint::Radio);
    let told = |o, x: &[Complex32], bits, rate| record(o, &d, x, bits, rate).0.empty.map(|e| e.to_string());
    let weak = "This signal is too weak for cs8, so the file is almost empty. Use Auto.";
    assert_eq!(told(of(cs8, radio), &tone(-60.0, 1000), 0, 384e3).as_deref(), Some(weak));
    assert_eq!(told(of(cs8, IqTapPoint::Channel), &tone(-60.0, 1000), 8, 2.4e6).as_deref(), Some(weak));
    // Auto takes cs8 too
    let gain = "This signal is too weak for cs8, so the file is almost empty. Raise the gain.";
    assert_eq!(told(of(cs8, radio), &tone(-60.0, 1000), 8, 2.4e6).as_deref(), Some(gain));
    assert_eq!(told(of(cs8, radio), &tone(-30.0, 1000), 0, 384e3), None);
    let zeros = vec![Complex32::default(); 1000];
    assert_eq!(told(of(None, radio), &zeros, 0, 384e3).as_deref(), Some("The source gave only zeros."));
    assert_eq!(told(of(None, IqTapPoint::Channel), &zeros, 0, 384e3).as_deref(), Some("The channel gave only zeros."));
    // silence, and then a signal that the format holds: nothing is lost
    let mut burst = zeros;
    burst.extend(tone(-20.0, 5));
    assert_eq!(told(of(cs8, radio), &burst, 0, 384e3), None);
    std::fs::remove_dir_all(d).ok();
}

/// Noise of `rms` steps of an 8-bit file, in I and in Q.
fn noise(rms: f32, n: usize) -> Vec<Complex32> {
    let mut seed = 1u32;
    let mut one = || {
        // the sum of 12 even numbers is as good as normal here
        let sum: f32 = (0..12)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as f32 / u32::MAX as f32
            })
            .sum();
        (sum - 6.0) * rms / 128.0
    };
    (0..n).map(|_| Complex32::new(one(), one())).collect()
}

#[test]
fn noise_under_the_steps_is_told_and_that_of_a_radio_is_not() {
    let d = tmp("noise");
    let told = |f, x: &[Complex32], bits| record(IqRecOptions { format: Some(f), ..Default::default() }, &d, x, bits, 2.4e6).0.empty.map(|e| e.to_string());
    let weak = noise(0.2, 50_000);
    assert_eq!(told(IqFormat::Cs8, &weak, 0).as_deref(), Some("This signal is too weak for cs8, so the file is almost empty. Use Auto."));
    // a cu8 file has no zero: it keeps the sign of each value
    assert_eq!(told(IqFormat::Cu8, &weak, 0).as_deref(), Some("This signal is too weak for cu8, so the file has only a rough copy of it. Use Auto."));
    // short bursts over such noise are in the file
    let mut bursts = weak;
    bursts.iter_mut().step_by(50).for_each(|s| *s = Complex32::new(0.3, 0.1));
    assert_eq!(told(IqFormat::Cs8, &bursts, 0), None);
    // an RTL-SDR without an antenna, at different gains
    for rms in [0.4, 0.7, 2.0] {
        // the values that the driver makes of the bytes
        let byte = |v: f32| ((v * 128.0 + 127.4).round() - 127.4) / 128.0;
        let x: Vec<Complex32> = noise(rms, 50_000).iter().map(|s| Complex32::new(byte(s.re), byte(s.im))).collect();
        assert_eq!(told(IqFormat::Cs8, &x, 8), None, "{rms}");
        assert_eq!(told(IqFormat::Cu8, &x, 8), None, "{rms}");
    }
    std::fs::remove_dir_all(d).ok();
}

/// Records a block from a radio of 8 bits, then one from another radio with `bits` at the same rate.
fn other_radio(dir: &Path, o: IqRecOptions, bits: u8) -> IqRecStats {
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    r.start(&dir.join("rec.cs8"), o).unwrap();
    let t = Tuning { mode: ModeId("am"), center: 7e6, offset: 0.0, source_rate: 384e3, channel_rate: 12e3, dc_shift: 0.0 };
    for bits in [8, bits] {
        let mut ctx = TapCtx::default();
        ctx.bits = bits;
        tap.event(&TapEvent::Iq { samples: &tone(-20.0, 100), tuning: &t }, &mut ctx);
        tap.event(&TapEvent::ChannelIq { samples: &tone(-20.0, 100), tuning: &t }, &mut ctx);
    }
    r.stop();
    r.stats()
}

#[test]
fn auto_ends_an_8_bit_file_when_the_radio_gets_finer() {
    let d = tmp("finer");
    let auto = IqRecOptions::default();
    let s = other_radio(&d, auto.clone(), 0);
    assert_eq!((s.error.as_str(), s.bytes), ("the radio gives finer samples now: the recording ends here", 200));
    assert_eq!((other_radio(&d, auto.clone(), 8).error, other_radio(&d, auto.clone(), 8).bytes), (String::new(), 400));
    // the user chose cs8; a channel is in 16 bits, which is enough for each radio
    for o in [IqRecOptions { format: Some(IqFormat::Cs8), ..auto.clone() }, IqRecOptions { point: IqTapPoint::Channel, ..auto }] {
        assert_eq!(other_radio(&d, o, 0).error, "");
    }
    std::fs::remove_dir_all(d).ok();
}

/// The samples must not go in one format into a file with the name of another.
#[test]
fn a_file_that_cannot_get_its_name_gets_no_samples() {
    let d = tmp("rename");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    r.start(&d.join("rec.cs8"), IqRecOptions { sigmf: false, ..Default::default() }).unwrap();
    std::fs::remove_dir_all(&d).unwrap();
    let t = Tuning { mode: ModeId("am"), center: 7e6, offset: 0.0, source_rate: 384e3, channel_rate: 12e3, dc_shift: 0.0 };
    tap.event(&TapEvent::Iq { samples: &tone(-20.0, 100), tuning: &t }, &mut TapCtx::default());
    r.stop();
    let s = r.stats();
    assert!(s.error.starts_with("cannot rename") && s.path.ends_with("rec.cs8"), "{s:?}");
    assert_eq!(s.bytes, 0);
}
