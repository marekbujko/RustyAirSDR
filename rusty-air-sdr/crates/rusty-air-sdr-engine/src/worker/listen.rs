// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Listening channels (the Channels tab of the Scan page, C++
//! `scan/channel_set.h`): more receivers on the same capture, each at its
//! own antenna frequency, all at the same time. Each channel measures its
//! level, says when its receiver hears a voice call, and gives its
//! decodes to the queue of the first mode. The sound of the channels that
//! play is mixed (mix.rs) and plays in place of the sound of the first mode,
//! together with that of a second mode that plays. The sound of a channel can
//! also go to a queue (a recording).
//!
//! The second mode (`second.rs`) is one receiver; this is a set of them.
//! A channel runs only while its frequency is in the captured band.

use super::*;
use rusty_air_sdr_core::AudioBlock;

/// Most listening channels (each one is a receiver: CPU).
pub const MAX_LISTEN: usize = 16;

/// One channel that the user asked for (`Command::SetListen`).
#[derive(Debug, Clone)]
pub struct ListenSpec {
    /// The caller's number of the channel (kept in [`ListenState`]).
    pub id: u32,
    pub mode: ModeId,
    /// The antenna frequency of the channel.
    pub freq: Hz,
    /// Mix its sound into the speakers.
    pub play: bool,
    /// Copy its sound into this queue (a recording; dropped when full).
    pub audio_out: Option<ChanTx<AudioBlock>>,
}

/// One channel now (`Snapshot::listen`).
#[derive(Debug, Clone, Default)]
pub struct ListenState {
    pub id: u32,
    pub freq: Hz,
    pub mode: Option<ModeId>,
    /// Its receiver runs on the capture now.
    pub active: bool,
    /// Why it does not run, or an error of its receiver.
    pub note: Option<String>,
    /// Power of the channel after the filter, dBFS (-200: nothing yet).
    pub level_db: f32,
    /// The receiver decodes a voice call now (`Receiver::voice_active`).
    pub voice: bool,
    /// The receiver gave sound in the last block.
    pub sound: bool,
    pub decodes: u64,
    pub status: RxStatus,
}

pub(super) struct ListenChan {
    spec: ListenSpec,
    p: Option<Pipeline>,
    rate: f64,
    center: Hz,
    shift: Hz,
    state: ListenState,
    pub(super) rs: Option<AudioResampler>,
    /// Where its next piece of sound goes in `Worker::mix`.
    pub(super) at: usize,
}

/// Part of the band that a channel must be in (as the second mode).
const FIT: f64 = 0.45;
/// Weight of a new block in the level.
const LEVEL_AVG: f32 = 0.3;

/// The mean power of `x` in dB (full scale 1 = 0 dB).
pub(super) fn power_db(x: &[Complex32]) -> Option<f32> {
    if x.is_empty() {
        return None;
    }
    let p = x
        .iter()
        .map(|s| s.norm_sqr())
        .filter(|v| v.is_finite())
        .sum::<f32>()
        / x.len() as f32;
    Some(10.0 * p.max(1e-20).log10())
}

impl Worker {
    /// `Command::SetListen`: channels with the same id and mode keep their
    /// receiver (only the frequency and the sound change).
    pub(super) fn set_listen(&mut self, specs: Vec<ListenSpec>) {
        let mut old = std::mem::take(&mut self.listen);
        for s in specs.into_iter().take(MAX_LISTEN) {
            let mut c = match old
                .iter()
                .position(|c| c.spec.id == s.id && c.spec.mode == s.mode)
            {
                Some(i) => old.swap_remove(i),
                None => ListenChan {
                    spec: s.clone(),
                    p: None,
                    rate: 0.0,
                    center: f64::NAN,
                    shift: f64::NAN,
                    state: ListenState {
                        id: s.id,
                        level_db: -200.0,
                        ..ListenState::default()
                    },
                    rs: None,
                    at: 0,
                },
            };
            if registry::info(s.mode).is_none() {
                c.state.note = Some(format!("unknown mode \"{}\"", s.mode));
            }
            c.state.freq = s.freq;
            c.state.mode = Some(s.mode);
            c.spec = s;
            self.listen.push(c);
        }
        self.dirty = true;
    }

    /// True when a listening channel plays its sound (the first is muted).
    pub(super) fn listen_plays(&self) -> bool {
        self.listen.iter().any(|c| c.spec.play && c.p.is_some())
    }

    /// The states for the snapshot.
    pub(super) fn listen_states(&self) -> Vec<ListenState> {
        self.listen.iter().map(|c| c.state.clone()).collect()
    }

    /// Give a block of the capture to each listening channel.
    pub(super) fn listen_step(&mut self, block: &[Complex32]) {
        if self.listen.is_empty() {
            return;
        }
        let center = self.tuned_center();
        let (rate, station) = (self.rate, self.station.clone());
        let mut chans = std::mem::take(&mut self.listen);
        let dev = self.mix_dev();
        let mut decodes = Vec::new();
        for c in &mut chans {
            if !c.sync(rate, center, &station, &self.f.make_receiver) {
                continue;
            }
            let Some(p) = c.p.as_mut() else { continue };
            p.channel.process(block, &mut p.resampled);
            if let Some(db) = power_db(&p.resampled) {
                let l = &mut c.state.level_db;
                *l = if *l <= -199.0 {
                    db
                } else {
                    *l + LEVEL_AVG * (db - *l)
                };
            }
            p.out.clear();
            let (rx, iq, out) = (&mut p.rx, &p.resampled, &mut p.out);
            let ok = catch_unwind(AssertUnwindSafe(|| {
                rx.process(iq, out);
                (rx.status(), rx.voice_active())
            }));
            let mut out = std::mem::take(&mut p.out);
            match ok {
                Ok((st, voice)) => {
                    c.state.status = st;
                    c.state.voice = voice;
                }
                Err(e) => {
                    c.state.note = Some(format!(
                        "receiver {} failed ({}); restarted it",
                        registry::name(c.spec.mode),
                        panic_text(e.as_ref())
                    ));
                    c.state.active = false;
                    c.p = None; // built again at the next block
                    continue;
                }
            }
            c.take_output(&mut out, dev, &mut self.mix, &mut decodes);
            if let Some(p) = c.p.as_mut() {
                p.out = out;
            }
        }
        self.listen = chans;
        self.listen_decodes(decodes);
    }

    /// The input ended: the decodes and the sound that each channel's
    /// receiver still holds (a call that was on the air at the end). The
    /// sound waits in the mix for `mix_flush`.
    pub(super) fn listen_flush(&mut self) -> Flow {
        if self.listen.is_empty() {
            return Flow::Go;
        }
        let mut chans = std::mem::take(&mut self.listen);
        let dev = self.mix_dev();
        let mut decodes = Vec::new();
        for c in &mut chans {
            let Some(p) = c.p.as_mut() else { continue };
            let rx = &mut p.rx;
            match catch_unwind(AssertUnwindSafe(|| (rx.flush(), rx.status()))) {
                Ok((mut out, st)) => {
                    c.state.status = st;
                    c.take_output(&mut out, dev, &mut self.mix, &mut decodes);
                }
                Err(e) => {
                    c.state.note = Some(format!(
                        "receiver {} failed in flush ({})",
                        registry::name(c.spec.mode),
                        panic_text(e.as_ref())
                    ));
                }
            }
        }
        self.listen = chans;
        self.listen_decodes(decodes);
        Flow::Go
    }

    /// The rate of the sound card and its clock correction (as `play_audio`).
    fn mix_dev(&self) -> Option<(u32, f64)> {
        self.audio.as_ref().map(|(d, _)| (d.rate(), d.feed.trim()))
    }

    /// The decodes of the channels to the queue.
    fn listen_decodes(&mut self, decodes: Vec<Decode>) {
        for d in decodes {
            self.deliver_decode(d);
        }
        self.dirty = true;
    }
}

impl ListenChan {
    /// One output of the receiver: its decodes to `decodes`, its sound to the
    /// recording queue and, when the channel plays, into the mix (`dev`: the
    /// rate of the sound card and its clock correction).
    fn take_output(&mut self, out: &mut RxOutput, dev: Option<(u32, f64)>, mix: &mut mix::OutMix, decodes: &mut Vec<Decode>) {
        out.retune = None; // a channel never moves the radio
        // its calls' own sound (`streams`) is not dispatched, at a block or at the end: a stream is named only by its
        // slot, so the call recorder would file it under a call of the first mode; the channel's sound has `audio_out`
        out.streams.clear();
        self.state.decodes += out.decodes.len() as u64;
        decodes.append(&mut out.decodes);
        let audio = out.audio.take();
        self.state.sound = audio.is_some();
        let Some(a) = audio else { return };
        if let Some(tx) = &self.spec.audio_out {
            let _ = tx.try_send(a.clone());
        }
        if self.spec.play
            && let Some((r, trim)) = dev
        {
            let rs = self.rs.get_or_insert_with(|| AudioResampler::new(r));
            rs.set_trim(trim);
            let mut frames = Vec::new();
            rs.process(&a, &mut frames);
            mix.add(&mut self.at, &frames);
        }
    }

    /// Another input: the receiver is built again at the next block.
    pub(super) fn forget(&mut self) {
        self.p = None;
    }

    /// Build, move or stop the receiver to agree with the capture. True
    /// when it runs.
    fn sync(&mut self, rate: f64, center: Hz, station: &Station, make: &RxFn) -> bool {
        let shift = self.spec.freq - center;
        if rate <= 0.0 || shift.abs() > rate * FIT || registry::info(self.spec.mode).is_none() {
            self.p = None;
            self.state.active = false;
            if registry::info(self.spec.mode).is_some() {
                self.state.note = Some(if rate > 0.0 {
                    "does not fit in the captured band".into()
                } else {
                    "starts with the radio".into()
                });
            }
            return false;
        }
        if let Some(p) = self.p.as_mut()
            && self.rate == rate
        {
            if self.center != center || self.shift != shift {
                self.center = center;
                self.shift = shift;
                p.channel.set_shift(-shift);
                p.channel.reset();
                let rx = &mut p.rx;
                let _ = catch_unwind(AssertUnwindSafe(|| rx.set_tuning(center, shift)));
            }
            return true;
        }
        let Some(info) = registry::info(self.spec.mode) else {
            return false;
        };
        let mode = self.spec.mode;
        let mut rx = match guarded(mode, || make(mode)) {
            Ok(Some(rx)) => rx,
            Ok(None) => {
                self.state.note = Some(format!("unknown mode \"{mode}\""));
                return false;
            }
            Err(e) => {
                self.state.note = Some(e);
                return false;
            }
        };
        let ok = catch_unwind(AssertUnwindSafe(|| {
            rx.set_station(station);
            rx.set_tuning(center, shift);
        }));
        if ok.is_err() {
            self.state.note = Some(format!("{}: settings failed", registry::name(mode)));
            return false;
        }
        self.p = Some(Pipeline::new(rx, info, rate, shift));
        self.rate = rate;
        self.center = center;
        self.shift = shift;
        self.state.note = None;
        self.state.active = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_in_db() {
        let x = vec![Complex32::new(0.1, 0.0); 100];
        assert!((power_db(&x).unwrap() + 20.0).abs() < 0.01);
        assert_eq!(power_db(&[]), None);
    }
}
