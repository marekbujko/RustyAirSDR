// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tests of `codec.rs`.

use super::*;

struct Tone;
impl SpeechDecoder for Tone {
    fn sample_rate(&self) -> u32 {
        8000
    }
    fn decode(&mut self, coded: &[u8]) -> Vec<i16> {
        vec![i16::from(coded.first().copied().unwrap_or(0)) * 100; 160]
    }
}
struct Set;
impl SpeechCodecs for Set {
    fn decoder(&self, id: &str) -> Option<Box<dyn SpeechDecoder>> {
        (id == "ambe2").then(|| Box::new(Tone) as Box<dyn SpeechDecoder>)
    }
    fn available(&self, id: &str) -> bool {
        id == "ambe2"
    }
}

#[test]
fn each_slot_gives_its_sound_and_the_played_one_is_the_audio() {
    let _g = install_local(Arc::new(Set));
    let mut v = [CallVoice::new("ambe2", 8000), CallVoice::new("ambe2", 8000)];
    assert!(v[0].frame(&[1; 9]) && v[1].frame(&[2; 9]));
    let mut out = crate::RxOutput::default();
    slot_audio(&mut out, &mut v, Some(1));
    let s: Vec<(&str, i16)> = out.streams.iter().map(|s| (s.stream.as_str(), (s.block.samples[80] * 32768.0).round() as i16)).collect();
    assert_eq!(s, [("1", 100), ("2", 200)]);
    let a = out.audio.expect("slot 2 plays");
    assert_eq!((a.samples.len(), (a.samples[80] * 32768.0).round() as i16), (160, 200));
}

/// A codec with its own concealment: a good frame gives 240 samples of 1000, a lost one 240 samples of
/// 500 / (lost frames in a row), and counts the calls.
struct Conceals {
    lost: i16,
    calls: Arc<std::sync::Mutex<(usize, usize)>>,
}
impl SpeechDecoder for Conceals {
    fn sample_rate(&self) -> u32 {
        8000
    }
    fn decode(&mut self, _: &[u8]) -> Vec<i16> {
        self.calls.lock().unwrap().0 += 1;
        self.lost = 0;
        vec![1000; 240]
    }
    fn conceal(&mut self) -> Option<Vec<i16>> {
        self.calls.lock().unwrap().1 += 1;
        self.lost += 1;
        Some(vec![500 / self.lost; 240])
    }
}
struct ConcealSet(Arc<std::sync::Mutex<(usize, usize)>>);
impl SpeechCodecs for ConcealSet {
    fn decoder(&self, id: &str) -> Option<Box<dyn SpeechDecoder>> {
        (id == "tetra").then(|| {
            Box::new(Conceals {
                lost: 0,
                calls: self.0.clone(),
            }) as Box<dyn SpeechDecoder>
        })
    }
    fn available(&self, id: &str) -> bool {
        id == "tetra"
    }
}

#[test]
fn a_codec_with_concealment_makes_the_lost_frames() {
    let calls = Arc::new(std::sync::Mutex::new((0, 0)));
    let _g = install_local(Arc::new(ConcealSet(calls.clone())));
    let mut v = CallVoice::new("tetra", 8000);
    let level = |v: &mut CallVoice| -> Vec<i16> {
        v.take_audio().map_or(Vec::new(), |a| {
            a.samples
                .iter()
                .map(|x| (x * 32768.0).round() as i16)
                .collect()
        })
    };
    // a loss at the start of a call is silent and does not reach the codec
    v.conceal(60);
    assert_eq!(*calls.lock().unwrap(), (0, 0));
    v.frame(&[0; 137]);
    let a = level(&mut v);
    assert_eq!((a.len(), a[0], a[479], a[719]), (720, 0, 0, 1000)); // 60 ms silent, then the frame fades in
    v.frame(&[0; 137]);
    level(&mut v);
    // two lost frames (a stolen slot): the last good frame again, at full level; the codec's own concealment is
    // not asked
    v.conceal(60);
    assert_eq!(*calls.lock().unwrap(), (4, 0));
    let a = level(&mut v);
    assert_eq!((a.len(), a[10], a[250], a[470]), (480, 1000, 1000, 1000));
    // the next good frame follows at full level
    v.frame(&[0; 137]);
    assert_eq!(level(&mut v)[100], 1000);
    // a long loss: CODEC_REPEAT_FIRST repeats, then the codec's sound as it is, up to CODEC_CONCEAL_MAX frames in
    // all, then silence
    v.conceal(30 * 20);
    assert_eq!(
        *calls.lock().unwrap(),
        (
            5 + CODEC_REPEAT_FIRST,
            CODEC_CONCEAL_MAX - CODEC_REPEAT_FIRST
        )
    );
    let a = level(&mut v);
    assert_eq!(a.len(), 240 * 20);
    let f = |i: usize| a[240 * i + 100];
    assert_eq!((f(0), f(2), f(3), f(4)), (1000, 1000, 500, 250));
    assert!(a[240 * CODEC_CONCEAL_MAX..].iter().all(|&x| x == 0));
    // after a pause, a loss is silent again
    v.frame(&[0; 137]);
    v.silence(60);
    let before = calls.lock().unwrap().1;
    v.conceal(60);
    assert_eq!(calls.lock().unwrap().1, before);
}

#[test]
fn a_codec_without_concealment_gets_the_last_frame_again() {
    let _g = install_local(Arc::new(Set));
    let mut v = CallVoice::new("ambe2", 8000);
    v.frame(&[3; 12]);
    v.frame(&[3; 12]);
    v.take_audio();
    v.conceal(20);
    let a = v.take_audio().unwrap();
    // Tone gives 300 for frame [3; ..]: the first lost frame repeats it at full level, never louder
    let peak = a.samples.iter().fold(0f32, |m, x| m.max(x.abs())) * 32768.0;
    assert!(peak > 299.5 && peak <= 300.5, "{peak}");
    // then quieter frame by frame, and silent after CONCEAL_GAINS
    v.conceal(20 * 6);
    let a = v.take_audio().unwrap();
    let peak =
        |r: std::ops::Range<usize>| a.samples[r].iter().fold(0f32, |m, x| m.max(x.abs())) * 32768.0;
    assert!(peak(0..160) > 299.5);
    assert!(peak(160..320) > 299.5);
    assert!(peak(480..640) < 120.0);
    assert!(peak(800..960) == 0.0);
}

#[test]
fn pack() {
    let mut bits = vec![0u8; 96];
    bits[0] = 1;
    bits[95] = 1;
    let p = pack_code_words(&bits);
    assert_eq!((p.len(), p[0], p[11]), (12, 0x80, 0x01));
}

#[test]
fn local_codecs_and_call_voice() {
    assert!(!available("ambe2") || current().is_some());
    let mut v = CallVoice::new("ambe2", 48_000);
    {
        let _g = install_local(Arc::new(Set));
        assert!(available("ambe2") && !available("imbe"));
        assert!(v.frame(&[1; 12]));
        assert!(v.frame(&[1; 12]));
        let a = v.take_audio().unwrap();
        assert_eq!(a.rate, 48_000);
        // 2 x 160 samples at 8 kHz = 40 ms = 1920 samples at 48 kHz
        assert!(
            (a.samples.len() as i64 - 1920).abs() <= 6,
            "{}",
            a.samples.len()
        );
        assert!(a.samples[1000] > 0.0);
        assert!(v.take_audio().is_none());
        v.end_call();
        let mut w = CallVoice::new("imbe", 8000);
        assert!(!w.frame(&[0; 23]));
        assert_eq!(w.status().as_deref(), Some("voice codec imbe missing"));
    }
    // the guard is gone: a new call finds no codec on this thread (unless a global set has one)
    v.end_call();
    let mut o = None;
    append_audio(
        &mut o,
        AudioBlock {
            rate: 8000,
            channels: 1,
            samples: vec![0.0; 3],
        },
    );
    append_audio(
        &mut o,
        AudioBlock {
            rate: 8000,
            channels: 1,
            samples: vec![0.0; 2],
        },
    );
    assert_eq!(o.unwrap().samples.len(), 5);
}

/// A codec whose repeated frame comes out louder than the first time (its state differs, as at a speech onset).
struct Louder(bool);
impl SpeechDecoder for Louder {
    fn sample_rate(&self) -> u32 {
        8000
    }
    fn decode(&mut self, _: &[u8]) -> Vec<i16> {
        let v = if self.0 { 4000 } else { 1000 };
        self.0 = true;
        vec![v; 240]
    }
}
struct LouderSet;
impl SpeechCodecs for LouderSet {
    fn decoder(&self, id: &str) -> Option<Box<dyn SpeechDecoder>> {
        (id == "tetra").then(|| Box::new(Louder(false)) as Box<dyn SpeechDecoder>)
    }
    fn available(&self, id: &str) -> bool {
        id == "tetra"
    }
}

#[test]
fn a_repeated_frame_is_never_louder_than_the_speech_before_the_loss() {
    let _g = install_local(Arc::new(LouderSet));
    let mut v = CallVoice::new("tetra", 8000);
    v.frame(&[0; 137]);
    v.take_audio();
    v.conceal(30 * 5);
    let a = v.take_audio().unwrap();
    let peak = a.samples.iter().fold(0f32, |m, x| m.max(x.abs())) * 32768.0;
    assert!(peak <= 1000.5, "{peak}");
}
