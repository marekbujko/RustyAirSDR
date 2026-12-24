// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The second mode and the Scan channels that play at the same time: the
//! sound card gets one mixed stream, one second of sound for each second of
//! signal, however the receivers cut their sound into pieces.

use super::*;
use crate::audio::{AudioOut, RingReader};
use crate::tap::{Tap, TapCtx, TapEvent, TapMask};
use crate::{ListenSpec, SecondSpec};
use std::sync::Mutex;

/// The levels of the first mode, the second mode and the two channels.
const FIRST: f32 = 0.4;
const SECOND: f32 = 0.05;
const CHANNELS: [f32; 2] = [0.1, 0.2];

/// As much sound as signal, at a level of its own; held back until `burst` samples are there.
struct LevelRx {
    mode: ModeId,
    level: f32,
    burst: f64,
    held: f64,
}

impl Receiver for LevelRx {
    fn mode(&self) -> ModeId {
        self.mode
    }
    fn process(&mut self, iq: &[Complex32], out: &mut RxOutput) {
        self.held += iq.len() as f64 * 48_000.0 / info(self.mode).sample_rate;
        if self.held >= self.burst.max(1.0) {
            *out = self.flush();
        }
    }
    fn status(&self) -> RxStatus {
        RxStatus::default()
    }
    fn reset(&mut self) {}
    fn flush(&mut self) -> RxOutput {
        let n = self.held.floor();
        self.held -= n;
        let audio = AudioBlock { rate: 48_000, channels: 1, samples: vec![self.level; n as usize] };
        RxOutput { audio: Some(audio), ..RxOutput::default() }
    }
}

/// The levels that a recorder hears.
struct Levels(Arc<Mutex<Vec<f32>>>);

impl Tap for Levels {
    fn name(&self) -> &str {
        "levels"
    }
    fn wants(&self) -> TapMask {
        TapMask::AUDIO
    }
    fn event(&mut self, ev: &TapEvent<'_>, _ctx: &mut TapCtx) {
        if let TapEvent::Audio(a) = ev {
            self.0.lock().unwrap().extend(&a.samples);
        }
    }
}

struct Setup {
    seconds: f64,
    realtime: bool,
    /// The channels give their sound in pieces of this many samples (0: in each block).
    bursts: [f64; 2],
    second: bool,
}

fn channels(play: bool) -> Command {
    let one = |id, mode| ListenSpec { id, mode: ModeId(mode), freq: 100.01e6, play, audio_out: None };
    Command::SetListen(vec![one(1, "dmr"), one(2, "tetra")])
}

/// The engine, the device's side of a ring of `ring` frames, and what a recorder hears.
fn start(s: &Setup, ring: usize) -> (Engine, RingReader, Arc<Mutex<Vec<f32>>>) {
    let mut src = tone_src(1000.0);
    src.len = Some((RATE * s.seconds) as u64);
    src.realtime = s.realtime;
    let (mut f, _) = factories(src, 0, None);
    let bursts = s.bursts;
    f.make_receiver = Box::new(move |mode| {
        let (level, burst) = match mode.0 {
            "fm" => (FIRST, 0.0),
            "nfm" => (SECOND, 0.0),
            "dmr" => (CHANNELS[0], bursts[0]),
            _ => (CHANNELS[1], bursts[1]),
        };
        // the second channel starts half a piece later than the first
        let held = if mode.0 == "tetra" { burst / 2.0 } else { 0.0 };
        Some(Box::new(LevelRx { mode, level, burst, held }) as Box<dyn Receiver>)
    });
    let reader = Arc::new(Mutex::new(None));
    let r2 = reader.clone();
    f.open_audio = Box::new(move |_dev, _ctl| {
        let (out, r) = AudioOut::for_test(48_000, ring);
        *r2.lock().unwrap() = Some(r);
        Ok(out)
    });
    let mut c = cfg(ModeId("fm"), 0.0, !s.realtime);
    c.audio = true;
    let e = Engine::spawn_with(c, false, f);
    let heard = Arc::new(Mutex::new(Vec::new()));
    e.add_tap(Box::new(Levels(heard.clone()))).unwrap();
    if s.second {
        assert!(e.send(Command::SetSecondMode(Some(SecondSpec { mode: ModeId("nfm"), freq: 100.02e6, audio: true }))));
    }
    assert!(e.send(channels(true)));
    assert!(e.send(Command::Start));
    wait_for(&e, 5.0, |_| reader.lock().unwrap().is_some());
    let r = reader.lock().unwrap().take().unwrap();
    (e, r, heard)
}

/// A file as fast as it goes, into a ring that holds all of it.
fn play_file(s: &Setup) -> (Vec<f32>, Vec<f32>) {
    let (e, mut r, heard) = start(s, 480_000);
    wait_for(&e, 20.0, |s| s.finished);
    wait_idle(&e);
    assert_eq!(e.snapshot().dropped, 0);
    let heard = heard.lock().unwrap().clone();
    (r.take(480_000).map(|f| f[0]).collect(), heard)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn the_second_mode_and_the_channels_play_as_one_sound() {
    let s = Setup { seconds: 2.0, realtime: false, bursts: [0.0; 2], second: true };
    let (played, heard) = play_file(&s);
    assert!(played.len().abs_diff(96_000) < 1000, "{} frames for 2 s", played.len());
    let all = SECOND + CHANNELS[0] + CHANNELS[1];
    let good = played.iter().filter(|v| near(**v, all)).count();
    assert!(good > 94_000, "{good} of {} frames have the sum", played.len());
    // the recorder gets the second mode only, once (the first mode before the second one starts, at the first block)
    assert!(heard.len().abs_diff(96_000) < 1000, "{}", heard.len());
    assert!(heard.iter().skip_while(|v| **v == FIRST).all(|v| *v == SECOND) && heard[2000] == SECOND);
}

#[test]
fn channels_that_play_in_turns_do_not_play_one_after_the_other() {
    // pieces of 60 ms, as of a digital voice: each channel in other blocks
    let s = Setup { seconds: 2.0, realtime: false, bursts: [2880.0; 2], second: true };
    let (played, _) = play_file(&s);
    // the last piece of each channel ends the file; all of it is there
    assert!(played.len() >= 95_000 && played.len() < 96_000 + 2 * 2880, "{} frames for 2 s", played.len());
    let sum: f32 = played.iter().sum();
    let want = 96_000.0 * (SECOND + CHANNELS[0] + CHANNELS[1]);
    assert!((sum / want - 1.0).abs() < 0.03, "{sum} of {want}");
}

#[test]
fn a_radio_drops_no_sound() {
    for bursts in [[0.0; 2], [2880.0; 2]] {
        let s = Setup { seconds: 3.0, realtime: true, bursts, second: true };
        let (e, mut r, _) = start(&s, 24_000);
        // the device plays as fast as the radio gives signal
        let mut played = 0usize;
        while !e.snapshot().finished {
            let due = (e.stream_seconds() * 48_000.0) as usize;
            r.take(due - played).for_each(drop);
            played = due;
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(e.snapshot().dropped, 0, "{bursts:?}");
    }
}

/// The channels stop: what waits of their sound plays with the first mode's, and nothing waits for ever.
#[test]
fn the_sound_that_waits_plays_when_the_channels_stop() {
    let s = Setup { seconds: 3.0, realtime: true, bursts: [24_000.0; 2], second: false };
    let (e, mut r, _) = start(&s, 24_000);
    let (mut levels, mut played, mut off) = (Vec::new(), 0usize, false);
    while !e.snapshot().finished {
        let due = (e.stream_seconds() * 48_000.0) as usize;
        levels.extend(r.take(due - played).map(|f| f[0]));
        played = due;
        // in the middle of the piece that came at 1 s
        if !off && due > 50_000 {
            off = true;
            assert!(e.send(channels(false)));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(e.snapshot().dropped, 0);
    let with = |v: f32| levels.iter().filter(|x| near(**x, v)).count();
    assert!(with(FIRST + CHANNELS[0]) + with(FIRST + CHANNELS[0] + CHANNELS[1]) > 5000, "the rest of the channels is heard");
    assert!(with(FIRST) > 48_000, "then the first mode alone");
}
