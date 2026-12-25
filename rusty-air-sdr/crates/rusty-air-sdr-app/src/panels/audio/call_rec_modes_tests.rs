// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Record each call with the receivers and the test signals of the digital voice modes: each file holds its own call.

use super::call_file::MAIN;
use super::call_rec_tests::{FREQ, Rig, wavs};
use rusty_air_sdr_audio::read_wav;
use rusty_air_sdr_core::codec::{SpeechCodecs, SpeechDecoder, install_local};
use rusty_air_sdr_core::{Complex32, RxOutput};
use rusty_air_sdr_modes::registry;
use std::sync::Arc;

/// A codec for `ambe` and `ysf`: 20 ms of sound per frame, as loud as the frame is long (1000 per byte).
struct ByLength;

impl SpeechDecoder for ByLength {
    fn sample_rate(&self) -> u32 {
        8000
    }
    fn decode(&mut self, coded: &[u8]) -> Vec<i16> {
        vec![1000 * coded.len() as i16; 160]
    }
}

impl SpeechCodecs for ByLength {
    fn decoder(&self, id: &str) -> Option<Box<dyn SpeechDecoder>> {
        self.available(id).then(|| Box::new(ByLength) as _)
    }
    fn available(&self, id: &str) -> bool {
        matches!(id, "ambe" | "ysf")
    }
}

/// Plays `secs` of the test signal of `mode` to its receiver, a window frame each 50 ms of signal. The tap has the sound
/// before the window reads the decodes. Gives the file name, the seconds and the peak of each saved call.
fn record(mode: &str, secs: f64) -> (Rig, Vec<(String, f64, i32)>) {
    record_tuned(mode, secs, None)
}

/// [`record`], and at `step` seconds the user moves the dial by 100 Hz: the receiver ends its call and begins again.
fn record_tuned(mode: &str, secs: f64, step: Option<f64>) -> (Rig, Vec<(String, f64, i32)>) {
    let _codecs = install_local(Arc::new(ByLength));
    let def = registry::all().iter().find(|d| d.info.id.0 == mode).expect("the mode");
    let mut signal = (def.generator.expect("a test signal"))();
    let mut rx = (def.receiver)();
    let mut r = Rig::new(&format!("{mode}{}", step.is_some()));
    r.calls.take(&[], true, Some(def.info.id), FREQ);
    let mut buf = vec![Complex32::default(); (def.info.sample_rate / 20.0) as usize];
    for i in 0..=(secs * 20.0) as usize {
        let out = if i == 0 {
            RxOutput::default()
        } else {
            let mut out = RxOutput::default();
            signal.generate(&mut buf);
            rx.process(&buf, &mut out);
            out
        };
        for s in &out.streams {
            r.rec.feed(&s.stream, &s.block);
        }
        if let Some(a) = &out.audio {
            r.rec.feed(MAIN, a);
        }
        r.frame(true, &out.decodes);
        if step == Some(i as f64 / 20.0) {
            r.calls.take(&rx.flush().decodes, true, Some(def.info.id), FREQ + 100.0);
            rx.reset();
            r.frame(true, &[]);
            r.wait_end(true);
        }
        if out.decodes.iter().any(|d| d.fields.iter().any(|f| f.0 == "duration_s")) {
            r.wait_end(true); // the pause between two calls, in real time
        }
    }
    let files = wavs(&r.dir);
    let of = |p: &std::path::PathBuf| {
        let a = read_wav(p).unwrap();
        let peak = a.samples.iter().fold(0f32, |m, s| m.max(s.abs()));
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        (name, a.frames() as f64 / f64::from(a.rate), (peak * 32.768).round() as i32)
    };
    let mut got: Vec<_> = files.iter().map(of).collect();
    got.sort_by(|a, b| a.1.total_cmp(&b.1));
    (r, got)
}

#[test]
fn each_fusion_call_has_its_own_sound() {
    let (r, got) = record("yaesu_fusion", 7.4);
    assert_eq!(got.len(), 3, "{got:?}");
    // voice FR (18 bytes a frame), V/D mode 2 (7), V/D mode 1 (9): the shortest first
    let want = [("_to_CQCQCQ_from_N0CALL", 27, 18), ("_to_ALL_from_N0CALL", 80, 7), ("_to_CQCQCQ_from_LY1TST", 120, 9)];
    for (g, (name, frames, peak)) in got.iter().zip(want) {
        assert!(g.0.contains(name), "{got:?}");
        assert!((g.1 - f64::from(frames) * 0.02).abs() < 0.05, "{got:?}");
        assert_eq!(g.2, peak, "{got:?}");
    }
    assert_eq!(r.calls.len(), 3, "one row a call");
}

#[test]
fn each_dstar_call_has_its_own_sound() {
    let (r, got) = record("d_star", 9.0);
    let names: Vec<_> = got.iter().map(|g| (g.0.contains("_from_LY1TST"), g.0.contains("_from_N0CALL"))).collect();
    assert_eq!(names, [(true, false), (false, true)], "{got:?}");
    assert!((got[0].1 - 3.0).abs() < 0.1 && (got[1].1 - 4.0).abs() < 0.1, "{got:?}");
    assert_eq!(r.calls.len(), 2, "one row a call");
}

#[test]
fn each_clear_m17_call_has_its_own_sound() {
    let (r, got) = record("m17", 11.0);
    // the encrypted call and the text message leave no file
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].0.contains("_to_ECHO_from_N0CALL_P") && got[1].0.contains("_to__ALL_from_N0CALL"), "{got:?}");
    assert!((got[0].1 - 2.4).abs() < 0.3 && (got[1].1 - 3.0).abs() < 0.3, "{got:?}");
    assert_eq!(r.calls.calls().map(|c| c.encrypted).collect::<Vec<_>>(), [false, false, true]);
}

/// The rest of the call is a row and a file of its own, without the names that it did not send again.
#[test]
fn a_dstar_call_cut_by_the_fine_tuning_gives_two_files() {
    let (r, got) = record_tuned("d_star", 7.0, Some(1.5));
    let named: Vec<_> = got.iter().map(|g| g.0.contains("_from_N0CALL")).collect();
    assert_eq!(named, [true, false], "{got:?}");
    // the third call has begun when the signal ends
    let from: Vec<_> = r.calls.calls().map(|c| c.from.as_str()).collect();
    assert_eq!(from, ["N0CALL", "", "LY1TST"]);
}
