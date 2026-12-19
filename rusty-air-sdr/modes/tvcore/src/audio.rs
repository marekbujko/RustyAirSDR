// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Audio of the player: the elementary stream is cut into frames (MPEG audio headers, ADTS, LOAS) and decoded, then
//! resampled to 48 kHz mono or stereo. MPEG-1/2 layer I, II and III go to `symphonia`; AAC (ADTS or LATM in LOAS:
//! AAC-LC, HE-AAC with SBR, HE-AAC v2 with Parametric Stereo, mono to 5.1) goes to `rusty_aac`, the decoder DAB+ uses.
//! AC-4 (DVB, and ATSC 3.0 through the remux) goes to `rusty-air-sdr-ac4`, a Rust port of libac4dec.
//! All are pure Rust. AC-3, E-AC-3, DTS and DRA have no pure Rust decoder here (see README).

mod aac;
mod ac4;

use aac::{Aac, aac_frame_len, chained, same_aac_sync};
use rusty_air_sdr_dsp::AudioResampler;
use symphonia::core::audio::Channels;
use symphonia::core::codecs::audio::well_known::{CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3};
use symphonia::core::codecs::audio::{
    AudioCodecParameters, AudioDecoder as SymDecoder, AudioDecoderOptions,
};
use symphonia::core::packet::Packet;
use symphonia::core::units::{Duration, Timestamp};
use symphonia::default::codecs::MpaDecoder;

/// Output rate of the player.
pub const OUT_RATE: u32 = 48_000;

/// What the elementary stream is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCodec {
    /// MPEG-1 / MPEG-2 audio (layer I, II, III): stream types 0x03, 0x04.
    Mpeg,
    /// AAC: stream types 0x0F (ADTS) and 0x11 (LATM in LOAS), descriptor 0x7C. The transport is found from the
    /// bytes, so a stream labelled with the other one still plays.
    Aac,
    /// AC-4 in sync frames: stream type 0x06 with the DVB AC-4 descriptor.
    Ac4,
    /// Anything else (AC-3, E-AC-3, DTS, DRA): not decoded.
    Unsupported,
}

impl AudioCodec {
    /// From the codec name of a PMT stream.
    pub fn from_codec_name(name: &str) -> AudioCodec {
        match name {
            "MPEG-1 audio" | "MPEG audio" => AudioCodec::Mpeg,
            "AAC" | "HE-AAC" => AudioCodec::Aac,
            "AC-4" => AudioCodec::Ac4,
            _ => AudioCodec::Unsupported,
        }
    }
}

/// An MPEG audio frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MpaHeader {
    /// 1, 2 or 3.
    pub layer: u8,
    /// 1 MPEG-1, 2 MPEG-2, 25 MPEG-2.5.
    pub version: u8,
    pub rate: u32,
    pub kbps: u32,
    pub channels: u8,
    /// Bytes of the whole frame.
    pub frame_len: usize,
}

/// Parse an MPEG audio frame header (4 bytes); free format and reserved values give `None`.
pub fn mpa_header(h: &[u8]) -> Option<MpaHeader> {
    if h.len() < 4 || h[0] != 0xFF || h[1] & 0xE0 != 0xE0 {
        return None;
    }
    let ver = (h[1] >> 3) & 3;
    let layer = match (h[1] >> 1) & 3 {
        3 => 1,
        2 => 2,
        1 => 3,
        _ => return None,
    };
    let bi = (h[2] >> 4) as usize;
    let si = ((h[2] >> 2) & 3) as usize;
    if ver == 1 || bi == 0 || bi == 15 || si == 3 {
        return None;
    }
    const V1: [[u32; 15]; 3] = [
        [
            0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
        ],
        [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
        ],
        [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ],
    ];
    const V2: [[u32; 15]; 2] = [
        [
            0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
        ],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ];
    let (version, kbps) = match ver {
        3 => (1, V1[layer as usize - 1][bi]),
        2 => (2, V2[(layer != 1) as usize][bi]),
        _ => (25, V2[(layer != 1) as usize][bi]),
    };
    let rate = [44100, 48000, 32000][si]
        >> match version {
            1 => 0,
            2 => 1,
            _ => 2,
        };
    let pad = ((h[2] >> 1) & 1) as usize;
    let br = kbps as usize * 1000;
    let frame_len = match layer {
        1 => (12 * br / rate as usize + pad) * 4,
        3 if version != 1 => 72 * br / rate as usize + pad,
        _ => 144 * br / rate as usize + pad,
    };
    Some(MpaHeader {
        layer,
        version,
        rate,
        kbps,
        channels: if h[3] >> 6 == 3 { 1 } else { 2 },
        frame_len,
    })
}

/// Frames, decodes and resamples one audio elementary stream.
pub struct AudioDecoder {
    codec: AudioCodec,
    buf: Vec<u8>,
    dec: Option<Box<dyn SymDecoder>>,
    dec_key: (u32, u8, u8),
    aac: Option<Box<Aac>>,
    ac4: Option<Box<ac4::Ac4>>,
    /// The last AAC frame was followed by another header: the next one may be decoded before the one after it
    /// arrives. Cleared on a loss and on any skipped byte.
    locked: bool,
    rs: Vec<AudioResampler>,
    rs_rate: u32,
    channels: u16,
    out: Vec<f32>,
    scratch: Vec<f32>,
    /// Frames decoded.
    pub frames: u64,
    /// Frames the decoder refused.
    pub errors: u64,
    /// Rate and channels of the stream, once known.
    pub stream_rate: u32,
    pub stream_channels: u8,
    /// PTS (seconds) of the newest frame decoded.
    pub pts: Option<f64>,
}

/// Most output samples held (about 4 s of stereo).
const MAX_OUT: usize = OUT_RATE as usize * 2 * 4;

impl AudioDecoder {
    pub fn new(codec: AudioCodec) -> Self {
        AudioDecoder {
            codec,
            buf: Vec::new(),
            dec: None,
            dec_key: (0, 0, 0),
            aac: None,
            ac4: None,
            locked: false,
            rs: Vec::new(),
            rs_rate: 0,
            channels: 0,
            out: Vec::new(),
            scratch: Vec::new(),
            frames: 0,
            errors: 0,
            stream_rate: 0,
            stream_channels: 0,
            pts: None,
        }
    }

    pub fn codec(&self) -> AudioCodec {
        self.codec
    }

    /// Data was lost: drop the partial frame. An AAC decoder starts again, so that no frame is decoded with the
    /// state of the audio before the gap (overlap, SBR envelopes, prediction); the LATM configuration is kept.
    pub fn loss(&mut self) {
        self.buf.clear();
        self.locked = false;
        if let Some(a) = &mut self.aac {
            a.restart();
        }
        if let Some(a) = &mut self.ac4 {
            a.loss();
        }
    }

    /// Elementary stream bytes of one PES packet, with its PTS.
    pub fn push(&mut self, es: &[u8], pts: Option<f64>) {
        if self.codec == AudioCodec::Unsupported {
            return;
        }
        if self.codec == AudioCodec::Ac4 {
            self.push_ac4(es, pts);
            return;
        }
        if pts.is_some() {
            self.pts = pts;
        }
        self.buf.extend_from_slice(es);
        if self.buf.len() > 1 << 20 {
            self.buf.clear();
            return;
        }
        let mut pos = 0;
        loop {
            let rest = &self.buf[pos..];
            if rest.len() < 9 {
                break;
            }
            if self.codec == AudioCodec::Aac {
                let Some(len) = aac_frame_len(rest) else {
                    pos += 1;
                    self.locked = false;
                    continue;
                };
                // Out of lock a header counts only when the next two follow it, each where the one before says, so
                // that a false sync in the data is never decoded; in lock the next frame is decoded as soon as it is
                // complete (and the lock is lost when the header after it is not where it should be).
                if !self.locked {
                    match chained(rest, len) {
                        None => break,
                        Some(false) => {
                            pos += 1;
                            continue;
                        }
                        Some(true) => {}
                    }
                }
                if rest.len() < len {
                    break;
                }
                if rest.len() >= len + 4 && !same_aac_sync(rest, &rest[len..]) {
                    pos += 1;
                    self.locked = false;
                    continue;
                }
                self.locked = true;
                let frame = rest[..len].to_vec();
                pos += len;
                self.decode_aac(&frame);
                continue;
            }
            let Some(h) = mpa_header(rest) else {
                pos += 1;
                continue;
            };
            let len = h.frame_len;
            if !(4..=8192).contains(&len) {
                pos += 1;
                continue;
            }
            if rest.len() < len {
                break;
            }
            // the next frame must follow (when it is already here)
            if rest.len() >= len + 2 && !(rest[len] == 0xFF && rest[len + 1] & 0xE0 == 0xE0) {
                pos += 1;
                continue;
            }
            let frame = rest[..len].to_vec();
            pos += len;
            self.decode(&frame, (h.rate, h.channels, h.layer));
        }
        self.buf.drain(..pos);
    }

    /// AC-4: the decoder gives each frame `ac4::LOOKAHEAD` frames later, with the PTS of the frame it is, so the
    /// clock follows the sound that plays. A frame the decoder concealed counts as an error.
    fn push_ac4(&mut self, es: &[u8], pts: Option<f64>) {
        let mut dec = self.ac4.take().unwrap_or_else(|| Box::new(ac4::Ac4::new()));
        dec.push(es, pts, |f, p| {
            if !ac4::frame_ok(f) {
                self.errors += 1;
            }
            if p.is_some() {
                self.pts = p;
            }
            if f.n_channels == 0 || f.n_samples == 0 || f.sample_rate <= 0 {
                return;
            }
            let ch = f.n_channels;
            self.scratch.clear();
            for i in 0..f.n_samples {
                for c in 0..ch {
                    self.scratch.push(f.pcm[c][i] as f32);
                }
            }
            self.emit(f.sample_rate as u32, ch);
        });
        self.ac4 = Some(dec);
    }

    /// One ADTS or LOAS frame through `rusty_aac`. A frame the decoder refuses leaves it usable for the next one.
    fn decode_aac(&mut self, frame: &[u8]) {
        let aac = self.aac.get_or_insert_with(Box::default);
        match aac.decode(frame) {
            Ok(a) if a.channels > 0 && a.sample_rate > 0 && !a.samples.is_empty() => {
                self.scratch.clear();
                self.scratch.extend_from_slice(&a.samples);
                self.emit(a.sample_rate, a.channels as usize);
            }
            Ok(_) => {}
            Err(_) => self.errors += 1,
        }
    }

    fn decode(&mut self, data: &[u8], key: (u32, u8, u8)) {
        if self.dec.is_none() || self.dec_key != key {
            let mut p = AudioCodecParameters::new();
            p.sample_rate = Some(key.0);
            p.channels = Some(if key.1 == 1 {
                Channels::Positioned(symphonia::core::audio::Position::FRONT_CENTER)
            } else {
                stereo()
            });
            p.codec = match key.2 {
                1 => CODEC_ID_MP1,
                3 => CODEC_ID_MP3,
                _ => CODEC_ID_MP2,
            };
            let opts = AudioDecoderOptions::default();
            self.dec = MpaDecoder::try_new(&p, &opts)
                .ok()
                .map(|d| Box::new(d) as Box<dyn SymDecoder>);
            self.dec_key = key;
            if self.dec.is_none() {
                self.errors += 1;
                return;
            }
        }
        let Some(dec) = self.dec.as_mut() else { return };
        let pkt = Packet::new(0, Timestamp::new(0), Duration::new(0), data.to_vec());
        let (rate, ch) = match dec.decode(&pkt) {
            Ok(buf) => {
                let rate = buf.spec().rate();
                let ch = buf.spec().channels().count();
                buf.copy_to_vec_interleaved::<f32>(&mut self.scratch);
                (rate, ch)
            }
            Err(_) => {
                self.errors += 1;
                return;
            }
        };
        if ch == 0 || rate == 0 {
            return;
        }
        self.emit(rate, ch);
    }

    /// The decoded frame in `scratch` (interleaved, `ch` channels at `rate`): down-mixed, resampled, queued.
    fn emit(&mut self, rate: u32, ch: usize) {
        self.frames += 1;
        self.stream_rate = rate;
        self.stream_channels = ch.min(255) as u8;
        let out_ch: u16 = if ch == 1 { 1 } else { 2 };
        if out_ch != self.channels || rate != self.rs_rate {
            self.out.clear();
            self.channels = out_ch;
            self.rs_rate = rate;
            self.rs = (0..out_ch)
                .map(|_| AudioResampler::new(rate as f64, OUT_RATE as f64))
                .collect();
        }
        // down-mix to mono or stereo (more channels: front left / right with the centre)
        let frames = self.scratch.len() / ch;
        let mut planes: Vec<Vec<f32>> = vec![Vec::with_capacity(frames); out_ch as usize];
        for f in self.scratch.chunks_exact(ch) {
            let clean = |v: f32| {
                if v.is_finite() {
                    v.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            };
            if ch == 1 {
                planes[0].push(clean(f[0]));
            } else if ch == 2 {
                planes[0].push(clean(f[0]));
                planes[1].push(clean(f[1]));
            } else {
                let c = f[2] * 0.707;
                planes[0].push(clean((f[0] + c) * 0.7));
                planes[1].push(clean((f[1] + c) * 0.7));
            }
        }
        let mut res: Vec<Vec<f32>> = Vec::with_capacity(planes.len());
        for (k, pl) in planes.iter().enumerate() {
            let mut o = Vec::new();
            if rate == OUT_RATE {
                o.extend_from_slice(pl);
            } else {
                self.rs[k].process(pl, &mut o);
            }
            res.push(o);
        }
        let n = res.iter().map(|v| v.len()).min().unwrap_or(0);
        for i in 0..n {
            for r in &res {
                self.out.push(r[i]);
            }
        }
        if self.out.len() > MAX_OUT {
            let cut = (self.out.len() - MAX_OUT) / out_ch as usize * out_ch as usize;
            self.out.drain(..cut);
        }
    }

    /// Output channels (1 or 2; 0 before the first frame).
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Take the 48 kHz interleaved samples decoded so far.
    pub fn take(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.out)
    }

    /// Samples waiting.
    pub fn pending(&self) -> usize {
        self.out.len()
    }
}

fn stereo() -> Channels {
    use symphonia::core::audio::Position;
    Channels::Positioned(Position::FRONT_LEFT | Position::FRONT_RIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpa_headers() {
        // MPEG-1 layer II, 128 kbps, 48 kHz, mono
        let h = mpa_header(&[0xFF, 0xFD, 0x84, 0xC0]).unwrap();
        assert_eq!(
            (h.layer, h.version, h.rate, h.kbps, h.channels, h.frame_len),
            (2, 1, 48000, 128, 1, 384)
        );
        assert!(mpa_header(&[0xFF, 0xFD, 0xF4, 0xC0]).is_none());
        assert!(mpa_header(&[0, 0, 0, 0]).is_none());
        let len = aac_frame_len(&[0xFF, 0xF1, 0x4C, 0x80, 0x2E, 0x7F, 0xFC]).unwrap();
        assert_eq!(len, 0x2E << 3 | 3);
        // LOAS: 13-bit length after the 11-bit sync
        assert_eq!(aac_frame_len(&[0x56, 0xE1, 0x23]), Some(3 + 0x123));
        assert_eq!(
            aac_frame_len(&[0x56, 0xFF, 0xFF]),
            Some(8194),
            "the longest LOAS frame"
        );
        assert_eq!(aac_frame_len(&[0x56, 0xE0, 0x00]), None);
        // sampling frequency index 15
        assert!(aac_frame_len(&[0xFF, 0xF1, 0x7C, 0x80, 0x2E, 0x7F, 0xFC]).is_none());
    }

    #[test]
    fn junk_does_not_panic() {
        for c in [AudioCodec::Mpeg, AudioCodec::Aac, AudioCodec::Ac4] {
            let mut d = AudioDecoder::new(c);
            let mut x = 12345u32;
            let junk: Vec<u8> = (0..100_000)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    if x.is_multiple_of(7) { 0xFF } else { x as u8 }
                })
                .collect();
            for ch in junk.chunks(1000) {
                d.push(ch, None);
            }
            let _ = d.take();
        }
    }
}
