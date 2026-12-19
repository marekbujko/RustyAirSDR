// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Copyright (C) 2003-2005 M. Bakker, Nero AG, http://www.nero.com (FAAD2: libfaad/syntax.c, hcr.c, huffman.c)
//
// The Huffman codeword reordering follows FAAD2 2.11.2 (hcr.c, huffman_spectral_data_2), step by step, so that damaged frames give the
// same spectrum as the reference decoder. FAAD2 is GPL-2.0-or-later; this file keeps that licence (RustyAirSDR as a whole is GPL-3.0-or-later).
// FAAD2's notice: "Commercial non-GPL licensing of this software is possible. For more info contact Nero AG through Mpeg4AAClicense@nero.com."

//! The DRM AAC frame (ES 201 980 clause 5.3.1; ISO/IEC 14496-3 ER AAC with the 960 transform, the error robustness tools VCB11 and HCR and
//! no RVLC) read into its side information and quantised spectrum, and written again as an ordinary AAC-LC `raw_data_block` (single channel
//! or channel pair element), which `rusty_aac` decodes. What is left of the frame after the spectral data is the SBR data (read backwards).
//!
//! Layout (FAAD2 `DRM_aac_scalable_main_element`): CRC byte (given separately here), ics_reserved_bit, window_sequence, window_shape,
//! max_sfb, scale_factor_grouping (short windows), for stereo ms_mask_present and ms_used; then per channel tns_data_present, one unused
//! bit, global_gain, section data (5-bit codebooks, VCB11 sections have no length), scale factors, length_of_reordered_spectral_data,
//! length_of_longest_codeword; then the TNS data of each channel (the CRC covers everything up to here); then the reordered spectral data
//! of each channel.

use super::bits::{BitIn, BitOut, crc8_bits};
use super::huff::{cb, index, scale_tree, spec_tree, values};
use super::tables::*;

#[path = "hcr.rs"]
mod hcr;
#[cfg(test)]
#[path = "lc2drm.rs"]
pub(crate) mod lc2drm;
#[path = "raw.rs"]
mod raw;
use hcr::hcr;
pub(crate) use raw::{silence, write_raw};

/// Lines of a frame.
pub(crate) const FRAME: usize = 960;
const SHORT: usize = FRAME / 8;

/// Why a frame was not decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// The side information does not parse (FAAD2 errors 4, 15, 16, 26, 29, 32).
    SideInfo,
    /// The CRC over the side information and TNS data failed (FAAD2 error 28).
    Crc,
    /// The reordered spectral data do not decode (FAAD2 error 10).
    Spectrum,
    /// A value the AAC-LC bitstream cannot carry (a damaged escape).
    Range,
}

#[derive(Clone, Copy, Default)]
struct Sect {
    cb: u8,
    start: u8,
    end: u8,
}

/// One channel.
#[derive(Clone)]
pub(crate) struct Ics {
    gg: u32,
    tns: bool,
    sect: [Vec<Sect>; 8],
    /// Scale factor code symbols, in the order of coding.
    sf_sym: Vec<u32>,
    len: usize,
    longest: usize,
    tns_from: usize,
    tns_to: usize,
    /// The quantised spectrum in FAAD2's order (groups one after the other; in a group, band by band with the windows interleaved).
    pub(crate) q: Vec<i32>,
}

impl Default for Ics {
    fn default() -> Self {
        Ics {
            gg: 0,
            tns: false,
            sect: Default::default(),
            sf_sym: Vec::new(),
            len: 0,
            longest: 0,
            tns_from: 0,
            tns_to: 0,
            q: vec![0; FRAME],
        }
    }
}

/// The parts of a frame both channels share.
#[derive(Clone, Default)]
pub(crate) struct Header {
    ws: u32,
    shape: u32,
    max_sfb: usize,
    grouping: u32,
    groups: usize,
    group_len: [usize; 8],
    ms_present: u32,
    ms_used: Vec<u8>,
}

impl Header {
    fn short(&self) -> bool {
        self.ws == 2
    }
    pub(crate) fn shape(&self) -> u32 {
        self.shape
    }
}

/// The scale factor band offsets: long windows (960) or short windows (120), for the core rate.
fn swb(rate_hz: u32, short: bool) -> &'static [u16] {
    match (rate_hz, short) {
        (48000, false) => &SWB_960_48,
        (48000, true) => &SWB_120_48,
        (12000, false) => &SWB_960_16,
        (12000, true) => &SWB_120_16,
        (_, false) => &SWB_960_24,
        (_, true) => &SWB_120_24,
    }
}

/// A decoded frame.
pub(crate) struct Frame {
    pub(crate) h: Header,
    pub(crate) ch: Vec<Ics>,
    /// Bits of the frame (CRC byte not counted) read before the SBR data.
    pub(crate) used_bits: usize,
}

fn tns_skip(r: &mut BitIn, short: bool) {
    let nw = if short { 8 } else { 1 };
    for _ in 0..nw {
        let nf = r.get(if short { 1 } else { 2 });
        if nf == 0 {
            continue;
        }
        let res = r.get(1);
        for _ in 0..nf {
            r.get(if short { 4 } else { 6 });
            let order = r.get(if short { 3 } else { 5 });
            if order != 0 {
                r.get(1);
                let comp = r.get(1);
                let bits = res + 3 - comp;
                for _ in 0..order {
                    r.get(bits);
                }
            }
        }
    }
}

fn side_info(r: &mut BitIn, h: &Header, s: &mut Ics) -> Result<(), FrameError> {
    s.gg = r.get(8);
    // section data
    let (sbits, lim) = if h.short() { (3, 8 * 15) } else { (5, 51) };
    let esc = (1u32 << sbits) - 1;
    for g in 0..h.groups {
        let mut k = 0usize;
        let mut i = 0usize;
        while k < h.max_sfb {
            if i >= lim {
                return Err(FrameError::SideInfo);
            }
            let c = r.get(5);
            if c == 12 || c == 13 {
                // reserved, or noise (no PNS in DRM)
                return Err(FrameError::SideInfo);
            }
            let vcb11 = c == 11 || (16..=32).contains(&c);
            let mut len = 0usize;
            let mut incr = if vcb11 { 1 } else { r.get(sbits) };
            while incr == esc {
                len += incr as usize;
                if len > lim {
                    return Err(FrameError::SideInfo);
                }
                incr = r.get(sbits);
            }
            len += incr as usize;
            if len > lim || k + len > lim {
                return Err(FrameError::SideInfo);
            }
            s.sect[g].push(Sect {
                cb: c as u8,
                start: k as u8,
                end: (k + len) as u8,
            });
            k += len;
            i += 1;
        }
        if k != h.max_sfb {
            return Err(FrameError::SideInfo);
        }
    }
    // scale factors: one code for every band whose codebook is not 0 (intensity positions too)
    let mut sf = s.gg as i32;
    for g in 0..h.groups {
        for sc in &s.sect[g] {
            if sc.cb == 0 {
                continue;
            }
            for _ in sc.start..sc.end {
                let t = scale_tree()
                    .read(|| Some(r.get(1)))
                    .map_err(|_| FrameError::SideInfo)? as u32;
                if sc.cb != 14 && sc.cb != 15 {
                    sf += t as i32 - 60;
                    if !(0..=255).contains(&sf) {
                        return Err(FrameError::SideInfo);
                    }
                }
                s.sf_sym.push(t);
            }
        }
    }
    s.len = r.get(14) as usize;
    s.longest = (r.get(6) as usize).min(49);
    Ok(())
}

/// Parse a DRM AAC frame (`data` without its CRC byte) and decode its spectrum. `stereo`: a channel pair.
pub(crate) fn parse(data: &[u8], crc: u8, rate_hz: u32, stereo: bool) -> Result<Frame, FrameError> {
    let mut r = BitIn::new(data, data.len() * 8);
    let mut h = Header::default();
    if r.get(1) != 0 {
        return Err(FrameError::SideInfo);
    }
    h.ws = r.get(2);
    h.shape = r.get(1);
    let nswb = swb(rate_hz, h.short()).len() - 1;
    h.groups = 1;
    h.group_len[0] = 1;
    if h.short() {
        h.max_sfb = r.get(4) as usize;
        h.grouping = r.get(7);
        for i in 0..7 {
            if (h.grouping >> (6 - i)) & 1 != 0 {
                h.group_len[h.groups - 1] += 1;
            } else {
                h.group_len[h.groups] = 1;
                h.groups += 1;
            }
        }
    } else {
        h.max_sfb = r.get(6) as usize;
    }
    if h.max_sfb > nswb {
        return Err(FrameError::SideInfo);
    }
    if stereo {
        h.ms_present = r.get(2);
        if h.ms_present == 3 {
            return Err(FrameError::SideInfo);
        }
        if h.ms_present == 1 {
            for _ in 0..h.groups * h.max_sfb {
                h.ms_used.push(r.get(1) as u8);
            }
        }
    }
    let nch = if stereo { 2 } else { 1 };
    let mut ch = vec![Ics::default(), Ics::default()];
    ch.truncate(nch);
    for (c, s) in ch.iter_mut().enumerate() {
        s.tns = r.get(1) != 0;
        // ltp_data_present: FAAD2's DRM build (no LTP) refuses the frame when the first channel's bit is set (its error 26) and reads the
        // second channel's bit without looking at it
        if r.get(1) != 0 && c == 0 {
            return Err(FrameError::SideInfo);
        }
        side_info(&mut r, &h, s)?;
        let max_len = if stereo { 6144 } else { 12288 };
        s.len = s.len.min(max_len);
    }
    for s in ch.iter_mut() {
        s.tns_from = r.pos;
        if s.tns {
            tns_skip(&mut r, h.short());
        }
        s.tns_to = r.pos;
    }
    // the CRC covers the frame up to here
    if crc8_bits(&r, 0, r.pos) != crc {
        return Err(FrameError::Crc);
    }
    for s in ch.iter_mut() {
        hcr(&mut r, &h, s, rate_hz)?;
    }
    let used_bits = r.pos;
    Ok(Frame { h, ch, used_bits })
}
