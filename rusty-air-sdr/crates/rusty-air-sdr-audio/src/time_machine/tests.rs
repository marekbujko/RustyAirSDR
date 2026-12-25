// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;
use rusty_air_sdr_core::ModeId;
use rusty_air_sdr_engine::Tuning;

fn tun(center: f64) -> Tuning {
    Tuning {
        mode: ModeId("fm"),
        center,
        offset: 0.0,
        source_rate: 10_000.0,
        channel_rate: 1000.0,
        dc_shift: 0.0,
    }
}

fn block(start: usize, n: usize) -> Vec<Complex32> {
    // a ramp, so the position of each sample can be checked
    (start..start + n)
        .map(|i| Complex32::new(((i % 200) as f32 - 100.0) / 127.0, 0.5))
        .collect()
}

fn feed(tap: &mut Box<dyn Tap>, t: &Tuning, from: usize, n: usize) {
    let mut ctx = TapCtx::default();
    let b = block(from, n);
    tap.event(
        &TapEvent::Iq {
            samples: &b,
            tuning: t,
        },
        &mut ctx,
    );
}

#[test]
fn ring_bounds_and_window() {
    let mut tm = TimeMachine::new();
    // 10 s at 10 kHz is 200 kB; a 16 MB budget holds it all
    assert_eq!(tm.configure(10.0, 10_000.0, 1, 16, 8), 10.0);
    // 1 hour at 10 Msps does not fit in 16 MB: cut to the budget
    let w = tm.configure(3600.0, 10e6, 1, 16, 8);
    assert!((w - 16.0 * 1_048_576.0 / 2.0 / 10e6).abs() < 1e-9);
    assert_eq!(tm.stats().bytes, 16 * 1_048_576);
    // decimation stretches the window; what it gives has 16 bits
    let w4 = tm.configure(3600.0, 10e6, 5, 16, 8);
    assert!((w4 - 2.0 * w).abs() < 1e-9);
    assert_eq!(tm.stats().stored_rate, 2.5e6);
    assert_eq!(tm.configure(0.0, 10e6, 1, 16, 8), 0.0);
    assert!(!tm.stats().enabled);
}

#[test]
fn saves_the_window_around_a_trigger() {
    let d = std::env::temp_dir().join(format!("rusty-air-sdr-tm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(2.0, 10_000.0, 1, 16, 8); // 20 000 samples
    let t = tun(100e6);
    for k in 0..5 {
        feed(&mut tap, &t, k * 10_000, 10_000); // 5 s: the ring wraps
    }
    let s = tm.stats();
    assert_eq!(s.filled_seconds, 2.0);
    let p = d.join("tm.cs8");
    tm.trigger(&p, 1.0, 0.5, 100e6, true).unwrap();
    assert!(tm.trigger(&p, 1.0, 0.5, 100e6, true).is_err()); // busy
    feed(&mut tap, &t, 50_000, 10_000);
    tm.wait();
    let s = tm.stats();
    assert_eq!(s.error, "");
    assert_eq!(s.saves, 1);
    assert_eq!(s.last_seconds, 1.5);
    let raw = std::fs::read(&p).unwrap();
    assert_eq!(raw.len(), 15_000 * 2);
    // the app closes while a save waits for the seconds after the trigger
    let q = d.join("end.cs8");
    tm.trigger(&q, 1.0, 60.0, 100e6, true).unwrap();
    tm.finish();
    let t0 = std::time::Instant::now();
    tm.wait();
    assert!(t0.elapsed().as_secs() < 2);
    assert_eq!((tm.stats().error.as_str(), tm.stats().last_seconds), ("", 1.0));
    assert_eq!(std::fs::metadata(&q).unwrap().len(), 10_000 * 2);
    // the first sample is sample 40 000 of the stream
    let want = block(40_000, 15_000);
    for (i, w) in want.iter().enumerate() {
        assert_eq!(raw[2 * i] as i8, q8(w.re), "sample {i}");
    }
    assert!(d.join("tm.sigmf-meta").exists());
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn retune_forgets_the_history() {
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(2.0, 10_000.0, 1, 16, 8);
    feed(&mut tap, &tun(100e6), 0, 10_000);
    assert_eq!(tm.stats().filled_seconds, 1.0);
    let mut ctx = TapCtx::default();
    tap.event(&TapEvent::Tuned(&tun(101e6)), &mut ctx);
    assert_eq!(tm.stats().filled_seconds, 0.0);
    let p = std::env::temp_dir().join(format!("rusty-air-sdr-tm-none-{}.cs8", std::process::id()));
    assert!(tm.trigger(&p, 5.0, 0.0, 0.0, false).is_err());
    tm.discard();
}

#[test]
fn decimation_averages() {
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(1.0, 10_000.0, 2, 16, 8);
    let mut ctx = TapCtx::default();
    let x = [
        Complex32::new(0.5, -0.5),
        Complex32::new(0.0, f32::NAN),
        Complex32::new(1.0, 1.0),
    ];
    tap.event(
        &TapEvent::Iq {
            samples: &x,
            tuning: &tun(1.0),
        },
        &mut ctx,
    );
    let tap2 = tm.ring().unwrap();
    assert_eq!(tap2.head.load(Ordering::Relaxed), 1);
    // the mean has finer steps than the radio: 16 bits also for an 8-bit radio
    let mut b = Vec::new();
    tap2.get(0, &mut b);
    assert_eq!(b, [q16(0.25).to_le_bytes(), q16(-0.25).to_le_bytes()].concat());
}

/// The clip of a full memory: the radio overwrites its oldest samples before the save thread reads them.
#[test]
fn a_full_memory_loses_only_what_was_overwritten() {
    let d = std::env::temp_dir().join(format!("rusty-air-sdr-tm-full-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(30.0, 10_000.0, 1, 16, 8); // 300 000 samples: less than one block of the save
    let t = tun(100e6);
    for k in 0..31 {
        feed(&mut tap, &t, k * 10_000, 10_000);
    }
    let r = tm.ring().unwrap();
    // the radio is half a second into its next block: 5000 of the oldest samples can be gone
    r.filling.fetch_add(5000, Ordering::Relaxed);
    assert_eq!(r.oldest(), 15_000);
    let p = d.join("full.cs8");
    let before = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    tm.trigger(&p, 30.0, 0.0, 100e6, true).unwrap();
    tm.wait();
    let s = tm.stats();
    assert_eq!((s.error.as_str(), s.last_seconds, s.last_missing), ("", 29.5, 5000));
    let raw = std::fs::read(&p).unwrap();
    assert_eq!(raw.len(), 295_000 * 2);
    for (i, w) in block(15_000, 295_000).iter().enumerate() {
        assert_eq!(raw[2 * i] as i8, q8(w.re), "sample {i}");
    }
    // the metadata has the time of the first sample, not of the button
    let meta = std::fs::read_to_string(d.join("full.sigmf-meta")).unwrap();
    let time = |s: i64| crate::timefmt::Utc::from_unix(before - s).iso().replace('Z', ".");
    assert!((28..=31).any(|s| meta.contains(&time(s))), "{meta} {}", time(30));
    std::fs::remove_dir_all(d).ok();
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rusty-air-sdr-tm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// The file has the samples `from..from + n` of the ramp.
fn has(p: &Path, from: usize, n: usize) {
    let raw = std::fs::read(p).unwrap();
    assert_eq!(raw.len(), 2 * n);
    assert!(block(from, n).iter().enumerate().all(|(i, w)| raw[2 * i] as i8 == q8(w.re)));
}

/// Waits until the save has written what came.
fn until_saved(tm: &TimeMachine, pct: f64) {
    let end = Instant::now() + Duration::from_secs(10);
    while tm.stats().save_pct < pct {
        assert!(Instant::now() < end, "{:?}", tm.stats());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_clip_ends_where_the_frequency_changes() {
    let d = dir("retune");
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(4.0, 10_000.0, 1, 16, 8);
    feed(&mut tap, &tun(100e6), 0, 10_000);
    let p = d.join("a.cs8");
    tm.trigger(&p, 1.0, 1.0, 100e6, true).unwrap();
    feed(&mut tap, &tun(100e6), 10_000, 5000);
    feed(&mut tap, &tun(101e6), 0, 10_000);
    tm.wait();
    let s = tm.stats();
    assert_eq!((s.saves, s.last_seconds), (1, 1.5));
    assert_eq!((s.error.as_str(), s.early), ("", Some("the frequency or the sample rate changed")));
    has(&p, 0, 15_000);
    let meta = std::fs::read_to_string(d.join("a.sigmf-meta")).unwrap();
    assert!(meta.contains("\"core:sample_count\": 15000"), "{meta}");
    // the next clip is of the new frequency only, and whole
    let q = d.join("b.cs8");
    tm.trigger(&q, 5.0, 0.0, 101e6, true).unwrap();
    tm.wait();
    assert_eq!((tm.stats().error.as_str(), tm.stats().last_seconds), ("", 1.0));
    has(&q, 0, 10_000);
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn a_clip_stays_when_the_rate_changes_or_rewind_goes_off() {
    let d = dir("rate");
    for off in [false, true] {
        let mut tm = TimeMachine::new();
        let mut tap = tm.tap();
        tm.configure(4.0, 10_000.0, 1, 16, 8);
        feed(&mut tap, &tun(100e6), 0, 10_000);
        let p = d.join(format!("{off}.cs8"));
        tm.trigger(&p, 1.0, 60.0, 100e6, true).unwrap();
        if off {
            tm.off();
        } else {
            let mut t = tun(100e6);
            t.source_rate = 20_000.0;
            feed(&mut tap, &t, 0, 10_000);
            tm.configure(4.0, 20_000.0, 1, 16, 8);
            feed(&mut tap, &t, 0, 10_000);
        }
        tm.wait();
        let s = tm.stats();
        assert_eq!((s.saves, s.last_seconds, s.saving), (1, 1.0, false), "{}", s.error);
        assert!(s.error.is_empty() && s.early.is_some(), "{}", s.error);
        has(&p, 0, 10_000);
        assert!(p.with_extension("sigmf-meta").exists());
    }
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn discard_and_the_end_of_the_app_keep_a_clip_that_runs() {
    let d = dir("discard");
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(4.0, 10_000.0, 1, 16, 8);
    feed(&mut tap, &tun(100e6), 0, 10_000);
    let p = d.join("a.cs8");
    tm.trigger(&p, 1.0, 0.5, 100e6, true).unwrap();
    tm.discard();
    assert_eq!(tm.stats().filled_seconds, 0.0);
    feed(&mut tap, &tun(100e6), 10_000, 5000);
    tm.wait();
    assert_eq!((tm.stats().error.as_str(), tm.stats().last_seconds), ("", 1.5));
    has(&p, 0, 15_000);
    let q = d.join("b.cs8");
    tm.trigger(&q, 0.5, 60.0, 100e6, true).unwrap();
    drop(tm);
    has(&q, 10_000, 5000);
    assert!(q.with_extension("sigmf-meta").exists());
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn a_retune_leaves_no_half_sample() {
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(1.0, 10_000.0, 4, 16, 8);
    let mut ctx = TapCtx::default();
    let mut give = |center: f64, v: f32, n: usize| {
        let x = vec![Complex32::new(v, 0.0); n];
        tap.event(&TapEvent::Iq { samples: &x, tuning: &tun(center) }, &mut ctx);
    };
    give(100e6, 1.0, 3);
    give(101e6, 0.25, 4);
    let r = tm.ring().unwrap();
    assert_eq!(r.head.load(Ordering::Relaxed), 1);
    let mut b = Vec::new();
    r.get(0, &mut b);
    assert_eq!(b[..2], q16(0.25).to_le_bytes());
}

/// The library lists a pair by its meta file, and keeps notes by that name: it is there from the start.
#[test]
fn a_running_clip_has_its_meta_file_and_a_failed_one_leaves_nothing() {
    let d = dir("first");
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(4.0, 10_000.0, 1, 16, 8);
    feed(&mut tap, &tun(100e6), 0, 10_000);
    let p = d.join("a.cs8");
    tm.trigger(&p, 1.0, 1.0, 100e6, true).unwrap();
    until_saved(&tm, 50.0);
    let meta = std::fs::read_to_string(p.with_extension("sigmf-meta")).expect("the meta file of a running clip");
    let m = rusty_air_sdr_source::sigmf::parse_meta(&meta).unwrap();
    assert_eq!((m.rate, m.center, m.dataset.as_deref()), (Some(10_000.0), Some(100e6), Some("a.cs8")));
    tm.finish();
    tm.wait();
    // no samples: the frequency changed before the first one
    let q = d.join("b.cs8");
    tm.trigger(&q, 0.0, 1.0, 100e6, true).unwrap();
    feed(&mut tap, &tun(101e6), 0, 10_000);
    tm.wait();
    assert!(!tm.stats().error.is_empty());
    // the data file cannot be made
    let r = d.join("c.cs8");
    std::fs::create_dir_all(&r).unwrap();
    super::save::save(tm.shared.clone(), tm.ring().unwrap(), r.clone(), 0, 100, 101e6, true);
    assert!(tm.stats().error.contains("cannot create"), "{}", tm.stats().error);
    std::fs::remove_dir(&r).unwrap();
    let mut left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["a.cs8", "a.sigmf-meta"]);
    std::fs::remove_dir_all(d).ok();
}

/// The engine ends: the clip is complete by itself.
#[test]
fn a_clip_does_not_wait_when_its_tap_is_gone() {
    let d = dir("tap");
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(4.0, 10_000.0, 1, 16, 8);
    feed(&mut tap, &tun(100e6), 0, 10_000);
    let p = d.join("a.cs8");
    tm.trigger(&p, 1.0, 60.0, 100e6, true).unwrap();
    let t0 = Instant::now();
    drop(tap);
    tm.wait();
    assert!(t0.elapsed() < Duration::from_secs(2));
    has(&p, 0, 10_000);
    std::fs::remove_dir_all(d).ok();
}

/// Two clips in one second: the second one leaves the first alone, also when it fails.
#[test]
fn a_clip_leaves_an_earlier_one_of_the_same_name_alone() {
    let d = dir("names");
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(4.0, 10_000.0, 1, 16, 8);
    feed(&mut tap, &tun(100e6), 0, 10_000);
    let p = d.join("a.cs8");
    tm.trigger(&p, 1.0, 0.0, 100e6, true).unwrap();
    tm.wait();
    let meta = std::fs::read(p.with_extension("sigmf-meta")).unwrap();
    // fails: no samples before the frequency changes
    tm.trigger(&p, 0.0, 1.0, 100e6, true).unwrap();
    feed(&mut tap, &tun(101e6), 0, 5000);
    tm.wait();
    assert!(!tm.stats().error.is_empty());
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
    tm.trigger(&p, 1.0, 0.0, 101e6, true).unwrap();
    tm.wait();
    assert_eq!((tm.stats().error.as_str(), tm.stats().last_path), ("", d.join("a_2.cs8")));
    has(&d.join("a_2.cs8"), 0, 5000);
    has(&p, 0, 10_000);
    assert_eq!(std::fs::read(p.with_extension("sigmf-meta")).unwrap(), meta);
    assert!(d.join("a_2.sigmf-meta").exists());
    std::fs::remove_dir_all(d).ok();
}

/// The radio is lost and comes back at the same frequency: the two parts have not one time.
#[test]
fn a_clip_and_the_history_end_where_the_radio_stops() {
    let d = dir("lost");
    let mut ctx = TapCtx::default();
    // with a stop between, or a source that opens again at once
    for stop in [true, false] {
        let mut tm = TimeMachine::new();
        let mut tap = tm.tap();
        tm.configure(4.0, 10_000.0, 1, 16, 8);
        feed(&mut tap, &tun(100e6), 0, 10_000);
        let p = d.join(format!("{stop}.cs8"));
        tm.trigger(&p, 1.0, 60.0, 100e6, true).unwrap();
        if stop {
            tap.event(&TapEvent::Stopped, &mut ctx);
            tm.wait();
            assert_eq!(tm.stats().filled_seconds, 1.0, "what is in memory can still be saved");
        }
        tap.event(&TapEvent::Started, &mut ctx);
        assert_eq!(tm.stats().filled_seconds, 0.0);
        feed(&mut tap, &tun(100e6), 500, 10_000);
        tm.wait();
        let s = tm.stats();
        assert_eq!((s.saves, s.last_seconds), (1, 1.0));
        assert_eq!((s.error.as_str(), s.early), ("", Some("the radio stopped or was opened again")));
        has(&p, 0, 10_000);
    }
    // an engine that starts again: its tap goes, and another one comes
    let mut tm = TimeMachine::new();
    let mut tap = tm.tap();
    tm.configure(4.0, 10_000.0, 1, 16, 8);
    feed(&mut tap, &tun(100e6), 0, 10_000);
    tm.trigger(&d.join("engine.cs8"), 1.0, 60.0, 100e6, true).unwrap();
    drop(tap);
    let mut tap = tm.tap();
    feed(&mut tap, &tun(100e6), 500, 10_000);
    tm.wait();
    assert_eq!((tm.stats().error.as_str(), tm.stats().early), ("", Some("the radio stopped or was opened again")));
    has(&d.join("engine.cs8"), 0, 10_000);
    std::fs::remove_dir_all(d).ok();
}
