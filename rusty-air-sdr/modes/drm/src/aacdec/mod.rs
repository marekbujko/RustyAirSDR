// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! DRM AAC sound (ES 201 980 clause 5.3.1): AAC with the 960 transform and the error robustness tools of DRM, with or without SBR.
//!
//! The DRM frame is read here (side information, CRC, Huffman codeword reordering, the SBR data at the end of the frame, read backwards,
//! with its own CRC) and written again as an ordinary AAC-LC `raw_data_block` with the SBR data in a fill element; `rusty_aac` (the
//! decoder of DAB+ and TV sound) turns that into PCM. The references are FAAD2 2.11.2 built with DRM support (with one fix: see the
//! short-window note in `er.rs`) and fdk-aac 2.0.3, which decodes the AAC-LC stream written here to the same samples as the DRM frames
//! themselves. DRM's own parametric stereo (SBR extension 0) is read but not reconstructed: such services play in mono. MPEG parametric
//! stereo (SBR extension 2) goes to `rusty_aac`.

mod bits;
mod er;
mod huff;
mod sbr;
#[rustfmt::skip]
mod sbr_tables;
#[rustfmt::skip]
mod tables;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_stereo;

pub use er::FrameError;

/// The AAC Huffman codebooks (scale factors, spectral codebooks 1 to 11) as prefix trees, shared with the HD Radio HDC decoder of
/// `modes/hdr`.
/// HD Radio (HDC) SBR, which has DRM's SBR syntax: walked to see whether it carries parametric stereo.
pub mod hdc_sbr {
    /// The SBR reader of one HDC programme.
    pub struct HdcSbr {
        sbr: super::sbr::DrmSbr,
        /// Bits the last good SBR data took.
        pub used: usize,
    }

    impl HdcSbr {
        pub fn new(stereo: bool) -> Self {
            HdcSbr {
                sbr: super::sbr::DrmSbr::new_hdc(stereo),
                used: 0,
            }
        }

        /// The SBR data of a packet, MSB first in the first `bits` bits of `d`: `Some(ps)` when they read well, `ps` true when they carry
        /// parametric stereo (extension 0); `None` when they do not read (no header seen yet, cut or damaged).
        pub fn read(&mut self, d: &[u8], bits: usize) -> Option<bool> {
            let used = self.sbr.walk(d, bits)?;
            self.used = used;
            Some(self.sbr.drm_ps)
        }
    }
}

pub mod huffman {
    pub use super::huff::{Cb, Tree, cb, scale_tree, spec_tree};
}

/// Samples per channel of a core frame.
pub const FRAME: usize = er::FRAME;

/// What a frame gave.
#[derive(Clone, Debug, Default)]
pub struct Pcm {
    /// Interleaved samples in [-1, 1].
    pub samples: Vec<f32>,
    pub rate: u32,
    pub channels: u16,
}

/// What the SBR data of the last frame was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SbrState {
    /// SBR data present and its CRC good.
    pub ok: bool,
    /// DRM parametric stereo data seen (not reconstructed).
    pub drm_ps: bool,
}

/// The decoder of one DRM AAC audio stream.
pub struct DrmAacDecoder {
    rate: u32,
    sbr: bool,
    stereo: bool,
    dec: rusty_aac::AacDecoder,
    sbr_reader: sbr::DrmSbr,
    /// Window shape of the last good frame.
    shape: u32,
    next_shape: u32,
    /// The SBR data of the last frame.
    pub last_sbr: SbrState,
    /// The AAC-LC raw data block of the last frame that was decoded (empty after an error), for tools.
    pub last_raw: Vec<u8>,
}

/// The AudioSpecificConfig of the stream as `rusty_aac` takes it: AAC-LC with the 960 frame (and explicit SBR signalling).
pub fn asc(rate: u32, sbr: bool, stereo: bool) -> Vec<u8> {
    let idx = |r: u32| match r {
        96000 => 0u32,
        48000 => 3,
        24000 => 6,
        12000 => 9,
        _ => 15,
    };
    let mut o = bits::BitOut::default();
    let ch = if stereo { 2 } else { 1 };
    if sbr {
        o.put(5, 5);
        o.put(idx(rate), 4);
        o.put(ch, 4);
        o.put(idx(2 * rate), 4);
        o.put(2, 5);
    } else {
        o.put(2, 5);
        o.put(idx(rate), 4);
        o.put(ch, 4);
    }
    o.put(1, 1); // frameLengthFlag: 960
    o.put(0, 1); // dependsOnCoreCoder
    o.put(0, 1); // extensionFlag
    o.b
}

impl DrmAacDecoder {
    /// A decoder for a core rate of 12, 24 or 48 kHz; `sbr` from the SDC; `mode` the SDC audio mode (0 mono, 1 parametric stereo, 2 stereo).
    pub fn new(rate_hz: u32, sbr: bool, mode: i32) -> Option<Self> {
        if !matches!(rate_hz, 12000 | 24000 | 48000) || (sbr && rate_hz == 48000) {
            return None;
        }
        let stereo = mode == 2;
        let dec = rusty_aac::AacDecoder::with_config_bytes(&asc(rate_hz, sbr, stereo)).ok()?;
        Some(DrmAacDecoder {
            rate: rate_hz,
            sbr,
            stereo,
            dec,
            sbr_reader: sbr::DrmSbr::new(rate_hz, stereo),
            shape: 0,
            next_shape: 0,
            last_raw: Vec::new(),
            last_sbr: SbrState::default(),
        })
    }

    /// After bad SBR data, do as FAAD2 (no SBR until the next SBR header) instead of the default, which is fdk-aac's: only the damaged
    /// frame goes without SBR. For comparing with FAAD2.
    pub fn faad_sbr_resync(&mut self, on: bool) {
        self.sbr_reader.faad_resync = on;
    }

    /// Keep a text line per frame with the SBR data read (for comparing with an instrumented FAAD2).
    pub fn trace_sbr(&mut self, on: bool) {
        self.sbr_reader.trace = on.then(Vec::new);
    }

    /// The SBR trace lines since the last call.
    pub fn take_sbr_trace(&mut self) -> Vec<String> {
        self.sbr_reader
            .trace
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Core rate.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The AAC-LC raw data block of a DRM frame (`frame` without the CRC byte), for tools.
    pub fn transcode(&mut self, frame: &[u8], crc: u8) -> Result<Vec<u8>, FrameError> {
        let f = er::parse(frame, crc, self.rate, self.stereo)?;
        self.last_sbr = SbrState::default();
        let sbr_bits = if self.sbr {
            // FAAD2: at least the SBR CRC byte must follow the AAC part
            if f.used_bits + 8 > frame.len() * 8 {
                return Err(FrameError::SideInfo);
            }
            let r = self.sbr_reader.read(frame, f.used_bits);
            self.last_sbr = SbrState {
                ok: r.is_some(),
                drm_ps: self.sbr_reader.drm_ps,
            };
            r
        } else {
            None
        };
        let raw = er::write_raw(&f, frame, self.rate, sbr_bits.as_ref())?;
        self.next_shape = f.h.shape();
        Ok(raw)
    }

    /// Decode one frame. On an error nothing is decoded and, as in FAAD2, the filter bank starts again from silence (the next frame fades
    /// in by itself); the SBR header is kept (with `faad_sbr_resync`, SBR waits for the next header as in FAAD2). Concealment is the caller's.
    pub fn decode(&mut self, frame: &[u8], crc: u8) -> Result<Pcm, FrameError> {
        self.last_raw.clear();
        let r = self.transcode(frame, crc).and_then(|raw| {
            self.last_raw = raw;
            self.dec.decode(&self.last_raw, None).map_err(|e| {
                log::debug!("DRM AAC: the AAC decoder refused a frame: {e}");
                FrameError::Range
            })
        });
        match r {
            Ok(a) => {
                self.shape = self.next_shape;
                Ok(Pcm {
                    samples: a.samples,
                    rate: a.sample_rate,
                    channels: a.channels,
                })
            }
            Err(e) => {
                self.last_raw.clear();
                self.reset();
                Err(e)
            }
        }
    }

    /// Start again from silence (after a lost frame), keeping the SBR header (see [`Self::decode`]).
    pub fn reset(&mut self) {
        if let Ok(mut d) =
            rusty_aac::AacDecoder::with_config_bytes(&asc(self.rate, self.sbr, self.stereo))
        {
            let _ = d.decode(&er::silence(self.stereo, self.shape), None);
            self.dec = d;
        }
        self.sbr_reader.restart();
    }
}
