// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;
use rusty_air_sdr_core::ModeId;

fn tuning(rate: f64) -> Tuning {
    Tuning {
        mode: ModeId("fm"),
        center: 100e6,
        offset: 25e3,
        source_rate: rate,
        channel_rate: 48e3,
        dc_shift: 0.0,
    }
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rusty-air-sdr-iqrec-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn feed(tap: &mut Box<dyn Tap>, t: &Tuning, n: usize, blocks: usize) {
    let x: Vec<Complex32> = (0..n)
        .map(|i| Complex32::new((i as f32 * 0.1).cos() * 0.5, 0.25))
        .collect();
    let mut ctx = TapCtx::default();
    ctx.bits = 8; // an RTL-SDR: Auto keeps cs8
    for _ in 0..blocks {
        tap.event(
            &TapEvent::Iq {
                samples: &x,
                tuning: t,
            },
            &mut ctx,
        );
        tap.event(
            &TapEvent::ChannelIq {
                samples: &x[..n / 10],
                tuning: t,
            },
            &mut ctx,
        );
    }
}

#[test]
fn record_and_read_back_sigmf() {
    let d = tmp("a");
    let p = d.join("rec.cs8");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    let o = IqRecOptions {
        description: "fm".into(),
        hw: "test".into(),
        ..Default::default()
    };
    r.start(&p, o).unwrap();
    let t = tuning(1e6);
    feed(&mut tap, &t, 10_000, 50);
    std::thread::sleep(Duration::from_millis(50));
    r.stop();
    let s = r.stats();
    assert_eq!(s.error, "");
    assert!((s.seconds - 0.5).abs() < 1e-9, "{s:?}");
    // B7: only the SigMF pair, no .cs8 beside it
    assert!(!p.exists());
    let p = d.join("rec.sigmf-data");
    assert_eq!(s.path, p);
    assert_eq!(std::fs::metadata(&p).unwrap().len(), 500_000 * 2);
    let meta = std::fs::read_to_string(d.join("rec.sigmf-meta")).unwrap();
    let m = rusty_air_sdr_source::sigmf::parse_meta(&meta).unwrap();
    assert_eq!(m.format, IqFormat::Cs8);
    assert_eq!(m.rate, Some(1e6));
    assert_eq!(m.center, Some(100e6));
    let v: serde_json::Value = serde_json::from_str(&meta).unwrap();
    assert_eq!(v["global"]["core:hw"], "test");
    assert_eq!(v["annotations"][0]["core:sample_count"], 500_000);
    assert!(v["global"].get("core:dataset").is_none());
    // the IQ reads back
    let raw = std::fs::read(&p).unwrap();
    let mut out = vec![Complex32::default(); 2];
    IqFormat::Cs8.decode(&raw[..4], &mut out);
    assert!((out[0].re - 0.5).abs() < 0.01 && (out[0].im - 0.25).abs() < 0.01);
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn channel_point_and_cap() {
    let d = tmp("b");
    let p = d.join("ch.cf32");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    let o = IqRecOptions {
        format: Some(IqFormat::CF32),
        point: IqTapPoint::Channel,
        sigmf: false,
        max_bytes: 8 * 2500,
        ..Default::default()
    };
    r.start(&p, o).unwrap();
    feed(&mut tap, &tuning(1e6), 10_000, 10); // 10 x 1000 channel samples
    std::thread::sleep(Duration::from_millis(50));
    r.stop();
    let s = r.stats();
    assert!(s.cap_reached);
    assert_eq!(s.rate, 48e3);
    assert_eq!(s.center, 100.025e6);
    assert_eq!(std::fs::metadata(&p).unwrap().len(), 8 * 2500);
    assert!(!d.join("ch.sigmf-meta").exists());
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn rate_change_ends() {
    let d = tmp("c");
    let p = d.join("x.cs16");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    r.start(
        &p,
        IqRecOptions {
            format: Some(IqFormat::CI16),
            sigmf: false,
            ..Default::default()
        },
    )
    .unwrap();
    feed(&mut tap, &tuning(1e6), 100, 2);
    feed(&mut tap, &tuning(2e6), 100, 2);
    // told at once, not at a stop
    until("the error", || !r.active() && r.stats().error.contains("rate"));
    r.stop();
    assert!(r.stats().error.contains("rate"));
    assert_eq!(std::fs::metadata(&p).unwrap().len(), 4 * 200);
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn names_and_patterns() {
    let t = Utc::from_unix(1_791_530_130); // 2026-10-09 07:15:30
    assert_eq!(
        iq_file_name("dvb", 554e6, 10e6, IqFormat::Cs8, "", t),
        "rusty_air_sdr_dvb_554.000MHz_10Msps_20261009-071530.cs8"
    );
    assert_eq!(
        iq_file_name(
            "fm",
            100e6,
            2.4e6,
            IqFormat::CF32,
            "{mode}-{freq}MHz-{rate}Msps {date}/{x}",
            t
        ),
        "fm-100.000MHz-2.4Msps 20261009_{x}.cf32"
    );
    assert_eq!(
        expand_pattern("{khz}{utctime}", "", 7_074_000.0, 0.0, t),
        "7074071530Z"
    );
    assert_eq!(expand_pattern("..{", "", 0.0, 0.0, t), "{");
}

/// B7: a meta file beside a raw file names it; no second data file is made.
#[test]
fn sigmf_beside_raw_makes_no_second_file() {
    let d = tmp("b7");
    std::fs::create_dir_all(&d).unwrap();
    let raw = d.join("clip.cs8");
    std::fs::write(&raw, [0u8; 64]).unwrap();
    let info = SigmfInfo {
        format: Some(IqFormat::Cs8),
        rate: 1e6,
        ..Default::default()
    };
    let meta = write_sigmf_beside(&raw, info).unwrap();
    assert_eq!(meta, d.join("clip.sigmf-meta"));
    assert!(!d.join("clip.sigmf-data").exists());
    let m = rusty_air_sdr_source::sigmf::parse_meta(&std::fs::read_to_string(&meta).unwrap()).unwrap();
    assert_eq!(m.dataset.as_deref(), Some("clip.cs8"));
    assert_eq!(rusty_air_sdr_source::sigmf::find_data(&meta, &m).unwrap(), raw);
    assert_eq!(data_path(&raw, true), d.join("clip.sigmf-data"));
    assert_eq!(data_path(&raw, false), raw);
    std::fs::remove_dir_all(d).ok();
}

/// Waits until `f` holds.
fn until(what: &str, f: impl Fn() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(std::time::Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_running_recording_is_good_at_each_moment() {
    let d = tmp("live");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    r.start(&d.join("live.cs8"), IqRecOptions::default()).unwrap();
    // less than the buffer of the file, and no stop: as when Android ends the app
    feed(&mut tap, &tuning(1e6), 10_000, 3);
    let data = d.join("live.sigmf-data");
    until("the samples are in the file", || std::fs::metadata(&data).is_ok_and(|m| m.len() == 60_000));
    let info = rusty_air_sdr_source::probe(&d.join("live.sigmf-meta"), &Default::default()).unwrap();
    assert_eq!((info.rate, info.center, info.total_samples()), (1e6, 100e6, Some(30_000)));
    assert!(r.active());
    r.stop();
    assert!(!d.join("live.sigmf-meta.part").exists());
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn a_pause_of_the_app_is_told_and_starts_a_capture() {
    use std::sync::atomic::AtomicU64;
    static SLEPT: AtomicU64 = AtomicU64::new(0);
    fn clock() -> Duration {
        crate::pause::now() + Duration::from_secs(SLEPT.load(Ordering::Relaxed))
    }
    let d = tmp("pause");
    let mut r = IqRecorder::new();
    r.clock = clock;
    let mut tap = r.tap();
    r.start(&d.join("p.cs8"), IqRecOptions::default()).unwrap();
    feed(&mut tap, &tuning(1e6), 10_000, 2);
    until("two blocks", || r.stats().seconds > 0.0199);
    assert_eq!(r.stats().paused, 0.0);
    // the jump can fall between two waits of the writer: then it is not seen, so jump until it is
    until("the pause", || {
        SLEPT.fetch_add(49, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(7));
        r.stats().paused > 48.0
    });
    feed(&mut tap, &tuning(1e6), 10_000, 1);
    until("the third block", || r.stats().seconds > 0.0299);
    r.stop();
    assert!(r.stats().paused > 48.0);
    let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(d.join("p.sigmf-meta")).unwrap()).unwrap();
    assert_eq!(meta["captures"].as_array().unwrap().len(), 2, "{meta}");
    assert_eq!(meta["captures"][1]["core:sample_start"], 20_000);
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn a_second_recording_keeps_the_first_and_a_deleted_folder_is_told() {
    let d = tmp("twice");
    let p = d.join("x.cs8");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    let mut paths = Vec::new();
    for _ in 0..2 {
        r.start(&p, IqRecOptions::default()).unwrap();
        feed(&mut tap, &tuning(1e6), 100, 2);
        r.stop();
        paths.push(r.stats().path);
    }
    assert_eq!(paths, [d.join("x.sigmf-data"), d.join("x_2.sigmf-data")]);
    assert!(paths.iter().all(|p| p.metadata().unwrap().len() == 400 && p.with_extension("sigmf-meta").exists()));
    // Windows does not delete an open file
    #[cfg(unix)]
    {
        r.start(&p, IqRecOptions::default()).unwrap();
        feed(&mut tap, &tuning(1e6), 100, 2);
        until("the first block", || r.stats().bytes == 400);
        std::fs::remove_dir_all(&d).unwrap();
        until("the error", || !r.active() && r.stats().error.contains("deleted"));
        r.stop();
        assert!(!paths[0].exists() && !d.exists());
        assert!(r.stats().error.contains("deleted"), "{}", r.stats().error);
    }
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn a_recording_at_its_size_limit_is_complete_and_left_alone() {
    let d = tmp("cap");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    r.start(&d.join("x.cs8"), IqRecOptions { max_bytes: 300, ..Default::default() }).unwrap();
    feed(&mut tap, &tuning(1e6), 100, 3);
    until("the end", || !r.active() && !r.stats().active && r.stats().cap_reached);
    let meta = d.join("x.sigmf-meta");
    until("the meta file", || std::fs::read_to_string(&meta).is_ok_and(|t| t.contains("core:sample_count")));
    // the user takes the pair away before Stop
    std::fs::remove_dir_all(&d).unwrap();
    std::fs::create_dir_all(&d).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    r.stop();
    assert_eq!(r.stats().error, "");
    assert_eq!((r.stats().bytes, meta.exists()), (300, false));
    std::fs::remove_dir_all(d).ok();
}

/// The captures of a meta file: the first sample, the time and the centre.
fn captures(meta: &Path) -> Vec<(u64, String, f64)> {
    let text = std::fs::read_to_string(meta).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let caps = v["captures"].as_array().cloned().unwrap_or_default();
    caps.iter()
        .map(|c| {
            let time = c["core:datetime"].as_str().unwrap_or_default().to_owned();
            (c["core:sample_start"].as_u64().unwrap(), time, c["core:frequency"].as_f64().unwrap())
        })
        .collect()
}

#[test]
fn a_lost_radio_a_lost_block_and_a_new_centre_start_a_capture() {
    use crate::timefmt::iso_ms;
    use std::time::SystemTime;
    let d = tmp("captures");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    r.start(&d.join("x.cs8"), IqRecOptions::default()).unwrap();
    let mut ctx = TapCtx::default();
    // the first samples come some time after the button
    std::thread::sleep(Duration::from_millis(300));
    let mut t = tuning(1e6);
    // when each block was fed: a block of 10 000 samples begins 10 ms before
    let mut fed = Vec::new();
    let mut feed_one = |tap: &mut Box<dyn Tap>, t: &Tuning| {
        let before = SystemTime::now() - Duration::from_millis(11);
        feed(tap, t, 10_000, 1);
        fed.push((iso_ms(before), iso_ms(SystemTime::now())));
    };
    feed_one(&mut tap, &t);
    feed(&mut tap, &t, 10_000, 1);
    // the radio is lost and comes back
    tap.event(&TapEvent::Stopped, &mut ctx);
    std::thread::sleep(Duration::from_millis(400));
    tap.event(&TapEvent::Started, &mut ctx);
    feed_one(&mut tap, &t);
    // the queue is full for one block
    r.shared.queued.fetch_add(QUEUE_BYTES, Ordering::Relaxed);
    feed(&mut tap, &t, 10_000, 1);
    r.shared.queued.fetch_sub(QUEUE_BYTES, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(50));
    feed_one(&mut tap, &t);
    t.center = 101e6;
    feed_one(&mut tap, &t);
    feed(&mut tap, &t, 10_000, 1);
    // a running recording tells it too, soon
    let meta = d.join("x.sigmf-meta");
    until("the meta file has them", || captures(&meta).len() == 4);
    // nothing comes after this: no capture
    tap.event(&TapEvent::Stopped, &mut ctx);
    r.stop();
    assert_eq!((r.stats().error.as_str(), r.stats().dropped), ("", 10_000));
    let caps = captures(&meta);
    let starts: Vec<_> = caps.iter().map(|c| (c.0, c.2)).collect();
    assert_eq!(starts, [(0, 100e6), (20_000, 100e6), (30_000, 100e6), (40_000, 101e6)]);
    for (c, (from, to)) in caps.iter().zip(&fed) {
        assert!(from <= &c.1 && &c.1 <= to, "{from} <= {} <= {to}", c.1);
    }
    assert_eq!(d.join("x.sigmf-data").metadata().unwrap().len(), 2 * 60_000);
    let m = rusty_air_sdr_source::sigmf::parse_meta(&std::fs::read_to_string(&meta).unwrap()).unwrap();
    assert_eq!((m.center, m.sample_start), (Some(100e6), 0));
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn a_capture_has_samples_at_the_size_limit() {
    let d = tmp("capcap");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    r.start(&d.join("x.cs8"), IqRecOptions { max_bytes: 200, ..Default::default() }).unwrap();
    feed(&mut tap, &tuning(1e6), 100, 1);
    let mut t = tuning(1e6);
    t.center = 101e6;
    feed(&mut tap, &t, 100, 1);
    r.stop();
    assert_eq!(captures(&d.join("x.sigmf-meta")).len(), 1);
    std::fs::remove_dir_all(d).ok();
}

/// The engine ends: the recording is complete by itself, so many recorders end at the same time.
#[test]
fn the_last_tap_ends_the_recording() {
    let d = tmp("taps");
    let mut r = IqRecorder::new();
    let (mut old, new) = (r.tap(), r.tap());
    r.start(&d.join("x.cs8"), IqRecOptions::default()).unwrap();
    feed(&mut old, &tuning(1e6), 10_000, 3);
    drop(old);
    std::thread::sleep(Duration::from_millis(60));
    assert!(r.active(), "the tap of the next engine is there");
    drop(new);
    until("the end", || !r.active() && !r.stats().active && r.thread.as_ref().unwrap().is_finished());
    assert_eq!((r.stats().error.as_str(), r.stats().bytes), ("", 60_000));
    let meta = std::fs::read_to_string(d.join("x.sigmf-meta")).unwrap();
    assert!(meta.contains("\"core:sample_count\": 30000"), "{meta}");
    std::fs::remove_dir_all(d).ok();
}

/// The real engine: a source that opens again at once is a break, a tap that somebody else adds is none.
#[test]
fn an_engine_that_opens_its_source_again_starts_a_capture() {
    use rusty_air_sdr_core::SourceKind;
    use rusty_air_sdr_engine::{Command, Engine, EngineConfig};
    let d = tmp("engine");
    let config = |mode: &'static str| SourceKind::TestSignal(ModeId(mode));
    let c = EngineConfig { source: config("fm"), mode: ModeId("fm"), audio: false, ..Default::default() };
    let e = Engine::spawn(c, true);
    let mut r = IqRecorder::new();
    e.add_tap(r.tap()).unwrap();
    until("the engine runs", || e.snapshot().running && e.snapshot().sample_rate > 0.0);
    r.start(&d.join("x.cs8"), IqRecOptions::default()).unwrap();
    let more = || {
        let now = r.stats().seconds;
        until("more samples", || r.stats().seconds > now + 0.2);
    };
    more();
    e.add_tap(IqRecorder::new().tap()).unwrap();
    until("the new tap", || e.snapshot().taps.len() == 2);
    more();
    assert!(e.send(Command::Stop) && e.send(Command::Start));
    more();
    assert!(e.send(Command::SetSource(config("fm"))));
    more();
    drop(e);
    r.stop();
    assert_eq!(r.stats().error, "");
    let caps = captures(&d.join("x.sigmf-meta"));
    assert_eq!(caps.len(), 3, "{caps:?}");
    std::fs::remove_dir_all(d).ok();
}

/// An automatic frequency control moves the channel often: the meta file stays small, and a break is always in it.
#[test]
fn a_channel_that_moves_all_the_time_makes_no_endless_meta_file() {
    let d = tmp("afc");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    r.start(&d.join("x.cs8"), IqRecOptions { point: IqTapPoint::Channel, ..Default::default() }).unwrap();
    let mut t = tuning(1e6);
    let first = t.center + t.offset;
    // steps of 1 Hz: a capture when it is 48 Hz from the last one (0.1 % of the channel's 48 kHz)
    for _ in 0..100 {
        t.offset += 1.0;
        feed(&mut tap, &t, 100, 1);
    }
    r.stop();
    let caps = captures(&d.join("x.sigmf-meta"));
    let at: Vec<_> = caps.iter().map(|c| c.2 - first).collect();
    assert_eq!(at, [1.0, 50.0, 99.0]);
    // big steps for ever, and a break at the end
    r.start(&d.join("y.cs8"), IqRecOptions { point: IqTapPoint::Channel, ..Default::default() }).unwrap();
    for i in 0..5000 {
        t.offset = f64::from(i % 2) * 1000.0;
        feed(&mut tap, &t, 100, 1);
    }
    tap.event(&TapEvent::Started, &mut TapCtx::default());
    feed(&mut tap, &t, 100, 1);
    r.stop();
    let caps = captures(&d.join("y.sigmf-meta"));
    assert_eq!((caps.len(), caps.last().unwrap().0), (1002, 50_000));
    std::fs::remove_dir_all(d).ok();
}

/// A storage that does not answer: the end of the app waits until its deadline, and the file is still closed when it can.
#[test]
fn the_wait_for_the_file_has_an_end() {
    let d = tmp("deadline");
    let mut r = IqRecorder::new();
    let mut tap = r.tap();
    r.start(&d.join("x.cs8"), IqRecOptions::default()).unwrap();
    let shared = r.shared.clone();
    let hold = shared.stats.lock().unwrap(); // the writer stops at its first block
    feed(&mut tap, &tuning(1e6), 10_000, 3);
    let t0 = Instant::now();
    assert!(!r.finish_by(t0 + Duration::from_millis(100)));
    assert!(t0.elapsed() < Duration::from_secs(5));
    drop(hold);
    assert!(r.finish_by(Instant::now() + Duration::from_secs(20)));
    assert_eq!((r.stats().error.as_str(), r.stats().bytes), ("", 60_000));
    assert_eq!(captures(&d.join("x.sigmf-meta")).len(), 1);
    std::fs::remove_dir_all(d).ok();
}

/// More moves than the list of small ones holds: a real retune still gets its capture, at both points.
#[test]
fn a_retune_after_a_thousand_moves_has_its_frequency() {
    let d = tmp("retunes");
    for (name, point) in [("radio", IqTapPoint::Radio), ("channel", IqTapPoint::Channel)] {
        let mut r = IqRecorder::new();
        let mut tap = r.tap();
        r.start(&d.join(format!("{name}.cs8")), IqRecOptions { point, ..Default::default() }).unwrap();
        let mut t = tuning(1e6);
        for _ in 0..1100 {
            t.center += 25e3;
            feed(&mut tap, &t, 100, 1);
        }
        t.center = 433e6;
        feed(&mut tap, &t, 100, 1);
        r.stop();
        let caps = captures(&d.join(format!("{name}.sigmf-meta")));
        let offset = if point == IqTapPoint::Channel { t.offset } else { 0.0 };
        let block = if point == IqTapPoint::Channel { 10 } else { 100 };
        assert_eq!(caps.len(), 1101, "{name}");
        let last = caps.last().unwrap();
        assert_eq!((last.0, last.2), (1100 * block, 433e6 + offset), "{name}");
    }
    std::fs::remove_dir_all(d).ok();
}
