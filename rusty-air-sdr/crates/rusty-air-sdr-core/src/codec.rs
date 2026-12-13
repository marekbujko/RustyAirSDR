// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Speech codecs for the digital voice modes, as the modes see them.
//!
//! RustyAirSDR ships no patented codec. The user builds the codec plug-ins
//! (`rusty-air-sdr-codec-<id>.dll / .so / .dylib`, the same files as the C++ app
//! uses) and the `rusty-air-sdr-codecs` crate loads them. That crate gives an
//! implementation of [`SpeechCodecs`]; the app or the CLI installs it once at
//! start with [`install`]. A mode crate only calls [`decoder`] (or uses
//! [`CallVoice`]) and does not know how the codec was loaded.
//!
//! The ids and the bytes that each id gets per frame (`docs/CODECS.md`,
//! "Speech codec plug-ins"):
//!
//! | id | modes | bytes per frame |
//! |---|---|---|
//! | `ambe2` | DMR, NXDN, dPMR, P25 phase 2 | 12: code words C0..C3 (4 x 24 bits), row by row, MSB first |
//! | `ambe` | D-STAR | 12, the same layout |
//! | `imbe` | P25 phase 1 | 23: code words c0..c7 (8 x 23 bits), row by row, MSB first |
//! | `ysf` | Yaesu Fusion | 7: the 49 voice bits of V/D mode 2, MSB first |
//! | `tetra` | TETRA | 137: one bit per byte, B(1)..B(137) |

use crate::AudioBlock;
use std::cell::RefCell;
use std::sync::{Arc, RwLock};

/// The plug-in interface version (`rusty_air_sdr_speech_abi`).
pub const SPEECH_ABI: i32 = 1;

/// One decoder: one coded frame in, PCM out. Open one per call (or per
/// slot); drop it at the end of the call.
pub trait SpeechDecoder: Send {
    /// The PCM sample rate in Hz (8000 for the AMBE / IMBE family).
    fn sample_rate(&self) -> u32;
    /// Decodes one coded frame. Empty when the frame was not decoded.
    fn decode(&mut self, coded: &[u8]) -> Vec<i16>;
    /// The sound of a frame that was lost (taken for signalling, or its check failed), made by the codec's own
    /// concealment: the TETRA codec's of EN 300 395-2 clause 4.2.3.2 (the optional plug-in export
    /// `rusty_air_sdr_speech_conceal`, `docs/CODECS.md`). None when the codec has none; empty when it gave nothing.
    fn conceal(&mut self) -> Option<Vec<i16>> {
        None
    }
}

/// The codecs that are installed. The app and the CLI give one at start.
pub trait SpeechCodecs: Send + Sync {
    /// A new decoder for `id`, or None when the codec is not installed or
    /// does not start.
    fn decoder(&self, id: &str) -> Option<Box<dyn SpeechDecoder>>;
    /// True when a decoder for `id` is ready.
    fn available(&self, id: &str) -> bool;
}

static GLOBAL: RwLock<Option<Arc<dyn SpeechCodecs>>> = RwLock::new(None);

thread_local! {
    static LOCAL: RefCell<Option<Arc<dyn SpeechCodecs>>> = const { RefCell::new(None) };
}

/// Sets the codecs for the whole program (the app and the CLI call it once
/// at start; a later call replaces the set).
pub fn install(codecs: Arc<dyn SpeechCodecs>) {
    *GLOBAL.write().unwrap_or_else(|e| e.into_inner()) = Some(codecs);
}

/// Sets the codecs for this thread only, until the guard is dropped. For
/// tests: a receiver on this thread sees these codecs and not the global
/// ones, so tests that run at the same time do not see each other's codecs.
pub fn install_local(codecs: Arc<dyn SpeechCodecs>) -> LocalCodecs {
    let old = LOCAL.with(|l| l.borrow_mut().replace(codecs));
    LocalCodecs { old }
}

/// Removes the thread's codecs when dropped (see [`install_local`]).
pub struct LocalCodecs {
    old: Option<Arc<dyn SpeechCodecs>>,
}

impl Drop for LocalCodecs {
    fn drop(&mut self) {
        let old = self.old.take();
        LOCAL.with(|l| *l.borrow_mut() = old);
    }
}

fn current() -> Option<Arc<dyn SpeechCodecs>> {
    if let Some(c) = LOCAL.with(|l| l.borrow().clone()) {
        return Some(c);
    }
    GLOBAL.read().unwrap_or_else(|e| e.into_inner()).clone()
}

static EXTRA: RwLock<Option<Arc<dyn SpeechCodecs>>> = RwLock::new(None);

/// Sets a second set of codecs (the codecs of the plugins, `docs/PLUGINS.md`).
/// It is asked when the first set ([`install`]) does not have the id, so a
/// codec file of the user has priority over a plugin codec with the same id.
pub fn install_extra(codecs: Arc<dyn SpeechCodecs>) {
    *EXTRA.write().unwrap_or_else(|e| e.into_inner()) = Some(codecs);
}

/// The extra set, but not when the thread has its own codecs (tests).
fn extra() -> Option<Arc<dyn SpeechCodecs>> {
    if LOCAL.with(|l| l.borrow().is_some()) {
        return None;
    }
    EXTRA.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// A new decoder for `id`, or None when it is not installed.
pub fn decoder(id: &str) -> Option<Box<dyn SpeechDecoder>> {
    current()
        .and_then(|c| c.decoder(id))
        .or_else(|| extra()?.decoder(id))
}

/// True when the codec `id` is installed and ready.
pub fn available(id: &str) -> bool {
    current().is_some_and(|c| c.available(id)) || extra().is_some_and(|c| c.available(id))
}

/// Packs bits (one bit per byte, value 0 or 1) into bytes, most significant
/// bit first: the plug-in frame of `ambe2`, `ambe` and `imbe` from mbelib's
/// code words (`fr[4][24]` or `fr[8][23]`, row by row).
pub fn pack_code_words(bits: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; bits.len().div_ceil(8)];
    for (i, &b) in bits.iter().enumerate() {
        if b & 1 != 0 {
            out[i / 8] |= 0x80 >> (i % 8);
        }
    }
    out
}

/// The voice of one call in a mode: opens the decoder at the first frame,
/// decodes each frame, changes the sample rate to the mode's audio rate
/// and collects the audio until the receiver takes it. Drop the decoder at
/// the end of the call with [`CallVoice::end_call`].
///
/// When the codec is not installed, [`CallVoice::frame`] returns false and
/// [`CallVoice::status`] gives "voice codec <id> missing".
pub struct CallVoice {
    id: &'static str,
    out_rate: u32,
    dec: Option<Box<dyn SpeechDecoder>>,
    missing: bool,
    /// Position between the last two input samples, in input samples.
    phase: f64,
    last: f32,
    have_last: bool,
    pcm: Vec<f32>,
    frames: u64,
    /// The last frame that was decoded, repeated for a lost frame (empty: none since the start or a pause).
    last_coded: Vec<u8>,
    /// Lost frames in a row since `last_coded`.
    lost: usize,
    /// The gain at the end of the audio so far (below 1 after a lost frame).
    gain: f32,
    /// The level (RMS) of the audio of `last_coded`.
    level: f32,
}

/// The level at the end of each repeated frame after a loss, against the frame before the loss (about -3, -9 and
/// -16 dB, then silence). The codec's own concealment (EN 300 395-2 for TETRA) lowers the level by 6 dB a frame; the
/// first step is smaller because a single lost frame (a stolen half slot) is the common case. After these frames
/// (120 ms of 30 ms frames) a loss is silent.
const CONCEAL_GAINS: [f32; 4] = [0.7, 0.35, 0.15, 0.0];

/// The most lost frames in a row that a codec with its own concealment ([`SpeechDecoder::conceal`]) fills; after them
/// a loss is silent. TETRA's concealment lowers the level by 6 dB a frame, so this is far below hearing (16 frames,
/// 480 ms).
const CODEC_CONCEAL_MAX: usize = 16;

impl CallVoice {
    /// A call voice for the codec `id`, audio out at `out_rate` Hz.
    pub fn new(id: &'static str, out_rate: u32) -> CallVoice {
        CallVoice {
            id,
            out_rate: out_rate.max(1),
            dec: None,
            missing: false,
            phase: 0.0,
            last: 0.0,
            have_last: false,
            pcm: Vec::new(),
            frames: 0,
            last_coded: Vec::new(),
            lost: 0,
            gain: 1.0,
            level: 0.0,
        }
    }

    /// The codec id.
    pub fn id(&self) -> &'static str {
        self.id
    }

    /// Closes the decoder of the call (the next frame opens a new one).
    pub fn end_call(&mut self) {
        self.dec = None;
        self.phase = 0.0;
        self.have_last = false;
        self.forget();
    }

    /// Forgets the audio before (a pause, the end of a call): a lost frame after this is silent.
    fn forget(&mut self) {
        self.last_coded.clear();
        self.lost = 0;
        self.gain = 1.0;
        self.level = 0.0;
    }

    /// True while a decoder is open.
    pub fn in_call(&self) -> bool {
        self.dec.is_some()
    }

    /// Frames decoded since the start.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// True when the last try to open the decoder found no codec.
    pub fn missing(&self) -> bool {
        self.missing
    }

    /// The status line for the mode: "voice codec <id> missing" when the
    /// codec is not installed, else None.
    pub fn status(&self) -> Option<String> {
        self.missing
            .then(|| format!("voice codec {} missing", self.id))
    }

    /// Decodes one coded frame. Returns false when no codec is installed
    /// (nothing is decoded then).
    pub fn frame(&mut self, coded: &[u8]) -> bool {
        if self.dec.is_none() {
            self.dec = decoder(self.id);
            self.missing = self.dec.is_none();
            self.phase = 0.0;
            self.have_last = false;
        }
        let Some(d) = self.dec.as_mut() else {
            return false;
        };
        let rate = d.sample_rate().max(1);
        let pcm = d.decode(coded);
        self.frames += 1;
        let at = self.pcm.len();
        self.push(&pcm, rate);
        let out = &mut self.pcm[at..];
        // after a loss the level comes back to full over this frame
        ramp(out, self.gain, 1.0);
        self.level = rms(out);
        self.gain = 1.0;
        self.lost = 0;
        self.last_coded.clear();
        self.last_coded.extend_from_slice(coded);
        true
    }

    /// Adds silence of `ms` milliseconds (a pause inside a call).
    pub fn silence(&mut self, ms: u32) {
        let n = (u64::from(self.out_rate) * u64::from(ms) / 1000) as usize;
        self.pcm.extend(std::iter::repeat_n(0.0, n));
        self.have_last = false;
        self.forget();
    }

    /// Adds `ms` milliseconds for a frame that was lost inside speech (taken for signalling, or its check
    /// failed).
    ///
    /// When the codec has its own concealment ([`SpeechDecoder::conceal`]: the TETRA plug-ins that export
    /// `rusty_air_sdr_speech_conceal`), the codec makes the sound of each lost frame, as a TETRA radio does
    /// (EN 300 395-2 clause 4.2.3.2: the last good parameters again, 6 dB quieter each frame), for at most
    /// [`CODEC_CONCEAL_MAX`] frames in a row.
    ///
    /// Else the last good frame goes to the codec again: the decoder's state (its filters, pitch and gain memory)
    /// goes on without a break, and the next good frame follows on from it as it does on the air. The repeated audio
    /// is never louder than the frame before the loss and gets quieter frame by frame ([`CONCEAL_GAINS`]); the gain
    /// changes smoothly over each frame, so there is no step.
    ///
    /// Either way, a longer loss is silent, and so is a loss after a pause ([`CallVoice::silence`]) or at the start
    /// of a call.
    pub fn conceal(&mut self, ms: u32) {
        let n = (u64::from(self.out_rate) * u64::from(ms) / 1000) as usize;
        let end = self.pcm.len() + n;
        while self.pcm.len() < end {
            if !self.last_coded.is_empty()
                && self.lost < CODEC_CONCEAL_MAX
                && let Some(d) = self.dec.as_mut()
                && let rate = d.sample_rate().max(1)
                && let Some(pcm) = d.conceal()
            {
                if pcm.is_empty() {
                    break;
                }
                self.push(&pcm, rate);
                self.gain = 1.0;
                self.lost += 1;
                continue;
            }
            let target = CONCEAL_GAINS.get(self.lost).copied();
            let (Some(g), false, Some(d)) = (target, self.last_coded.is_empty(), self.dec.as_mut())
            else {
                break;
            };
            let rate = d.sample_rate().max(1);
            let pcm = d.decode(&self.last_coded);
            if pcm.is_empty() {
                break;
            }
            let at = self.pcm.len();
            self.push(&pcm, rate);
            let out = &mut self.pcm[at..];
            // never louder than the audio before the loss
            let g = g * (self.level / rms(out).max(1e-9)).min(1.0);
            ramp(out, self.gain, g);
            self.gain = g;
            self.lost += 1;
        }
        if self.pcm.len() < end {
            // nothing (more) to repeat: silence, and the next speech fades in
            self.pcm.resize(end, 0.0);
            self.last_coded.clear();
            self.gain = 0.0;
            self.have_last = false;
        }
        self.pcm.truncate(end);
    }

    /// Linear interpolation from `rate` to the output rate (the C++ app
    /// does the same for its 8 to 48 kHz step).
    fn push(&mut self, pcm: &[i16], rate: u32) {
        if pcm.is_empty() {
            return;
        }
        let step = f64::from(rate) / f64::from(self.out_rate);
        let mut prev = if self.have_last { self.last } else { 0.0 };
        if !self.have_last {
            self.phase = 0.0;
        }
        for &s in pcm {
            let cur = f32::from(s) / 32768.0;
            // output samples between prev (t = 0) and cur (t = 1)
            while self.phase < 1.0 {
                let t = self.phase as f32;
                self.pcm.push(prev + (cur - prev) * t);
                self.phase += step;
            }
            self.phase -= 1.0;
            prev = cur;
        }
        self.last = prev;
        self.have_last = true;
    }

    /// The audio collected since the last call, or None.
    pub fn take_audio(&mut self) -> Option<AudioBlock> {
        if self.pcm.is_empty() {
            return None;
        }
        Some(AudioBlock {
            rate: self.out_rate,
            channels: 1,
            samples: std::mem::take(&mut self.pcm),
        })
    }
}

/// Multiplies `x` by a gain that goes in a straight line from `from` to `to`.
fn ramp(x: &mut [f32], from: f32, to: f32) {
    if from == 1.0 && to == 1.0 {
        return;
    }
    let n = x.len().max(1) as f32;
    for (i, v) in x.iter_mut().enumerate() {
        *v *= from + (to - from) * (i + 1) as f32 / n;
    }
}

fn rms(x: &[f32]) -> f32 {
    if x.is_empty() {
        return 0.0;
    }
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

/// Adds `b` to the audio of a receiver's output (the same rate and
/// channels are kept; a block of another format replaces it).
pub fn append_audio(out: &mut Option<AudioBlock>, b: AudioBlock) {
    match out {
        Some(a) if a.rate == b.rate && a.channels == b.channels => a.samples.extend(b.samples),
        _ => *out = Some(b),
    }
}

/// The sound of one of the calls that a receiver hears at the same time (the time slots of DMR, P25 phase 2 or
/// TETRA), beside [`crate::RxOutput::audio`], which is the one call that plays. Each call can so be recorded on its own.
#[derive(Debug, Clone, Default)]
pub struct StreamAudio {
    /// The stream as the call decodes name it in their `slot` or `timeslot` field ("1", "2").
    pub stream: String,
    pub block: AudioBlock,
}

/// The sound of the calls of a receiver that hears several at once (one [`CallVoice`] per time slot): each slot's
/// sound goes to [`crate::RxOutput::streams`] as slot "1", "2" ..., and the `played` slot's also to the audio.
pub fn slot_audio(out: &mut crate::RxOutput, voices: &mut [CallVoice], played: Option<usize>) {
    for (i, v) in voices.iter_mut().enumerate() {
        if let Some(a) = v.take_audio() {
            if played == Some(i) {
                append_audio(&mut out.audio, a.clone());
            }
            out.streams.push(StreamAudio { stream: (i + 1).to_string(), block: a });
        }
    }
}

#[cfg(test)]
mod tests {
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
        // two lost frames: the codec's sound, as it is (no repeat of the last frame, no gain of our own)
        v.conceal(60);
        assert_eq!(*calls.lock().unwrap(), (1, 2));
        let a = level(&mut v);
        assert_eq!(
            (a.len(), a[10], a[230], a[250], a[470]),
            (480, 500, 500, 250, 250)
        );
        // the next good frame follows at full level
        v.frame(&[0; 137]);
        assert_eq!(level(&mut v)[100], 1000);
        // a long loss: at most CODEC_CONCEAL_MAX frames from the codec, then silence
        v.conceal(30 * 20);
        assert_eq!(calls.lock().unwrap().1, 2 + CODEC_CONCEAL_MAX);
        let a = level(&mut v);
        assert_eq!(a.len(), 240 * 20);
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
        v.take_audio();
        v.conceal(20);
        let a = v.take_audio().unwrap();
        // Tone gives 300 for frame [3; ..]: repeated at 0.7 at most
        let peak = a.samples.iter().fold(0f32, |m, x| m.max(x.abs())) * 32768.0;
        assert!(peak > 150.0 && peak <= 300.5, "{peak}");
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
}
