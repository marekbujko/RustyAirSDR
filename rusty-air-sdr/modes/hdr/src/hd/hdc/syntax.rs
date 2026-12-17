// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Copyright (C) 2003-2005 M. Bakker, Nero AG, http://www.nero.com (FAAD2: libfaad/syntax.c, sbr_syntax.c)
// Copyright (C) Clayton Smith and nrsc5 contributors (nrsc5 support/faad2-hdc-support.patch: hdc_data_block, hdc_data_frame)
//
// The HDC frame layout follows FAAD2 2.11.2 with nrsc5's HDC patch, read for read, so that a frame FAAD2-HDC refuses is refused here
// too. FAAD2 is GPL-2.0-or-later (its notice: "Commercial non-GPL licensing of this software is possible. For more info contact Nero AG
// through Mpeg4AAClicense@nero.com."); nrsc5's patch is GPL-3.0-or-later; so is this file.

//! The HDC frame read into its parts and written again as an ordinary AAC-LC `raw_data_block` (single channel or channel pair element at
//! 22.05 kHz) with the SBR data in an MPEG fill element, which `rusty_aac` decodes. Nothing is requantised: the Huffman code words are
//! walked only to find where each part ends and are then copied bit for bit.
//!
//! HDC layout (nrsc5's `hdc_data_block`): block type (3 bits: 2 and 7 stereo, 0, 1, 5 and 6 mono), `ics_reserved_bit`, window shape,
//! window sequence (shape before sequence, the reverse of AAC), max_sfb, scale_factor_grouping (short windows), for stereo
//! ms_mask_present and ms_used (both channels share the ics); then `tns_data_present` and the TNS data of each channel (on long windows
//! `n_filt` is not sent and is 1); then per channel global gain, section data and scale factors, and its spectral data; then, when the next
//! three bits are a fill element id, one flag bit and the SBR data up to the end of the frame. The SBR data has no `bs_extension_type`
//! and, for a single channel, one more bit after `bs_data_extra`.

use super::bits::{BitIn, BitOut};
use rusty_air_sdr_mode_drm::aacdec::huffman::{cb, scale_tree, spec_tree};

/// Lines of a long window at 22.05 kHz, and of a short one.
pub(crate) const FRAME: usize = 1024;

/// Scale factor band offsets for 22.05 and 24 kHz (ISO/IEC 14496-3 table 4.131 and 4.143), long and short windows.
const SWB_LONG: [u16; 48] = [
    0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 52, 60, 68, 76, 84, 92, 100, 108, 116, 124, 136,
    148, 160, 172, 188, 204, 220, 240, 260, 284, 308, 336, 364, 396, 432, 468, 508, 552, 600, 652,
    704, 768, 832, 896, 960, 1024,
];
const SWB_SHORT: [u16; 16] = [
    0, 4, 8, 12, 16, 20, 24, 28, 36, 44, 52, 64, 76, 92, 108, 128,
];

const EIGHT_SHORT: u32 = 2;
const ZERO_HCB: u32 = 0;
const NOISE_HCB: u32 = 13;
const INTENSITY_HCB2: u32 = 14;
const INTENSITY_HCB: u32 = 15;
const ID_FIL: u32 = 6;

/// The sections of each window group: (codebook, first band, end band).
pub(crate) type Sections = Vec<Vec<(u32, usize, usize)>>;

/// Why a frame was not decoded (FAAD2's error numbers in brackets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// `ics_reserved_bit` set, ms_mask_present 3, codebook 12 or sections that do not end at max_sfb (32).
    Reserved,
    /// max_sfb above the bands of the window (16), or too many or too long sections (15).
    Bands,
    /// A code word that is not in a codebook (8, 9, 10).
    Huffman,
    /// The frame ends before its parts do.
    Short,
    /// A noise (PNS) band, which FAAD2-HDC refuses (29).
    Noise,
    /// A scale factor out of 0..=255 (4).
    Range,
    /// The AAC decoder refused the frame, or what it gave was not finite (a damaged packet that got through).
    Decoder,
    /// The packet decoded far louder than full scale (over [`super::MAX_PEAK`]): a damaged packet that passed the 8-bit CRC and still
    /// parsed.
    Loud,
}

/// The shared ics information of the frame.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Header {
    pub(crate) block_type: u32,
    pub(crate) stereo: bool,
    pub(crate) shape: u32,
    pub(crate) ws: u32,
    pub(crate) max_sfb: usize,
    pub(crate) grouping: u32,
    pub(crate) groups: usize,
    pub(crate) group_len: [usize; 8],
    pub(crate) ms_present: u32,
    /// Bit range of the ms_used flags.
    pub(crate) ms_from: usize,
    pub(crate) ms_to: usize,
}

impl Header {
    pub(crate) fn short(&self) -> bool {
        self.ws == EIGHT_SHORT
    }
}

/// TNS data of one channel as read (to be written with `n_filt` on long windows).
#[derive(Clone, Debug, Default)]
pub(crate) struct Tns {
    pub(crate) present: bool,
    /// For each window: n_filt and the bit range after n_filt (coef_res, filters).
    pub(crate) win: Vec<(u32, usize, usize)>,
}

/// One channel: the bit ranges of global gain + section data + scale factors and of the spectral data.
#[derive(Clone, Debug, Default)]
struct Chan {
    tns: Tns,
    side: (usize, usize),
    spec: (usize, usize),
}

/// A read frame.
#[derive(Clone, Debug)]
pub(crate) struct Frame {
    pub(crate) h: Header,
    ch: Vec<Chan>,
    /// Bit range of the SBR data (after the fill element id and its flag), when there is one.
    pub(crate) sbr: Option<(usize, usize)>,
}

fn ics_header(r: &mut BitIn, stereo: bool) -> Result<Header, FrameError> {
    let mut h = Header {
        stereo,
        ..Default::default()
    };
    if r.get(1) != 0 {
        return Err(FrameError::Reserved);
    }
    h.shape = r.get(1);
    h.ws = r.get(2);
    if h.short() {
        h.max_sfb = r.get(4) as usize;
        h.grouping = r.get(7);
        h.groups = 1;
        h.group_len[0] = 1;
        for i in 0..7 {
            if (h.grouping >> (6 - i)) & 1 != 0 {
                h.group_len[h.groups - 1] += 1;
            } else {
                h.groups += 1;
                h.group_len[h.groups - 1] = 1;
            }
        }
        if h.max_sfb > SWB_SHORT.len() - 1 {
            return Err(FrameError::Bands);
        }
    } else {
        h.max_sfb = r.get(6) as usize;
        h.groups = 1;
        h.group_len[0] = 1;
        if h.max_sfb > SWB_LONG.len() - 1 {
            return Err(FrameError::Bands);
        }
    }
    if stereo {
        h.ms_present = r.get(2);
        if h.ms_present == 3 {
            return Err(FrameError::Reserved);
        }
        h.ms_from = r.pos;
        if h.ms_present == 1 {
            r.skip(h.groups * h.max_sfb);
        }
        h.ms_to = r.pos;
    }
    Ok(h)
}

/// FAAD2 `tns_data` with the HDC change: n_filt is 1 on long windows.
pub(crate) fn tns(r: &mut BitIn, h: &Header) -> Tns {
    let mut t = Tns {
        present: true,
        win: Vec::new(),
    };
    let (windows, length_bits, order_bits) = if h.short() { (8, 4, 3) } else { (1, 6, 5) };
    for _ in 0..windows {
        let n_filt = if h.short() { r.get(1) } else { 1 };
        let from = r.pos;
        if n_filt != 0 {
            let coef_res = r.get(1);
            for _ in 0..n_filt {
                r.skip(length_bits);
                let order = r.get(order_bits);
                if order != 0 {
                    r.skip(1); // direction
                    let compress = r.get(1);
                    let bits = 3 + coef_res - compress;
                    r.skip((bits * order) as usize);
                }
            }
        }
        t.win.push((n_filt, from, r.pos));
    }
    t
}

/// Section data and scale factors (FAAD2 `section_data`, `decode_scale_factors` as built for HDC, which defines DRM: noise bands are
/// refused); returns the sections as (codebook, start, end) per group.
fn side(r: &mut BitIn, h: &Header) -> Result<Sections, FrameError> {
    let gg = r.get(8) as i32;
    sections(r, h, gg)
}

/// Section data and scale factors after the global gain `gg`.
pub(crate) fn sections(r: &mut BitIn, h: &Header, gg: i32) -> Result<Sections, FrameError> {
    let (sbits, lim) = if h.short() { (3u32, 8 * 15) } else { (5, 51) };
    let esc = (1u32 << sbits) - 1;
    let mut sect = vec![Vec::new(); h.groups];
    for s in sect.iter_mut() {
        let mut k = 0usize;
        while k < h.max_sfb {
            if r.bad {
                return Err(FrameError::Short);
            }
            if s.len() >= lim {
                return Err(FrameError::Bands);
            }
            let c = r.get(4);
            if c == 12 {
                return Err(FrameError::Reserved);
            }
            if c == NOISE_HCB {
                return Err(FrameError::Noise);
            }
            let mut len = 0usize;
            let mut inc = r.get(sbits);
            while inc == esc {
                len += inc as usize;
                if len > lim {
                    return Err(FrameError::Bands);
                }
                inc = r.get(sbits);
                if r.bad {
                    return Err(FrameError::Short);
                }
            }
            len += inc as usize;
            if len > lim || k + len > lim {
                return Err(FrameError::Bands);
            }
            s.push((c, k, k + len));
            k += len;
        }
        if k != h.max_sfb {
            return Err(FrameError::Reserved);
        }
    }
    let mut sf = gg;
    for s in &sect {
        for &(c, a, b) in s {
            for _ in a..b {
                if c == ZERO_HCB {
                    continue;
                }
                let t = scale_tree().read(|| r.next_bit()).map_err(|out| {
                    if out {
                        FrameError::Short
                    } else {
                        FrameError::Huffman
                    }
                })? as i32;
                if c != INTENSITY_HCB && c != INTENSITY_HCB2 {
                    sf += t - 60;
                    if !(0..=255).contains(&sf) {
                        return Err(FrameError::Range);
                    }
                }
            }
        }
    }
    if r.bad {
        return Err(FrameError::Short);
    }
    Ok(sect)
}

/// Walks the spectral data (FAAD2 `spectral_data`).
pub(crate) fn spectral(r: &mut BitIn, h: &Header, sect: &Sections) -> Result<(), FrameError> {
    let sw: &[u16] = if h.short() { &SWB_SHORT } else { &SWB_LONG };
    for (g, s) in sect.iter().enumerate() {
        let gl = h.group_len[g];
        for &(c, a, b) in s {
            if matches!(c, ZERO_HCB | NOISE_HCB | INTENSITY_HCB | INTENSITY_HCB2) {
                continue;
            }
            let info = cb(c as usize);
            let lines = gl * (sw[b] - sw[a]) as usize;
            let tree = spec_tree(c as usize);
            let mut v = [0i32; 4];
            for _ in 0..lines / info.dim {
                let idx = tree.read(|| r.next_bit()).map_err(|out| {
                    if out {
                        FrameError::Short
                    } else {
                        FrameError::Huffman
                    }
                })?;
                let base = if info.signed {
                    2 * info.lav + 1
                } else {
                    info.lav + 1
                } as usize;
                let mut x = idx;
                for i in (0..info.dim).rev() {
                    v[i] = (x % base) as i32 - if info.signed { info.lav } else { 0 };
                    x /= base;
                }
                if !info.signed {
                    for &q in v.iter().take(info.dim) {
                        if q != 0 {
                            r.skip(1);
                        }
                    }
                }
                if c == 11 {
                    for &q in v.iter().take(2) {
                        if q == 16 {
                            let mut n = 4u32;
                            while r.get(1) == 1 {
                                n += 1;
                                if n > 31 || r.bad {
                                    return Err(FrameError::Huffman);
                                }
                            }
                            r.skip(n as usize);
                        }
                    }
                }
                if r.bad {
                    return Err(FrameError::Short);
                }
            }
        }
    }
    Ok(())
}

/// Reads an HDC frame.
pub(crate) fn parse(frame: &[u8]) -> Result<Frame, FrameError> {
    let mut r = BitIn::new(frame);
    let block_type = r.get(3);
    let stereo = matches!(block_type, 2 | 7);
    let mut h = ics_header(&mut r, stereo)?;
    h.block_type = block_type;
    let nch = if stereo { 2 } else { 1 };
    let mut ch = vec![Chan::default(); nch];
    for c in ch.iter_mut() {
        if r.get(1) != 0 {
            c.tns = tns(&mut r, &h);
        }
    }
    for c in ch.iter_mut() {
        let a = r.pos;
        let sect = side(&mut r, &h)?;
        c.side = (a, r.pos);
        let a = r.pos;
        spectral(&mut r, &h, &sect)?;
        c.spec = (a, r.pos);
    }
    if r.bad {
        return Err(FrameError::Short);
    }
    let mut sbr = None;
    if r.peek(3) == Some(ID_FIL) {
        r.skip(3);
        if r.get(1) == 1 && !r.bad {
            sbr = Some((r.pos, frame.len() * 8));
        }
    }
    Ok(Frame { h, ch, sbr })
}

fn put_ics_info(o: &mut BitOut, h: &Header) {
    o.put(0, 1);
    o.put(h.ws, 2);
    o.put(h.shape, 1);
    if h.short() {
        o.put(h.max_sfb as u32, 4);
        o.put(h.grouping, 7);
    } else {
        o.put(h.max_sfb as u32, 6);
        o.put(0, 1); // predictor_data_present
    }
}

fn put_ics(o: &mut BitOut, src: &BitIn, h: &Header, c: &Chan) {
    o.bits_from(src, c.side.0, c.side.0 + 8); // global_gain
    if !h.stereo {
        put_ics_info(o, h);
    }
    o.bits_from(src, c.side.0 + 8, c.side.1);
    o.put(0, 1); // pulse_data_present
    o.put(c.tns.present as u32, 1);
    if c.tns.present {
        for &(n_filt, a, b) in &c.tns.win {
            o.put(n_filt, if h.short() { 1 } else { 2 });
            o.bits_from(src, a, b);
        }
    }
    o.put(0, 1); // gain_control_data_present
    o.bits_from(src, c.spec.0, c.spec.1);
}

/// The SBR data of an HDC frame as MPEG `sbr_extension_data` without its extension type: the extra bit of a single channel element is
/// taken out. `None` when the data is cut short before that bit.
fn mpeg_sbr(src: &BitIn, from: usize, to: usize, stereo: bool) -> Option<BitOut> {
    let mut r = src.at(from, to);
    let mut o = BitOut::default();
    if !stereo {
        // sbr_header (FAAD2 sbr_header) when bs_header_flag is set, then bs_data_extra (+4) and the HDC bit
        if r.get(1) == 1 {
            r.skip(1 + 4 + 4 + 3 + 2);
            let extra1 = r.get(1);
            let extra2 = r.get(1);
            if extra1 == 1 {
                r.skip(5);
            }
            if extra2 == 1 {
                r.skip(6);
            }
        }
        if r.get(1) == 1 {
            r.skip(4);
        }
        if r.bad {
            return None;
        }
        let at = r.pos;
        o.bits_from(src, from, at);
        o.bits_from(src, at + 1, to);
    } else {
        o.bits_from(src, from, to);
    }
    Some(o)
}

/// Writes a read frame as an AAC-LC `raw_data_block`, with the SBR data in a fill element when `with_sbr`. The flag returned says whether
/// SBR data went in: SBR data longer than a fill element holds (269 bytes) are left out and the core plays alone, upsampled.
pub(crate) fn write_raw(f: &Frame, frame: &[u8], with_sbr: bool) -> (Vec<u8>, bool) {
    let src = BitIn::new(frame);
    let mut o = BitOut::default();
    if f.h.stereo {
        o.put(1, 3); // ID_CPE
        o.put(0, 4);
        o.put(1, 1); // common_window
        put_ics_info(&mut o, &f.h);
        o.put(f.h.ms_present, 2);
        o.bits_from(&src, f.h.ms_from, f.h.ms_to);
    } else {
        o.put(0, 3); // ID_SCE
        o.put(0, 4);
    }
    for c in &f.ch {
        put_ics(&mut o, &src, &f.h, c);
    }
    let mut sbr = false;
    if let (true, Some((a, b))) = (with_sbr, f.sbr)
        && let Some(sb) = mpeg_sbr(&src, a, b, f.h.stereo)
        && (4 + sb.n).div_ceil(8) <= 15 + 254
    {
        let bytes = (4 + sb.n).div_ceil(8);
        sbr = true;
        o.put(ID_FIL, 3);
        if bytes >= 15 {
            o.put(15, 4);
            o.put((bytes - 15 + 1) as u32, 8);
        } else {
            o.put(bytes as u32, 4);
        }
        o.put(13, 4); // EXT_SBR_DATA
        o.append(&sb);
        o.put(0, (bytes * 8 - 4 - sb.n) as u32);
    }
    o.put(7, 3); // ID_END
    (o.b, sbr)
}

/// An AAC-LC `raw_data_block` of silence with window shape `shape` (the decoder restart, as in `modes/drm`).
pub(crate) fn silence(stereo: bool, shape: u32) -> Vec<u8> {
    let mut o = BitOut::default();
    let h = Header {
        stereo,
        shape,
        groups: 1,
        ..Default::default()
    };
    let put = |o: &mut BitOut, info: bool| {
        o.put(0, 8);
        if info {
            put_ics_info(o, &h);
        }
        o.put(0, 3); // pulse, tns, gain control
    };
    if stereo {
        o.put(1, 3);
        o.put(0, 4);
        o.put(1, 1);
        put_ics_info(&mut o, &h);
        o.put(0, 2);
        put(&mut o, false);
        put(&mut o, false);
    } else {
        o.put(0, 3);
        o.put(0, 4);
        put(&mut o, true);
    }
    o.put(7, 3);
    o.b
}
