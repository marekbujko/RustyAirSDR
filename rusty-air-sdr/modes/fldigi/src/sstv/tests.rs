// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
use super::*;
use crate::common::testutil::{Opt, abuse, run};
use rusty_air_sdr_core::Receiver;

/// Mean absolute error per channel between the last finished picture and the test picture (`grey`: compare luminance).
fn picture_error(out: &[RxOutput], mode: usize, grey: bool) -> Option<(f64, String)> {
    let sp = &table()[mode];
    let im = out
        .iter()
        .flat_map(|o| o.images.iter())
        .rfind(|i| !i.partial)?;
    assert_eq!(
        (im.width as usize, im.height as usize),
        (sp.width, sp.height)
    );
    let want = test_picture(sp.width, sp.height);
    let (mut e, mut n) = (0.0, 0usize);
    // skip the first and last rows: the receiver may start a line late
    for y in 4..sp.height - 4 {
        for x in 0..sp.width {
            let i = y * sp.width + x;
            let (a, b) = (&im.rgba[i * 4..i * 4 + 3], &want[i * 3..i * 3 + 3]);
            if grey {
                let l = |p: &[u8]| 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64;
                e += (l(a) - l(b)).abs();
                n += 1;
            } else {
                for c in 0..3 {
                    e += (a[c] as f64 - b[c] as f64).abs();
                    n += 1;
                }
            }
        }
    }
    let summary = out
        .iter()
        .flat_map(|o| o.decodes.iter())
        .map(|d| d.summary.clone())
        .collect::<Vec<_>>()
        .join(" | ");
    Some((e / n as f64, summary))
}

#[test]
fn robot36_vis_noise() {
    let mut g = SstvGen::new(0, true, 0.0, 0.0);
    let mut rx = SstvReceiver::new();
    let r = run(
        &mut g,
        &mut rx,
        &Opt {
            seconds: 39.0,
            snr_db: Some(10.0),
            ..Default::default()
        },
    );
    let (err, sum) = picture_error(&r.out, 0, false).expect("no picture");
    assert!(sum.contains("Robot 36"), "{sum}");
    assert!(err < 20.0, "error {err}: {sum}");
    let d = r.out.iter().flat_map(|o| o.decodes.iter()).next().unwrap();
    assert!(
        d.fields.iter().any(|(k, v)| k == "vis" && v == "8"),
        "{:?}",
        d.fields
    );
    assert!(
        r.out
            .iter()
            .flat_map(|o| o.images.iter())
            .filter(|i| i.partial)
            .count()
            > 20
    );
    assert_eq!(r.out.iter().map(|o| o.decodes.len()).sum::<usize>(), 1);
}

#[test]
fn robot12_offset_clock_no_vis() {
    // no VIS header: the picture starts from the sync pulses; 60 Hz off and a 300 ppm clock error
    let mut g = SstvGen::new(15, false, 60.0, 300.0);
    let mut rx = SstvReceiver::new();
    let r = run(
        &mut g,
        &mut rx,
        &Opt {
            seconds: 16.0,
            snr_db: Some(15.0),
            ..Default::default()
        },
    );
    let (err, sum) = picture_error(&r.out, 15, true).expect("no picture");
    assert!(sum.contains("Robot 12 B&W"), "{sum}");
    assert!(err < 25.0, "error {err}: {sum}");
}

#[test]
fn martin_m1_vis_offset() {
    let mut g = SstvGen::new(2, true, -40.0, 100.0);
    let mut rx = SstvReceiver::new();
    let r = run(
        &mut g,
        &mut rx,
        &Opt {
            seconds: 117.0,
            snr_db: Some(12.0),
            ..Default::default()
        },
    );
    let (err, sum) = picture_error(&r.out, 2, false).expect("no picture");
    assert!(sum.contains("Martin M1"), "{sum}");
    assert!(err < 20.0, "error {err}: {sum}");
}

#[test]
fn block_sizes() {
    let mut sums = Vec::new();
    for block in [1, 37, 4096] {
        let mut g = SstvGen::new(14, true, 0.0, 0.0);
        let mut rx = SstvReceiver::new();
        let r = run(
            &mut g,
            &mut rx,
            &Opt {
                seconds: 10.5,
                snr_db: Some(15.0),
                block,
                ..Default::default()
            },
        );
        let (err, sum) = picture_error(&r.out, 14, true).expect("no picture");
        assert!(err < 25.0, "block {block}: error {err}");
        sums.push(sum);
    }
    assert_eq!(sums[0], sums[1]);
    assert_eq!(sums[0], sums[2]);
}

#[test]
fn bad_input_and_noise() {
    let mut rx = SstvReceiver::new();
    abuse(&mut rx);
    struct Silent;
    impl Generator for Silent {
        fn mode(&self) -> ModeId {
            ID
        }
        fn generate(&mut self, out: &mut [Complex32]) {
            out.fill(Complex32::default());
        }
    }
    let mut rx = SstvReceiver::new();
    let r = run(
        &mut Silent,
        &mut rx,
        &Opt {
            seconds: 30.0,
            snr_db: Some(0.0),
            ..Default::default()
        },
    );
    assert_eq!(r.out.iter().map(|o| o.decodes.len()).sum::<usize>(), 0);
    assert!(rx.set_param("noise_filter", "false").is_ok());
    assert!(rx.set_param("noise_filter", "x").is_err());
}

#[test]
fn tuned_beside_the_signal_no_vis() {
    // 250 Hz off either way: the sync pulses are at 1450 or 950 Hz, black at 1750 or 1250 Hz
    for off in [250.0, -250.0, 180.0, -120.0] {
        let mut g = SstvGen::new(15, false, off, 0.0);
        let mut rx = SstvReceiver::new();
        let r = run(
            &mut g,
            &mut rx,
            &Opt {
                seconds: 16.0,
                snr_db: Some(15.0),
                ..Default::default()
            },
        );
        let (err, sum) =
            picture_error(&r.out, 15, true).unwrap_or_else(|| panic!("no picture at {off} Hz"));
        assert!(sum.contains("Robot 12 B&W"), "{off} Hz: {sum}");
        assert!(err < 25.0, "{off} Hz: error {err}: {sum}");
        let d = r.out.iter().flat_map(|o| o.decodes.iter()).next().unwrap();
        let got: f64 = d
            .fields
            .iter()
            .find(|(k, _)| k == "offset_hz")
            .unwrap()
            .1
            .parse()
            .unwrap();
        assert!((got - off).abs() < 25.0, "{off} Hz: measured {got}");
    }
}

#[test]
fn samples_lost_on_the_way() {
    // a receiver or a recording that drops samples: the lines come 5 ms and then 11 ms early, and 8 ms late
    for mode in [15, 4] {
        let sp = &table()[mode];
        let secs = sp.total_lines as f64 * sp.line_ms / 1e3 + 3.0;
        let mut g = SstvGen::new(mode, false, 30.0, 0.0);
        let mut iq = vec![Complex32::default(); (secs * 12000.0) as usize];
        g.generate(&mut iq);
        let at = |part: f64| (part * sp.total_lines as f64 * sp.line_ms * 12.0) as usize;
        iq.drain(at(0.7)..at(0.7) + 132);
        let quiet = vec![Complex32::default(); 96];
        iq.splice(at(0.45)..at(0.45), quiet);
        iq.drain(at(0.2)..at(0.2) + 60);
        let mut rx = SstvReceiver::new();
        let mut out = Vec::new();
        for c in iq.chunks(4096) {
            let mut o = RxOutput::default();
            rx.process(c, &mut o);
            out.push(o);
        }
        let decodes: Vec<_> = out.iter().flat_map(|o| o.decodes.iter()).collect();
        assert_eq!(
            decodes.len(),
            1,
            "{}: {:?}",
            sp.name,
            decodes.iter().map(|d| &d.summary).collect::<Vec<_>>()
        );
        // one picture, complete; the few lines at each jump are displaced, the rest is in place
        let (err, sum) = picture_error(&out, mode, true).expect("no complete picture");
        assert!(
            sum.contains(&format!("{} of {} lines", sp.height, sp.height)),
            "{sum}"
        );
        assert!(err < 12.0, "{}: error {err}", sp.name);
    }
}

#[test]
fn a_picture_that_stops_half_way_ends() {
    // the transmitter goes off after 5 of 12 seconds; noise goes on
    struct Stops(SstvGen, usize);
    impl Generator for Stops {
        fn mode(&self) -> ModeId {
            ID
        }
        fn generate(&mut self, out: &mut [Complex32]) {
            self.0.generate(out);
            let on = self.1.min(out.len());
            out[on..].fill(Complex32::default());
            self.1 -= on;
        }
    }
    let mut g = Stops(SstvGen::new(15, false, 0.0, 0.0), 5 * 12000);
    let mut rx = SstvReceiver::new();
    let r = run(
        &mut g,
        &mut rx,
        &Opt {
            seconds: 12.0,
            snr_db: Some(15.0),
            ..Default::default()
        },
    );
    let sums: Vec<_> = r
        .out
        .iter()
        .flat_map(|o| o.decodes.iter())
        .map(|d| d.summary.clone())
        .collect();
    assert_eq!(sums.len(), 1, "{sums:?}");
    assert!(sums[0].contains("(cut off)"), "{sums:?}");
    // the last image is not shown as "receiving" any more
    let last = r
        .out
        .iter()
        .flat_map(|o| o.images.iter())
        .next_back()
        .unwrap();
    assert!(
        !last.partial && last.title.contains("cut off"),
        "{}",
        last.title
    );
    assert!(!rx.status().locked);
}

/// The summaries of the pictures in `iq`.
fn pictures(iq: &[Complex32]) -> Vec<String> {
    let mut rx = SstvReceiver::new();
    let mut v = Vec::new();
    for c in iq.chunks(4096) {
        let mut o = RxOutput::default();
        rx.process(c, &mut o);
        v.extend(o.decodes.into_iter().map(|d| d.summary));
    }
    v
}

#[test]
fn the_next_picture_is_received_without_its_header() {
    // tuned too far off for the VIS header, two pictures with the usual pause between them; Robot 36, Scottie DX (the
    // longest lines) and PD50 (two picture lines in one)
    for mode in [0, 6, 7] {
        let sp = &table()[mode];
        let secs = 2.0 * (sp.total_lines as f64 * sp.line_ms + 2810.0) / 1e3 + 1.0;
        let mut g = SstvGen::new(mode, true, -200.0, 0.0);
        let mut iq = vec![Complex32::default(); (secs * 12000.0) as usize];
        g.generate(&mut iq);
        let v = pictures(&iq);
        let whole = format!("{} of {} lines", sp.height, sp.height);
        assert!(
            v.len() == 2 && v.iter().all(|s| s.ends_with(&whole)),
            "{}: {v:?}",
            sp.name
        );
    }
}

#[test]
fn lines_that_go_on_after_a_picture_are_not_a_new_one() {
    // the lines of the second picture follow the first without any pause, and three of them are lost
    let sp = &table()[15];
    let image = (sp.total_lines as f64 * sp.line_ms * 12.0) as usize;
    let lead = (LEAD_MS * 12.0) as usize;
    let mut g = SstvGen::new(15, false, 0.0, 0.0);
    let mut iq = vec![Complex32::default(); lead + image + 12000];
    g.generate(&mut iq);
    let lines = iq[lead..lead + image].to_vec();
    iq.splice(lead + image..lead + image, lines);
    let lost = lead + image + 40 * 1200;
    iq[lost..lost + 3 * 1200].fill(Complex32::default());
    let v = pictures(&iq);
    assert_eq!(v.len(), 1, "{v:?}");
}

/// Robot 36 with its header, 12 s of it, then `then` and 8 s more; all images and decodes.
fn interrupted(then: impl Fn(&mut SstvReceiver), shift: f64) -> RxOutput {
    let mut rx = SstvReceiver::new();
    rx.set_tuning(14.230e6, 0.0);
    let mut iq = vec![Complex32::default(); 20 * 12000];
    SstvGen::default().generate(&mut iq);
    let mut all = RxOutput::default();
    let mut seed = 1u32;
    for (n, c) in iq.chunks_mut(1200).enumerate() {
        if n == 120 {
            then(&mut rx);
        }
        if n >= 120 {
            for (k, s) in c.iter_mut().enumerate() {
                let a = -2.0 * PI * shift * (n * 1200 + k) as f64 / 12000.0;
                *s *= Complex32::from_polar(1.0, a as f32);
            }
        }
        // some noise, so that what leaks through the filter is not received
        for s in c.iter_mut() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *s += Complex32::from_polar(0.01, (seed >> 16) as f32);
        }
        let mut o = RxOutput::default();
        rx.process(c, &mut o);
        all.images.append(&mut o.images);
        all.decodes.append(&mut o.decodes);
    }
    let mut o = rx.flush();
    all.images.append(&mut o.images);
    all.decodes.append(&mut o.decodes);
    all
}

fn retune(rx: &mut SstvReceiver, hz: f64) {
    rx.reset(); // a jump resets before the new frequency is known
    rx.set_tuning(14.230e6, hz);
}

#[test]
fn a_hand_tune_keeps_only_a_picture_still_in_reach() {
    // A drag tells the frequency first, then calls moved when it rests.
    for hz in [100.0, 550.0] {
        let out = interrupted(|rx| {
            rx.set_tuning(14.230e6, hz);
            rx.moved();
        }, hz);
        let first = out.decodes.first().unwrap();
        let lines = first.fields.iter().find(|(k, _)| k == "lines").unwrap().1.parse::<usize>().unwrap();
        // Robot 36 takes 150 ms per line. The drag is at 12 s and the final flush at 20 s.
        assert_eq!(lines > 95, hz == 100.0, "{hz} Hz: {lines} lines");
    }
}

#[test]
fn a_small_correction_keeps_the_picture() {
    for hz in [100.0, -200.0] {
        let all = interrupted(|rx| retune(rx, hz), hz);
        let v: Vec<_> = all.decodes.iter().map(|d| &d.summary).collect();
        assert_eq!(v.len(), 1, "{hz}: {v:?}"); // of the flush: 12 + 8 s
        let last = all.images.last().unwrap();
        assert!(
            !last.partial && last.title.contains(", cut off ("),
            "{}",
            last.title
        );
        // the colour bars after the move are the ones of before
        let want = test_picture(320, 240);
        let row = 100 * 320;
        let err: i32 = (0..320)
            .map(|x| {
                (i32::from(last.rgba[(row + x) * 4 + 1]) - i32::from(want[(row + x) * 3 + 1])).abs()
            })
            .sum();
        assert!(err / 320 < 30, "{hz}: error {}", err / 320);
    }
}

#[test]
fn tuning_away_and_the_end_finish_the_picture() {
    let away = interrupted(|rx| retune(rx, 3000.0), 3000.0);
    let reset = interrupted(Receiver::reset, 0.0);
    for all in [&away, &reset] {
        let first = all.decodes.first().expect("the part so far");
        assert!(first.summary.contains("(cut off)"), "{}", first.summary);
        let im = all.images.iter().rfind(|i| i.key == "sstv-1").unwrap();
        assert!(!im.partial, "{}", im.title);
    }
    let v: Vec<_> = away.decodes.iter().map(|d| &d.summary).collect();
    assert_eq!(v.len(), 1, "{v:?}");
}
