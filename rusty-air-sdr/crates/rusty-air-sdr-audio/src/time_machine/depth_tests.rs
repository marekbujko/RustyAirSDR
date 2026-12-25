// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! 8 or 16 bits in the ring and in its clips.

use super::*;
use rusty_air_sdr_core::ModeId;
use rusty_air_sdr_engine::Tuning;

const RATE: f64 = 384e3;

fn feed(tap: &mut Box<dyn Tap>, x: &[Complex32]) {
    let t = Tuning { mode: ModeId("am"), center: 7e6, offset: 0.0, source_rate: RATE, channel_rate: 12e3, dc_shift: 0.0 };
    tap.event(&TapEvent::Iq { samples: x, tuning: &t }, &mut TapCtx::default());
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rusty-air-sdr-tmdepth-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// A slow tone of `db` dBFS: the mean of 8 samples keeps it.
fn tone(db: f32, n: usize) -> Vec<Complex32> {
    let a = 10f32.powf(db / 20.0);
    (0..n).map(|i| Complex32::from_polar(a, i as f32 * 0.01)).collect()
}

#[test]
fn a_weak_tone_survives_rewind_at_each_rate() {
    let d = dir("weak");
    for (bits, decimate) in [(0, 1), (0, 8), (16, 1), (8, 8)] {
        let mut tm = TimeMachine::new();
        let mut tap = tm.tap();
        tm.configure(1.0, RATE, decimate, 16, bits);
        feed(&mut tap, &tone(-70.0, 80_000));
        let s = tm.stats();
        assert_eq!((s.format, s.bytes), (Some(IqFormat::CI16), 4 * 384_000 / u64::from(decimate)));
        let p = d.join(format!("{bits}-{decimate}.cs16"));
        tm.trigger(&p, 1.0, 0.0, 7e6, true).unwrap();
        tm.wait();
        let s = tm.stats();
        assert_eq!((s.error.as_str(), s.empty), ("", None));
        assert_eq!(s.last_seconds, 80_000.0 / RATE);
        // as the app opens it
        let info = rusty_air_sdr_source::probe(&p.with_extension("sigmf-meta"), &Default::default()).unwrap();
        assert_eq!((info.format, info.data_path.clone()), (IqFormat::CI16, p));
        assert_eq!((info.rate, info.total_samples()), (RATE / f64::from(decimate), Some(80_000 / u64::from(decimate))));
        let raw = std::fs::read(&info.data_path).unwrap();
        let mut y = vec![Complex32::default(); raw.len() / 4];
        IqFormat::CI16.decode(&raw, &mut y);
        let level = 10.0 * (y.iter().map(|v| v.norm_sqr()).sum::<f32>() / y.len() as f32).log10();
        assert!((level + 70.0).abs() < 0.5, "1/{decimate}: {level} dBFS");
    }
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn an_8_bit_radio_keeps_the_long_memory() {
    let mut tm = TimeMachine::new();
    let w8 = tm.configure(3600.0, 2.4e6, 1, 64, 8);
    assert_eq!((tm.stats().format, tm.stats().bytes), (Some(IqFormat::Cs8), 64 << 20));
    let w16 = tm.configure(3600.0, 2.4e6, 1, 64, 0);
    assert_eq!((tm.stats().format, tm.stats().bytes), (Some(IqFormat::CI16), 64 << 20), "the same memory");
    assert!((w8 - 2.0 * w16).abs() < 1e-6);
}

/// Another radio: the ring is made again, and the clip that runs is kept as it began.
#[test]
fn a_clip_stays_when_the_ring_gets_other_bits() {
    let d = dir("bits");
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(1.0, RATE, 1, 16, 8);
    feed(&mut tap, &tone(-20.0, 10_000));
    let p = d.join("a.cs8");
    tm.trigger(&p, 1.0, 5.0, 7e6, true).unwrap();
    tm.configure(1.0, RATE, 1, 16, 0);
    feed(&mut tap, &tone(-20.0, 10_000));
    tm.wait();
    assert_eq!((tm.stats().error.as_str(), tm.stats().early), ("", Some("a Rewind setting changed")));
    assert_eq!(p.metadata().unwrap().len(), 20_000);
    let info = rusty_air_sdr_source::probe(&p.with_extension("sigmf-meta"), &Default::default()).unwrap();
    assert_eq!(info.format, IqFormat::Cs8);
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn an_empty_clip_says_why() {
    let d = dir("empty");
    for (bits, db, want) in [
        (0, None, Some("The source gave only zeros.")),
        (8, Some(-60.0), Some("This signal is too weak for cs8, so the file is almost empty. Raise the gain.")),
        (0, Some(-60.0), None),
    ] {
        let mut tm = TimeMachine::new();
        let mut tap = tm.tap();
        tm.configure(1.0, RATE, 1, 16, bits);
        feed(&mut tap, &db.map_or_else(|| vec![Complex32::default(); 1000], |db| tone(db, 1000)));
        tm.trigger(&d.join("a"), 1.0, 0.0, 7e6, false).unwrap();
        tm.wait();
        assert_eq!(tm.stats().empty.map(|e| e.to_string()).as_deref(), want);
    }
    std::fs::remove_dir_all(d).ok();
}

/// A cu8 radio without a signal goes between its two middle values.
#[test]
fn the_smallest_steps_of_an_8_bit_radio_are_in_the_clip() {
    let d = dir("steps");
    let mut x = vec![Complex32::default(); 1000];
    let bytes: Vec<u8> = (0..2000u32).map(|i| 127 + (i / 3 % 2) as u8).collect();
    IqFormat::Cu8.decode(&bytes, &mut x);
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(1.0, RATE, 1, 16, 8);
    feed(&mut tap, &x);
    tm.trigger(&d.join("a.cs8"), 1.0, 0.0, 7e6, false).unwrap();
    tm.wait();
    let raw = std::fs::read(tm.stats().last_path).unwrap();
    let same = raw.iter().zip(&bytes).filter(|(r, b)| (**r as i8 > 0) == (**b == 128)).count();
    assert_eq!((same, tm.stats().empty), (2000, None));
    assert_eq!((q8(1.0), q8(-1.0)), (127, -128));
    std::fs::remove_dir_all(d).ok();
}

/// The memory is not empty, but the seconds of the clip are.
#[test]
fn a_clip_of_zeros_says_so_also_when_samples_came_around_it() {
    let d = dir("zeros");
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(1.0, RATE, 1, 16, 8);
    feed(&mut tap, &tone(-20.0, 10_000));
    let mut x = vec![Complex32::default(); 100_000];
    x.extend(tone(-60.0, 10_000));
    feed(&mut tap, &x);
    let r = tm.ring().unwrap();
    let clip = |name: &str, start, end| {
        r.cut.store(u64::MAX, Ordering::Relaxed);
        save::save(tm.shared.clone(), r.clone(), d.join(name), start, end, 7e6, false);
        tm.stats().empty.map(|e| e.to_string())
    };
    std::fs::create_dir_all(&d).unwrap();
    assert_eq!(clip("zeros", 20_000, 100_000).as_deref(), Some("The source gave only zeros."));
    let weak = "This signal is too weak for cs8, so the file is almost empty. Raise the gain.";
    assert_eq!(clip("weak", 20_000, 120_000).as_deref(), Some(weak));
    assert_eq!(clip("good", 0, 120_000), None);
    std::fs::remove_dir_all(d).ok();
}
