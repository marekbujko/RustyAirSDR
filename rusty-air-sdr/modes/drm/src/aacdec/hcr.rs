// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Copyright (C) 2003-2005 M. Bakker, Nero AG, http://www.nero.com (FAAD2: libfaad/syntax.c, hcr.c, huffman.c)
//
// The Huffman codeword reordering follows FAAD2 2.11.2 (hcr.c, huffman_spectral_data_2), step by step, so that damaged frames give the
// same spectrum as the reference decoder. FAAD2 is GPL-2.0-or-later; this file keeps that licence (RustyAirSDR as a whole is GPL-3.0-or-later).
// FAAD2's notice: "Commercial non-GPL licensing of this software is possible. For more info contact Nero AG through Mpeg4AAClicense@nero.com."

//! Huffman codeword reordering (ISO/IEC 14496-3 clause 8.5.3.3) as FAAD2 2.11.2 does it, and the short-window de-interleave after it.

use super::*;

/// A bit sequence of at most 64 bits as FAAD2 keeps it: `len` bits, the first to read is the most significant of them.
#[derive(Clone, Copy, Default)]
struct Bits {
    v: u64,
    len: u32,
}

impl Bits {
    fn mask(n: u32) -> u64 {
        if n >= 64 { u64::MAX } else { (1u64 << n) - 1 }
    }
    /// The next `n` bits (at most 32), zeros past the end.
    fn show(&self, n: u32) -> u32 {
        if n == 0 || self.len == 0 {
            return 0;
        }
        let v = self.v & Self::mask(self.len);
        let r = if self.len >= n {
            v >> (self.len - n)
        } else {
            v << (n - self.len)
        };
        (r & Self::mask(n)) as u32
    }
    /// Drop `n` bits; false (and empty) when there were fewer.
    fn flush(&mut self, n: u32) -> bool {
        if n > self.len {
            self.len = 0;
            return false;
        }
        self.len -= n;
        true
    }
    fn get(&mut self, n: u32) -> Option<u32> {
        let v = self.show(n);
        self.flush(n).then_some(v)
    }
    /// Reverse the order of the bits.
    fn reverse(&mut self) {
        if self.len == 0 {
            return;
        }
        self.v = (self.v & Self::mask(self.len)).reverse_bits() >> (64 - self.len);
    }
    /// `a` followed by `self`.
    fn prepend(&mut self, a: &Bits) {
        if a.len == 0 {
            return;
        }
        if self.len == 0 {
            *self = *a;
            return;
        }
        let low = self.v & Self::mask(self.len);
        let high = if self.len >= 64 { 0 } else { a.v << self.len };
        self.v = low | high;
        self.len += a.len;
    }
}

/// `huffman_spectral_data_2`: one code word (a pair or a quad, its sign bits and escapes) from `b`; writes the values it has got so far
/// into `sp` as FAAD2 does. None when the bits run out.
fn decode_cw(c: u8, b: &mut Bits, sp: &mut [i32]) -> Option<()> {
    let vcb11 = c >= 16;
    let book = if vcb11 { 11 } else { c as usize };
    let info = cb(book);
    let sym = match spec_tree(book).read(|| b.get(1)) {
        Ok(s) => s,
        Err(_) => {
            b.len = 0;
            return None;
        }
    };
    let mut v = [0i32; 4];
    values(book, sym, &mut v);
    sp[..info.dim].copy_from_slice(&v[..info.dim]);
    if !info.signed {
        for i in 0..info.dim {
            if sp[i] != 0 && b.get(1)? != 0 {
                sp[i] = -sp[i];
            }
        }
    }
    if book == 11 {
        for k in 0..2 {
            if sp[k] == 16 || sp[k] == -16 {
                let neg = sp[k] < 0;
                let mut i = 4u32;
                while b.get(1)? != 0 {
                    i += 1;
                }
                if i > 32 {
                    return None;
                }
                let off = b.get(i)?;
                // as C: (1 << i) on a 32-bit int, then the int16_t store
                let j = (off as i32).wrapping_add(1i32.wrapping_shl(i));
                sp[k] = (if neg { j.wrapping_neg() } else { j }) as i16 as i32;
            }
        }
        if vcb11 {
            const LAV: [i32; 16] = [
                16, 31, 47, 63, 95, 127, 159, 191, 223, 255, 319, 383, 511, 767, 1023, 2047,
            ];
            let max = LAV[(c - 16) as usize];
            if sp[0].abs() > max || sp[1].abs() > max {
                sp[0] = 0;
                sp[1] = 0;
            }
        }
    }
    Some(())
}

const MAX_CW_LEN: [u32; 32] = [
    0, 11, 9, 20, 16, 13, 11, 14, 12, 17, 14, 49, 0, 0, 0, 0, 14, 17, 21, 21, 25, 25, 29, 29, 29,
    29, 33, 33, 33, 37, 37, 41,
];

fn good_cb(this: u8, sec: u8) -> bool {
    if !((sec > 0 && sec <= 11) || (16..=31).contains(&sec)) {
        return false;
    }
    if this < 11 {
        sec == this || sec == this + 1
    } else {
        sec == this
    }
}

/// The reordered spectral data of one channel (FAAD2 `reordered_spectral_data`).
pub(super) fn hcr(r: &mut BitIn, h: &Header, s: &mut Ics, rate_hz: u32) -> Result<(), FrameError> {
    const PRESORT: [u8; 22] = [
        11, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17, 16, 9, 7, 5, 3, 1,
    ];
    let len = s.len;
    if len == 0 {
        return Ok(());
    }
    if s.longest == 0 || len < s.longest {
        return Err(FrameError::Spectrum);
    }
    let start = r.pos;
    let read = |n: u32, r: &mut BitIn| -> Bits {
        let mut v = 0u64;
        for _ in 0..n {
            v = (v << 1) | r.bit_at(r.pos) as u64;
            r.pos += 1;
        }
        Bits { v, len: n }
    };
    let sw = swb(rate_hz, h.short());
    let lines = if h.short() { SHORT } else { FRAME };
    let mut sfb_cb = [[0u8; 64]; 8];
    for g in 0..h.groups {
        for sc in &s.sect[g] {
            for b in sc.start..sc.end {
                sfb_cb[g][b as usize] = sc.cb;
            }
        }
    }
    let mut sp_off = [0usize; 8];
    for g in 1..h.groups {
        sp_off[g] = sp_off[g - 1] + lines * h.group_len[g - 1];
    }
    let q = &mut s.q;
    let mut segs: Vec<Bits> = Vec::new();
    // codewords after the priority code words: (codebook, spectral position, bits kept, decoded)
    let mut cws: Vec<(u8, usize, Bits, bool)> = Vec::new();
    let mut pcws_done = false;
    let mut bitsread = 0usize;
    let mut n_cw = 0usize;
    for &this in &PRESORT {
        for sfb in 0..h.max_sfb {
            let width = sw[sfb + 1] as usize - sw[sfb] as usize;
            let mut w = 0usize;
            while 4 * w < width {
                for g in 0..h.groups {
                    let sec = sfb_cb[g][sfb];
                    if !good_cb(this, sec) {
                        continue;
                    }
                    let gl = h.group_len[g];
                    let sfb_size = gl * width;
                    let inc = if sec < 5 { 4 } else { 2 };
                    let per = 4 * gl / inc;
                    let segw = MAX_CW_LEN[sec as usize].min(s.longest as u32);
                    let mut k = 0usize;
                    while k < per && k + w * per < sfb_size {
                        let sp = sp_off[g] + gl * sw[sfb] as usize + inc * (k + w * per);
                        if !pcws_done {
                            if bitsread + segw as usize <= len {
                                let mut seg = read(segw, r);
                                bitsread += segw as usize;
                                let _ = decode_cw(sec, &mut seg, &mut q[sp..sp + inc]);
                                seg.reverse();
                                segs.push(seg);
                            } else {
                                if bitsread < len {
                                    let add = (len - bitsread) as u32;
                                    let Some(prev) = segs.last_mut() else {
                                        return Err(FrameError::Spectrum);
                                    };
                                    if add + prev.len > 64 {
                                        return Err(FrameError::Spectrum);
                                    }
                                    let mut extra = read(add, r);
                                    extra.reverse();
                                    // the reversed extra bits first, then what was left of the segment
                                    let mut joined = *prev;
                                    joined.prepend(&extra);
                                    *prev = joined;
                                }
                                bitsread = len;
                                pcws_done = true;
                                cws.push((sec, sp, Bits::default(), false));
                            }
                        } else {
                            cws.push((sec, sp, Bits::default(), false));
                        }
                        n_cw += 1;
                        k += 1;
                    }
                }
                w += 1;
            }
        }
    }
    // as FAAD2: the reader goes on after the bits the segments took
    r.pos = start + bitsread;
    let n_seg = segs.len();
    if n_seg == 0 {
        return Err(FrameError::Spectrum);
    }
    let n_rest = n_cw - n_seg;
    let sets = n_cw / n_seg;
    for set in 1..=sets {
        for trial in 0..n_seg {
            for base in 0..n_seg {
                let si = (trial + base) % n_seg;
                let ci = base + set * n_seg - n_seg;
                if ci >= n_rest {
                    break;
                }
                if cws[ci].3 || segs[si].len == 0 {
                    continue;
                }
                let tl = segs[si].len + cws[ci].2.len;
                if tl > 64 {
                    cws[ci].2.flush(tl - 64);
                }
                if cws[ci].2.len != 0 {
                    let a = cws[ci].2;
                    segs[si].prepend(&a);
                }
                let keep = segs[si];
                let (c, sp) = (cws[ci].0, cws[ci].1);
                let inc = if c < 5 { 4 } else { 2 };
                if decode_cw(c, &mut segs[si], &mut q[sp..sp + inc]).is_some() {
                    cws[ci].3 = true;
                } else {
                    cws[ci].2 = keep;
                }
            }
        }
        for sg in segs.iter_mut() {
            sg.reverse();
        }
    }
    if h.short() {
        // ER short windows: inside a group the codewords run unit by unit (4 lines) across the group's windows; AAC-LC wants each
        // window's lines of a band together. FAAD2 2.11.2 leaves this out (its short-window DRM frames sound wrong); fdk-aac does
        // it (HcrReorderQuantizedSpectralCoefficients) and real DRM_B frames only match fdk-aac with it.
        for g in 0..h.groups {
            let gl = h.group_len[g];
            for sfb in 0..h.max_sfb {
                let width = sw[sfb + 1] as usize - sw[sfb] as usize;
                let base = sp_off[g] + gl * sw[sfb] as usize;
                let src: Vec<i32> = q[base..base + gl * width].to_vec();
                for (u, unit) in src.chunks(4 * gl).enumerate() {
                    for win in 0..gl {
                        for l in 0..4 {
                            q[base + win * width + 4 * u + l] = unit[4 * win + l];
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
