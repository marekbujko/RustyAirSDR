// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The DRM frame written again as an AAC-LC `raw_data_block` (single channel or channel pair element) with the SBR data in a fill element.

use super::*;

fn put_unit(o: &mut BitOut, c: usize, v: &[i32]) -> Result<(), FrameError> {
    let info = cb(c);
    let mut t = [0i32; 4];
    let mut esc = [0i32; 2];
    for i in 0..info.dim {
        t[i] = if info.signed { v[i] } else { v[i].abs() };
        if t[i].abs() > info.lav {
            if c != 11 {
                return Err(FrameError::Range);
            }
            esc[i] = t[i];
            t[i] = 16;
        }
    }
    if c == 11 {
        for i in 0..2 {
            if t[i] == 16 && esc[i] == 0 {
                esc[i] = 16;
            }
        }
    }
    let idx = index(c, &t);
    o.put(info.code[idx] as u32, info.bits[idx] as u32);
    if !info.signed {
        for &x in v.iter().take(info.dim) {
            if x != 0 {
                o.put((x < 0) as u32, 1);
            }
        }
    }
    if c == 11 {
        for &e in &esc {
            if e == 0 {
                continue;
            }
            if e > 8191 {
                return Err(FrameError::Range);
            }
            let mut nb = 4;
            while (e >> (nb + 1)) != 0 {
                nb += 1;
            }
            for _ in 4..nb {
                o.put(1, 1);
            }
            o.put(0, 1);
            o.put((e - (1 << nb)) as u32, nb as u32);
        }
    }
    Ok(())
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

fn put_ics(
    o: &mut BitOut,
    src: &BitIn,
    h: &Header,
    s: &Ics,
    rate_hz: u32,
    info: bool,
    left: bool,
) -> Result<(), FrameError> {
    o.put(s.gg, 8);
    if info {
        put_ics_info(o, h);
    }
    // Intensity bands in the left channel of a pair mean nothing (FAAD2 leaves them silent and still applies M/S there); they are written
    // as zero bands, which decode the same.
    let is_band = |c: u8| c == 14 || c == 15;
    let book = |c: u8| -> u32 {
        if left && is_band(c) {
            0
        } else if c >= 16 {
            11
        } else {
            c as u32
        }
    };
    let (sbits, esc) = if h.short() { (3, 7) } else { (5, 31) };
    for g in 0..h.groups {
        for sc in &s.sect[g] {
            let mut len = (sc.end - sc.start) as u32;
            if len == 0 {
                continue;
            }
            o.put(book(sc.cb), 4);
            while len >= esc {
                o.put(esc, sbits);
                len -= esc;
            }
            o.put(len, sbits);
        }
    }
    // Intensity positions are clamped to -120..=100: FAAD2 (float) clamps them to +-120 where it uses them, rusty_aac refuses a frame with
    // one outside -155..=100, and positions over 100 scale by 2^-25 or less (silent either way).
    let mut syms = s.sf_sym.iter();
    let (mut pos, mut kept) = (0i32, 0i32);
    for g in 0..h.groups {
        for sc in &s.sect[g] {
            if sc.cb == 0 {
                continue;
            }
            for _ in sc.start..sc.end {
                let Some(&t) = syms.next() else {
                    return Err(FrameError::SideInfo);
                };
                let t = if is_band(sc.cb) {
                    if left {
                        continue;
                    }
                    pos += t as i32 - 60;
                    let c = pos.clamp(-120, 100);
                    let t = (c - kept + 60) as u32;
                    kept = c;
                    t
                } else {
                    t
                };
                o.put(
                    super::super::tables::SCALE_CODE[t as usize],
                    super::super::tables::SCALE_BITS[t as usize] as u32,
                );
            }
        }
    }
    o.put(0, 1); // pulse_data_present
    o.put(s.tns as u32, 1);
    if s.tns {
        o.bits_from(src, s.tns_from, s.tns_to);
    }
    o.put(0, 1); // gain_control_data_present
    let sw = swb(rate_hz, h.short());
    let lines = if h.short() { SHORT } else { FRAME };
    let mut base = 0usize;
    for g in 0..h.groups {
        let gl = h.group_len[g];
        for sc in &s.sect[g] {
            if sc.cb == 0 || sc.cb == 14 || sc.cb == 15 {
                continue;
            }
            let c = if sc.cb >= 16 { 11 } else { sc.cb as usize };
            let dim = cb(c).dim;
            let mut sp = base + gl * sw[sc.start as usize] as usize;
            while sp < base + gl * sw[sc.end as usize] as usize {
                put_unit(o, c, &s.q[sp..sp + dim])?;
                sp += dim;
            }
        }
        base += lines * gl;
    }
    Ok(())
}

/// An AAC-LC `raw_data_block` of silence with window shape `shape`: after a decoder restart it sets the shape of the previous window, so the
/// filter bank continues as FAAD2's does after a lost frame (its overlap buffer cleared, the last window shape kept).
pub(crate) fn silence(stereo: bool, shape: u32) -> Vec<u8> {
    let mut o = BitOut::default();
    let h = Header {
        shape,
        groups: 1,
        ..Default::default()
    };
    let s = Ics::default();
    let src = BitIn::new(&[], 0);
    if stereo {
        o.put(1, 3);
        o.put(0, 4);
        o.put(1, 1);
        put_ics_info(&mut o, &h);
        o.put(0, 2);
    } else {
        o.put(0, 3);
        o.put(0, 4);
    }
    for _ in 0..if stereo { 2 } else { 1 } {
        let _ = put_ics(&mut o, &src, &h, &s, 24000, !stereo, false);
    }
    o.put(7, 3);
    o.b
}

/// The AAC-LC `raw_data_block` of a parsed frame, with an SBR fill element when `sbr` is given (the bits of an `sbr_extension_data`).
pub(crate) fn write_raw(
    f: &Frame,
    src_frame: &[u8],
    rate_hz: u32,
    sbr: Option<&BitOut>,
) -> Result<Vec<u8>, FrameError> {
    let src = BitIn::new(src_frame, src_frame.len() * 8);
    let mut o = BitOut::default();
    if f.ch.len() == 2 {
        o.put(1, 3); // ID_CPE
        o.put(0, 4);
        o.put(1, 1); // common_window
        put_ics_info(&mut o, &f.h);
        // ms_mask_present 2 (M/S in every band) does not invert intensity bands (ISO/IEC 14496-3 4.6.8.2.3, as FAAD2), while rusty_aac
        // (as FFmpeg) inverts them: written as ms_mask_present 1 with M/S on every band but the right channel's intensity bands.
        let right_is = |g: usize, sfb: usize| {
            f.ch[1].sect[g].iter().any(|sc| {
                (sc.cb == 14 || sc.cb == 15) && (sc.start as usize..sc.end as usize).contains(&sfb)
            })
        };
        let any_is = (0..f.h.groups).any(|g| (0..f.h.max_sfb).any(|b| right_is(g, b)));
        if f.h.ms_present == 2 && any_is {
            o.put(1, 2);
            for g in 0..f.h.groups {
                for b in 0..f.h.max_sfb {
                    o.put(!right_is(g, b) as u32, 1);
                }
            }
        } else {
            o.put(f.h.ms_present, 2);
            for &m in &f.h.ms_used {
                o.put(m as u32, 1);
            }
        }
    } else {
        o.put(0, 3); // ID_SCE
        o.put(0, 4);
    }
    for (c, s) in f.ch.iter().enumerate() {
        put_ics(
            &mut o,
            &src,
            &f.h,
            s,
            rate_hz,
            f.ch.len() == 1,
            f.ch.len() == 2 && c == 0,
        )?;
    }
    if let Some(sb) = sbr {
        // fill element with the SBR extension (extension_type EXT_SBR_DATA = 13)
        let bytes = (4 + sb.n).div_ceil(8);
        o.put(6, 3); // ID_FIL
        if bytes >= 15 {
            o.put(15, 4);
            o.put((bytes - 15 + 1) as u32, 8);
        } else {
            o.put(bytes as u32, 4);
        }
        o.put(13, 4);
        for p in 0..sb.n {
            o.put(((sb.b[p >> 3] >> (7 - (p & 7))) & 1) as u32, 1);
        }
        let pad = bytes * 8 - 4 - sb.n;
        o.put(0, pad as u32);
    }
    o.put(7, 3); // ID_END
    Ok(o.b)
}
