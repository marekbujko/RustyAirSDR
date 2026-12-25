// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The check of the voice call decodes of a mode (docs/PLUGINS.md, "Voice calls"): a decode with `voice` = `on` when the
//! voice starts, then one with `duration_s`, of the same two ends. Used by the tests of this crate and of `chanvoice`.

use rusty_air_sdr_core::codec::{LocalCodecs, SpeechCodecs, SpeechDecoder, install_local};
use rusty_air_sdr_core::{Complex32, Decode, Generator, Receiver, RxOutput};
use std::collections::HashMap;
use std::sync::Arc;

/// A codec for every id: each frame is 20 ms of loud sound.
struct Loud;

impl SpeechDecoder for Loud {
    fn sample_rate(&self) -> u32 {
        8000
    }
    fn decode(&mut self, _coded: &[u8]) -> Vec<i16> {
        vec![8000; 160]
    }
}

impl SpeechCodecs for Loud {
    fn decoder(&self, _id: &str) -> Option<Box<dyn SpeechDecoder>> {
        Some(Box::new(Loud))
    }
    fn available(&self, _id: &str) -> bool {
        true
    }
}

pub fn loud_codecs() -> LocalCodecs {
    install_local(Arc::new(Loud))
}

pub fn field<'a>(d: &'a Decode, k: &str) -> &'a str {
    d.fields
        .iter()
        .find(|f| f.0 == k)
        .map_or("", |f| f.1.as_str())
}

/// The decodes without the starts of the voice calls.
pub fn no_starts(d: &[Decode]) -> Vec<&Decode> {
    d.iter().filter(|d| field(d, "voice") != "on").collect()
}

/// One call: its start decode and its end decode.
pub struct Pair {
    pub start: Decode,
    pub end: Decode,
}

#[derive(Default)]
struct Slot {
    open: Option<Decode>,
    /// The time of the first sound that no call has yet.
    sound: Option<f64>,
}

/// Plays `secs` of `g` to `rx` in blocks of 10 ms, then ends the input, and pairs the starts and the ends. `lead_s`: how
/// long the sound may be on before the start of its call (0 but for a call joined late). `ends`: the names of the
/// fields of the caller and the called one.
pub fn pairs(
    g: &mut dyn Generator,
    rx: &mut dyn Receiver,
    secs: f64,
    lead_s: f64,
    ends: [&str; 2],
) -> Vec<Pair> {
    let mut slots: HashMap<String, Slot> = HashMap::new();
    let mut done = Vec::new();
    let mut buf = vec![Complex32::default(); 480];
    let blocks = (secs * 100.0) as usize;
    for i in 0..=blocks {
        let now = i as f64 / 100.0;
        let out = if i < blocks {
            let mut out = RxOutput::default();
            g.generate(&mut buf);
            rx.process(&buf, &mut out);
            out
        } else {
            rx.flush()
        };
        // the sound of this block; a call that ends in it had it
        let mut sound: Vec<String> = out.streams.iter().map(|s| s.stream.clone()).collect();
        if sound.is_empty() && out.audio.is_some_and(|a| a.samples.iter().any(|s| *s != 0.0)) {
            sound.push(String::new());
        }
        for s in sound {
            let s = slots.entry(s).or_default();
            if s.open.is_none() {
                s.sound.get_or_insert(now);
            }
        }
        for d in out.decodes {
            let slot = slots.entry(field(&d, "slot").to_owned()).or_default();
            if field(&d, "voice") == "on" {
                assert!(slot.open.is_none(), "no end before: {}", d.summary);
                assert_eq!(field(&d, "duration_s"), "", "{}", d.summary);
                if let Some(t) = slot.sound.take() {
                    assert!(now - t <= lead_s, "{:.2} s late: {}", now - t, d.summary);
                }
                slot.open = Some(d);
            } else if !field(&d, "duration_s").is_empty() && field(&d, "kind") != "data" {
                let Some(start) = slot.open.take() else {
                    panic!("an end without a start: {}", d.summary)
                };
                for k in ends {
                    let (a, b) = (field(&start, k), field(&d, k));
                    let known = |v: &str| !matches!(v, "" | "?" | "-1");
                    assert!(
                        a == b || !known(a) || !known(b),
                        "{k} {a}, then {b}: {}",
                        d.summary
                    );
                }
                assert!(
                    field(&d, "duration_s").parse::<f64>().unwrap() >= 0.0,
                    "{}",
                    d.summary
                );
                done.push(Pair { start, end: d });
            }
        }
        for s in slots.values() {
            let wait = s.sound.map_or(0.0, |t| now - t);
            assert!(wait <= lead_s, "sound at {now:.2} s belongs to no call");
        }
    }
    let open: Vec<_> = slots.values().filter_map(|s| s.open.as_ref()).collect();
    assert!(open.is_empty(), "no end: {open:?}");
    done
}

/// A generator with the signal gone (`silent`: from, to in seconds).
pub struct Cut<G> {
    pub g: G,
    pub silent: (f64, f64),
    pub n: usize,
}

impl<G: Generator> Cut<G> {
    pub fn new(g: G, from: f64, to: f64) -> Cut<G> {
        Cut {
            g,
            silent: (from, to),
            n: 0,
        }
    }
}

impl<G: Generator> Generator for Cut<G> {
    fn mode(&self) -> rusty_air_sdr_core::ModeId {
        self.g.mode()
    }
    fn generate(&mut self, out: &mut [Complex32]) {
        self.g.generate(out);
        for v in out {
            let t = self.n as f64 / 48_000.0;
            if t >= self.silent.0 && t < self.silent.1 {
                *v = Complex32::default();
            }
            self.n += 1;
        }
    }
}
