// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! For tests and tools only: an AAC-LC `raw_data_block` at 22.05 or 24 kHz (one single channel or channel pair element with a common
//! window, optionally an SBR fill element) written as an HDC packet, the reverse of what the decoder does. There is no HDC encoder, so
//! this is how mono packets and packets with other block types are made to check the decoder against FAAD2-HDC. Frames HDC cannot carry
//! (pulse data, gain control, no common window, more than one TNS filter on a long window, PNS) give `None`.

use super::bits::{BitIn, BitOut};
use super::syntax::{Header, sections, spectral, tns};

/// The HDC packet of an AAC-LC raw data block, with block type `mono_type` for a single channel element (0, 1, 5 or 6) and 2 for a pair.
pub fn hdc_from_raw(raw: &[u8], mono_type: u32) -> Option<Vec<u8>> {
    let mut r = BitIn::new(raw);
    let id = r.get(3);
    if id > 1 {
        return None;
    }
    let stereo = id == 1;
    r.skip(4); // element_instance_tag
    let mut h = Header {
        stereo,
        ..Default::default()
    };
    let ics_info = |r: &mut BitIn, h: &mut Header| -> Option<()> {
        if r.get(1) != 0 {
            return None;
        }
        h.ws = r.get(2);
        h.shape = r.get(1);
        h.groups = 1;
        h.group_len = [0; 8];
        h.group_len[0] = 1;
        if h.short() {
            h.max_sfb = r.get(4) as usize;
            h.grouping = r.get(7);
            for i in 0..7 {
                if (h.grouping >> (6 - i)) & 1 != 0 {
                    h.group_len[h.groups - 1] += 1;
                } else {
                    h.groups += 1;
                    h.group_len[h.groups - 1] = 1;
                }
            }
        } else {
            h.max_sfb = r.get(6) as usize;
            if r.get(1) != 0 {
                return None; // predictor data
            }
        }
        Some(())
    };
    if stereo {
        if r.get(1) != 1 {
            return None; // no common window
        }
        ics_info(&mut r, &mut h)?;
        h.ms_present = r.get(2);
        h.ms_from = r.pos;
        if h.ms_present == 1 {
            r.skip(h.groups * h.max_sfb);
        }
        h.ms_to = r.pos;
    }
    // per channel: (global gain + sections + scale factors, tns, spectral) bit ranges
    let mut chans = Vec::new();
    for _ in 0..if stereo { 2 } else { 1 } {
        let g0 = r.pos;
        let gg = r.get(8) as i32;
        if !stereo {
            ics_info(&mut r, &mut h)?;
        }
        let s0 = r.pos;
        let sect = sections(&mut r, &h, gg).ok()?;
        let s1 = r.pos;
        if r.get(1) != 0 {
            return None; // pulse data
        }
        // standard TNS: n_filt is sent on long windows too
        let mut t = None;
        if r.get(1) == 1 {
            if !h.short() {
                let n = r.get(2);
                if n > 1 {
                    return None;
                }
                if n == 1 {
                    // the rest reads as HDC TNS
                    t = Some(tns(&mut r, &h));
                }
            } else {
                t = Some(tns(&mut r, &h));
            }
        }
        if r.get(1) != 0 {
            return None; // gain control
        }
        let p0 = r.pos;
        spectral(&mut r, &h, &sect).ok()?;
        chans.push((g0, s0, s1, t, p0, r.pos));
    }
    // fill element with SBR (extension type 13) right after the element
    let mut sbr = None;
    if r.peek(3) == Some(6) {
        r.skip(3);
        let mut cnt = r.get(4) as usize;
        if cnt == 15 {
            cnt += r.get(8) as usize - 1;
        }
        let end = r.pos + 8 * cnt;
        if cnt > 0 && r.get(4) == 13 {
            sbr = Some((r.pos, end));
        }
    }
    if r.bad {
        return None;
    }
    let mut o = BitOut::default();
    o.put(if stereo { 2 } else { mono_type }, 3);
    o.put(0, 1);
    o.put(h.shape, 1);
    o.put(h.ws, 2);
    if h.short() {
        o.put(h.max_sfb as u32, 4);
        o.put(h.grouping, 7);
    } else {
        o.put(h.max_sfb as u32, 6);
    }
    if stereo {
        o.put(h.ms_present, 2);
        o.bits_from(&r, h.ms_from, h.ms_to);
    }
    for c in &chans {
        o.put(c.3.is_some() as u32, 1);
        if let Some(t) = &c.3 {
            for &(n_filt, a, b) in &t.win {
                if h.short() {
                    o.put(n_filt, 1);
                }
                o.bits_from(&r, a, b);
            }
        }
    }
    for c in &chans {
        o.bits_from(&r, c.0, c.0 + 8);
        o.bits_from(&r, c.1, c.2);
        o.bits_from(&r, c.4, c.5);
    }
    if let Some((a, b)) = sbr {
        o.put(6, 3);
        o.put(1, 1);
        if stereo {
            o.bits_from(&r, a, b);
        } else {
            // the HDC bit after bs_data_extra
            let mut q = r.at(a, b);
            if q.get(1) == 1 {
                q.skip(1 + 4 + 4 + 3 + 2);
                let e1 = q.get(1);
                let e2 = q.get(1);
                q.skip(5 * e1 as usize + 6 * e2 as usize);
            }
            if q.get(1) == 1 {
                q.skip(4);
            }
            o.bits_from(&r, a, q.pos);
            o.put(0, 1);
            o.bits_from(&r, q.pos, b);
        }
    }
    let pad = (8 - o.n % 8) % 8;
    o.put(0, pad as u32);
    Some(o.b)
}
