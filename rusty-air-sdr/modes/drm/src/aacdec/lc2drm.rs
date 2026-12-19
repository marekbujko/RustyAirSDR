// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Test helper: an AAC-LC channel pair `raw_data_block` (from an outside encoder) written as a DRM AAC stereo frame (ES 201 980 clause
//! 5.3.1), for testing the stereo path, as no DRM stereo recording is at hand.
//!
//! No AAC-LC encoder makes 960-line frames, so the input is 1024-line AAC-LC whose bands all lie below the last band of the 960 table: the
//! 960 band table is the 1024 one cut short, so such a block is also a valid 960-line block with the same spectrum (another sound, which
//! does not matter for comparing decoders). The spectral codewords are copied bit for bit. The reordered spectral data are written so that
//! every codeword is a priority codeword (each in a segment as long as its codebook's longest codeword, zero filled, and
//! `length_of_longest_codeword` the longest of those), which is valid HCR; the non-priority path is covered by the real mono recordings.

use super::*;

/// The bits of one spectral codeword (with its sign bits and escapes) in the AAC-LC block.
struct Cw {
    from: usize,
    to: usize,
}

struct Ch {
    gg: u32,
    sect: Vec<Vec<Sect>>,
    sf: Vec<(usize, usize)>,
    tns: Option<(usize, usize)>,
    cws: std::collections::HashMap<usize, Cw>,
}

/// Why a block cannot be written as a DRM frame.
#[derive(Debug)]
#[allow(dead_code)] // the reasons are shown through Debug
pub(crate) enum Skip {
    /// Not a channel pair with a common window, or LC tools DRM has not (pulse data, gain control, prediction). Noise bands (PNS) are
    /// written as zero bands.
    Tools(&'static str),
    /// Bands above the 960 table's last full band.
    Bandwidth,
    /// The reordered spectral data would be longer than a DRM stereo channel may have (6144 bits).
    Length,
    /// The block does not parse.
    Broken,
}

fn ics(r: &mut BitIn, h: &Header, rate_hz: u32) -> Result<Ch, Skip> {
    let gg = r.get(8);
    let (sbits, esc) = if h.short() { (3, 7) } else { (5, 31) };
    let mut sect = vec![Vec::new(); h.groups];
    for sg in sect.iter_mut() {
        let mut k = 0usize;
        while k < h.max_sfb {
            let c = r.get(4) as u8;
            let mut len = 0usize;
            loop {
                let i = r.get(sbits);
                len += i as usize;
                if i != esc {
                    break;
                }
            }
            if c == 12 {
                return Err(Skip::Broken);
            }
            if len == 0 || k + len > h.max_sfb {
                return Err(Skip::Broken);
            }
            sg.push(Sect {
                cb: c,
                start: k as u8,
                end: (k + len) as u8,
            });
            k += len;
        }
    }
    // scale factor codes; those of noise bands (PNS, not in DRM: the bands are written as zero bands) are left out
    let mut sf = Vec::new();
    let mut first_noise = true;
    for sg in &sect {
        for sc in sg {
            if sc.cb == 0 {
                continue;
            }
            for _ in sc.start..sc.end {
                let from = r.pos;
                if sc.cb == 13 && first_noise {
                    first_noise = false;
                    r.get(9);
                } else {
                    scale_tree()
                        .read(|| Some(r.get(1)))
                        .map_err(|_| Skip::Broken)?;
                }
                if sc.cb != 13 {
                    sf.push((from, r.pos));
                }
            }
        }
    }
    for sg in sect.iter_mut() {
        for sc in sg.iter_mut() {
            if sc.cb == 13 {
                sc.cb = 0;
            }
        }
    }
    if r.get(1) != 0 {
        return Err(Skip::Tools("pulse data"));
    }
    let tns = if r.get(1) != 0 {
        let from = r.pos;
        tns_skip(r, h.short());
        Some((from, r.pos))
    } else {
        None
    };
    if r.get(1) != 0 {
        return Err(Skip::Tools("gain control"));
    }
    let sw = swb(rate_hz, h.short());
    let lines = if h.short() { SHORT } else { FRAME };
    let mut cws = std::collections::HashMap::new();
    let mut base = 0usize;
    for (g, sg) in sect.iter().enumerate() {
        let gl = h.group_len[g];
        for sc in sg {
            if sc.cb == 0 || sc.cb >= 14 {
                continue;
            }
            let c = sc.cb as usize;
            let info = cb(c);
            let mut sp = base + gl * sw[sc.start as usize] as usize;
            while sp < base + gl * sw[sc.end as usize] as usize {
                let from = r.pos;
                let sym = spec_tree(c)
                    .read(|| Some(r.get(1)))
                    .map_err(|_| Skip::Broken)?;
                let mut v = [0i32; 4];
                values(c, sym, &mut v);
                if !info.signed {
                    r.get(v.iter().take(info.dim).filter(|&&x| x != 0).count() as u32);
                }
                if c == 11 {
                    for &x in v.iter().take(2) {
                        if x.abs() == 16 {
                            let mut n = 4;
                            while r.get(1) != 0 {
                                n += 1;
                            }
                            r.get(n);
                        }
                    }
                }
                cws.insert(sp, Cw { from, to: r.pos });
                sp += info.dim;
            }
        }
        base += lines * gl;
    }
    if r.bad {
        return Err(Skip::Broken);
    }
    Ok(Ch {
        gg,
        sect,
        sf,
        tns,
        cws,
    })
}

const MAX_CW_LEN: [u32; 12] = [0, 11, 9, 20, 16, 13, 11, 14, 12, 17, 14, 49];

/// The reordered spectral data of one channel: every codeword a priority codeword (the decoder's codeword order, `hcr.rs`).
fn hcr_write(o: &mut BitOut, src: &BitIn, h: &Header, c: &Ch, rate_hz: u32) -> Result<(), Skip> {
    const PRESORT: [u8; 11] = [11, 9, 7, 5, 3, 1, 0, 0, 0, 0, 0];
    let sw = swb(rate_hz, h.short());
    let lines = if h.short() { SHORT } else { FRAME };
    let mut sfb_cb = [[0u8; 64]; 8];
    for (g, sg) in c.sect.iter().enumerate() {
        for sc in sg {
            for b in sc.start..sc.end {
                sfb_cb[g][b as usize] = sc.cb;
            }
        }
    }
    let mut sp_off = [0usize; 8];
    for g in 1..h.groups {
        sp_off[g] = sp_off[g - 1] + lines * h.group_len[g - 1];
    }
    for &this in PRESORT.iter().take_while(|&&t| t != 0) {
        for sfb in 0..h.max_sfb {
            let width = sw[sfb + 1] as usize - sw[sfb] as usize;
            let mut w = 0usize;
            while 4 * w < width {
                for g in 0..h.groups {
                    let sec = sfb_cb[g][sfb];
                    let fits = if this < 11 {
                        sec == this || sec == this + 1
                    } else {
                        sec == 11
                    };
                    if !fits {
                        continue;
                    }
                    let gl = h.group_len[g];
                    let inc = if sec < 5 { 4 } else { 2 };
                    let per = 4 * gl / inc;
                    let base = sp_off[g] + gl * sw[sfb] as usize;
                    let mut k = 0usize;
                    while k < per && k + w * per < gl * width {
                        // the decoder's (window interleaved) line, and the AAC-LC line it goes to after the short-window de-interleave
                        let o_er = inc * (k + w * per);
                        let lc = if h.short() {
                            let (u, rest) = (o_er / (4 * gl), o_er % (4 * gl));
                            base + (rest / 4) * width + 4 * u + rest % 4
                        } else {
                            base + o_er
                        };
                        let cw = c.cws.get(&lc).ok_or(Skip::Broken)?;
                        let seg = MAX_CW_LEN[sec as usize] as usize;
                        if cw.to - cw.from > seg {
                            return Err(Skip::Broken);
                        }
                        o.bits_from(src, cw.from, cw.to);
                        o.put(0, (seg - (cw.to - cw.from)) as u32);
                        k += 1;
                    }
                }
                w += 1;
            }
        }
    }
    Ok(())
}

/// The length of the reordered spectral data and the longest segment (every codebook used has segments of its longest codeword).
fn hcr_len(h: &Header, c: &Ch, rate_hz: u32, src: &BitIn) -> Result<(usize, u32), Skip> {
    let mut o = BitOut::default();
    hcr_write(&mut o, src, h, c, rate_hz)?;
    let longest = c
        .sect
        .iter()
        .flatten()
        .filter(|s| (1..=11).contains(&s.cb))
        .map(|s| MAX_CW_LEN[s.cb as usize])
        .max();
    Ok((o.n, longest.unwrap_or(0)))
}

/// A DRM stereo frame made from an AAC-LC `raw_data_block`.
pub(crate) struct DrmFrame {
    /// The frame without its CRC byte, AAC part only (see [`DrmFrame::with_sbr`]).
    pub(crate) frame: Vec<u8>,
    pub(crate) crc: u8,
    /// The bits of the block's SBR data (`sbr_extension_data` of a fill element, up to the element's end), if it has any.
    pub(crate) sbr: Option<(usize, usize)>,
}

impl DrmFrame {
    /// The frame with the first `bits` bits of the block's SBR data appended as DRM carries them: the SBR CRC byte (over those bits) and
    /// the bits, written backwards from the end of the frame. DRM SBR data of a channel pair is MPEG's `sbr_extension_data` without the
    /// extension type; its CRC covers exactly the bits the decoder parses, which the caller finds by trying (the fill element is padded).
    pub(crate) fn with_sbr(&self, block: &[u8], bits: usize) -> Vec<u8> {
        let (from, to) = self.sbr.expect("SBR data");
        let src = BitIn::new(block, block.len() * 8);
        let to = (from + bits).min(to);
        let mut s = BitOut::default();
        s.put(crc8_bits(&src, from, to) as u32, 8);
        s.bits_from(&src, from, to);
        let mut f = self.frame.clone();
        f.extend(s.b.iter().rev().map(|b| b.reverse_bits()));
        f
    }
}

/// The DRM stereo frame of an AAC-LC `raw_data_block` holding one channel pair element (and SBR data in a fill element).
pub(crate) fn lc_to_drm(block: &[u8], rate_hz: u32) -> Result<DrmFrame, Skip> {
    let mut r = BitIn::new(block, block.len() * 8);
    if r.get(3) != 1 {
        return Err(Skip::Tools("not a channel pair"));
    }
    r.get(4);
    if r.get(1) != 1 {
        return Err(Skip::Tools("no common window"));
    }
    let mut h = Header::default();
    if r.get(1) != 0 {
        return Err(Skip::Broken);
    }
    h.ws = r.get(2);
    h.shape = r.get(1);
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
        if r.get(1) != 0 {
            return Err(Skip::Tools("prediction"));
        }
    }
    if h.max_sfb >= swb(rate_hz, h.short()).len() - 1 {
        return Err(Skip::Bandwidth);
    }
    h.ms_present = r.get(2);
    if h.ms_present == 1 {
        for _ in 0..h.groups * h.max_sfb {
            h.ms_used.push(r.get(1) as u8);
        }
    }
    let chs = [ics(&mut r, &h, rate_hz)?, ics(&mut r, &h, rate_hz)?];
    let src = BitIn::new(block, block.len() * 8);
    let mut o = BitOut::default();
    o.put(0, 1);
    o.put(h.ws, 2);
    o.put(h.shape, 1);
    if h.short() {
        o.put(h.max_sfb as u32, 4);
        o.put(h.grouping, 7);
    } else {
        o.put(h.max_sfb as u32, 6);
    }
    o.put(h.ms_present, 2);
    for &m in &h.ms_used {
        o.put(m as u32, 1);
    }
    let (sbits, esc) = if h.short() { (3, 7) } else { (5, 31) };
    for c in &chs {
        o.put(c.tns.is_some() as u32, 1);
        o.put(0, 1); // ltp_data_present
        o.put(c.gg, 8);
        for sg in &c.sect {
            for sc in sg {
                if sc.cb == 11 {
                    // VCB11: one section per band, no length
                    for _ in sc.start..sc.end {
                        o.put(11, 5);
                    }
                    continue;
                }
                o.put(sc.cb as u32, 5);
                let mut len = (sc.end - sc.start) as u32;
                while len >= esc {
                    o.put(esc, sbits);
                    len -= esc;
                }
                o.put(len, sbits);
            }
        }
        for &(a, b) in &c.sf {
            o.bits_from(&src, a, b);
        }
        let (len, longest) = hcr_len(&h, c, rate_hz, &src)?;
        if len > 6144 {
            return Err(Skip::Length);
        }
        o.put(len as u32, 14);
        o.put(longest, 6);
    }
    for c in &chs {
        if let Some((a, b)) = c.tns {
            o.bits_from(&src, a, b);
        }
    }
    let side = BitIn::new(&o.b, o.n);
    let crc = crc8_bits(&side, 0, o.n);
    for c in &chs {
        hcr_write(&mut o, &src, &h, c, rate_hz)?;
    }
    // the elements after the pair: fill elements (SBR data) and the end
    let mut sbr = None;
    loop {
        match r.get(3) {
            6 => {
                let mut cnt = r.get(4) as usize;
                if cnt == 15 {
                    cnt += r.get(8) as usize - 1;
                }
                let end = r.pos + 8 * cnt;
                if cnt > 0 {
                    let ext = r.get(4);
                    if ext == 14 {
                        r.get(10); // bs_sbr_crc_bits
                    }
                    if ext == 13 || ext == 14 {
                        sbr = Some((r.pos, end));
                    }
                }
                r.pos = end;
            }
            7 => break,
            _ => return Err(Skip::Tools("other elements")),
        }
        if r.bad {
            return Err(Skip::Broken);
        }
    }
    Ok(DrmFrame {
        frame: o.b,
        crc,
        sbr,
    })
}

/// Access units as `fdk_enc_lc` writes them (u16 little-endian length, then the bytes).
pub(crate) fn read_units(d: &[u8]) -> Vec<&[u8]> {
    let mut v = Vec::new();
    let mut at = 0;
    while at + 2 <= d.len() {
        let n = u16::from_le_bytes([d[at], d[at + 1]]) as usize;
        at += 2;
        if at + n > d.len() {
            break;
        }
        v.push(&d[at..at + n]);
        at += n;
    }
    v
}
