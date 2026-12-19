// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! HD Radio audio (HDC): the AAC variant of NRSC-5, a 22.05 kHz core of 1024 lines with SBR to 44.1 kHz.
//!
//! Each HDC packet is read here (`syntax`) and written again, bit for bit, as an AAC-LC `raw_data_block` with the SBR data in an MPEG fill
//! element; `rusty_aac` (the decoder of DAB+, DRM and TV sound) turns that into PCM. The reference is FAAD2 2.11.2 with nrsc5's HDC patch
//! (`support/faad2-hdc-support.patch`), which the C++ OnAir loaded as `libfaad_hdc`. Stock FAAD2 and FFmpeg decode the stream written here
//! to the same samples as FAAD2-HDC decodes the packets themselves (see `tests`), so the rewrite loses nothing; what is left is
//! `rusty_aac`'s own decoding.
//!
//! HDC's parametric stereo (FAAD2's DRM parametric stereo with 32 time slots, sent in the SBR data of a mono core) is not reconstructed:
//! such a programme plays in mono. The SBR data of mono packets are walked with `modes/drm`'s SBR reader (HDC's SBR syntax is DRM's), so
//! [`HdcDecoder::ps_seen`] says when parametric stereo is there.
//!
//! A damaged packet can pass the 8-bit CRC (about 1 in 256 do) and still parse; such packets often decode to samples far over full scale.
//! A packet peaking over [`MAX_PEAK`] is refused ([`FrameError::Loud`]) and concealed like a lost one.

mod bits;
#[doc(hidden)]
pub mod repack;
mod syntax;
#[cfg(test)]
mod tests;

pub use syntax::FrameError;

/// Output frames (per channel) of a packet.
pub const FRAME_OUT: usize = 2 * syntax::FRAME;
/// Output sample rate.
pub const RATE_OUT: u32 = 44_100;
/// The loudest sample a packet may have (full scale is 1). Real stations peak a little over full scale (KUT: 1.13) after SBR; damaged
/// packets that get through go to thousands.
pub const MAX_PEAK: f32 = 2.0;

/// The AudioSpecificConfig `rusty_aac` is built with: SBR (explicit) over AAC-LC at 22.05 kHz, 1024 lines (without SBR for the core-only
/// tool mode).
fn asc(stereo: bool, sbr: bool) -> Vec<u8> {
    let mut o = bits::BitOut::default();
    let ch = if stereo { 2 } else { 1 };
    if sbr {
        o.put(5, 5); // SBR
        o.put(7, 4); // 22050 Hz
        o.put(ch, 4);
        o.put(4, 4); // 44100 Hz
    }
    o.put(2, 5); // AAC-LC
    if !sbr {
        o.put(7, 4);
        o.put(ch, 4);
    }
    o.put(0, 3); // frameLengthFlag, dependsOnCoreCoder, extensionFlag
    o.b
}

/// The decoder of one HDC programme.
pub struct HdcDecoder {
    dec: Option<(bool, rusty_aac::AacDecoder)>,
    /// Walks the SBR data of mono packets, for parametric stereo.
    ps_reader: rusty_air_sdr_mode_drm::aacdec::hdc_sbr::HdcSbr,
    shape: u32,
    core_only: bool,
    /// Interleaved stereo output of the last packet, in [-1, 1].
    pub samples: Vec<f32>,
    /// The AAC-LC raw data block of the last packet (empty after an error), for tools.
    pub last_raw: Vec<u8>,
    /// Block type of the last good packet (2 and 7 stereo, 0, 1, 5 and 6 mono).
    pub block_type: u32,
    /// The last packet had SBR data.
    pub sbr: bool,
    /// The last good packet is mono with parametric stereo data (played in mono).
    pub ps_seen: bool,
}

impl Default for HdcDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl HdcDecoder {
    pub fn new() -> Self {
        HdcDecoder {
            dec: None,
            ps_reader: rusty_air_sdr_mode_drm::aacdec::hdc_sbr::HdcSbr::new(false),
            shape: 0,
            core_only: false,
            samples: Vec::new(),
            last_raw: Vec::new(),
            block_type: 0,
            sbr: false,
            ps_seen: false,
        }
    }

    /// For tools: leave the SBR data out and give the 22.05 kHz core (1024 stereo frames per packet), to compare the core alone.
    pub fn core_only(&mut self, on: bool) {
        self.core_only = on;
        self.dec = None;
    }

    /// Decode one packet (as layer 2 gives it, without the CRC byte) into [`Self::samples`]: 2048 stereo frames at 44.1 kHz. On an error
    /// nothing is decoded and the decoder starts again from silence, as after a lost packet.
    pub fn decode(&mut self, packet: &[u8]) -> Result<&[f32], FrameError> {
        self.samples.clear();
        self.last_raw.clear();
        let f = match syntax::parse(packet) {
            Ok(f) => f,
            Err(e) => {
                self.reset();
                return Err(e);
            }
        };
        let (raw, sbr) = syntax::write_raw(&f, packet, !self.core_only);
        let stereo = f.h.stereo;
        if self.dec.as_ref().map(|d| d.0) != Some(stereo) {
            self.dec = rusty_aac::AacDecoder::with_config_bytes(&asc(stereo, !self.core_only))
                .ok()
                .map(|d| (stereo, d));
        }
        let Some((_, dec)) = self.dec.as_mut() else {
            return Err(FrameError::Decoder);
        };
        match dec.decode(&raw, None) {
            Ok(a) if !a.samples.iter().all(|v| v.is_finite()) => {
                log::debug!("HDC: the decoder gave samples that are not finite");
                self.reset();
                Err(FrameError::Decoder)
            }
            Ok(a) if a.samples.iter().any(|v| v.abs() > MAX_PEAK) => {
                log::debug!("HDC: a packet decoded far over full scale (damaged)");
                self.reset();
                Err(FrameError::Loud)
            }
            Ok(a) => {
                self.shape = f.h.shape;
                self.block_type = f.h.block_type;
                self.sbr = sbr;
                self.ps_seen = false;
                if let (false, Some((from, to))) = (stereo, f.sbr) {
                    let src = bits::BitIn::new(packet);
                    let mut o = bits::BitOut::default();
                    o.bits_from(&src, from, to);
                    self.ps_seen = self.ps_reader.read(&o.b, o.n) == Some(true);
                }
                let ch = a.channels.max(1) as usize;
                let frames = a.samples.len() / ch;
                self.samples.reserve(frames * 2);
                for i in 0..frames {
                    let l = a.samples[i * ch];
                    let r = if ch > 1 { a.samples[i * ch + 1] } else { l };
                    self.samples.push(l);
                    self.samples.push(r);
                }
                self.last_raw = raw;
                Ok(&self.samples)
            }
            Err(e) => {
                log::debug!("HDC: the AAC decoder refused a packet: {e}");
                self.reset();
                Err(FrameError::Decoder)
            }
        }
    }

    /// Start again from silence (after a lost or bad packet). The filter bank overlap is cleared and the last window shape kept, so the
    /// next packet fades in.
    pub fn reset(&mut self) {
        if let Some((stereo, _)) = self.dec
            && let Ok(mut d) =
                rusty_aac::AacDecoder::with_config_bytes(&asc(stereo, !self.core_only))
        {
            let _ = d.decode(&syntax::silence(stereo, self.shape), None);
            self.dec = Some((stereo, d));
        }
    }
}
