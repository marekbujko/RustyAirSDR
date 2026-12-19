// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Copyright (C) 2003-2005 M. Bakker, Nero AG, http://www.nero.com (FAAD2: libfaad/syntax.c, sbr_syntax.c, sbr_huff.c, sbr_fbt.c, sbr_tf_grid.c)
//
// The DRM SBR reader follows FAAD2 2.11.2 (its DRM build), so that it takes and refuses the same SBR data. FAAD2 is GPL-2.0-or-later; this
// file keeps that licence (RustyAirSDR as a whole is GPL-3.0-or-later).
// FAAD2's notice: "Commercial non-GPL licensing of this software is possible. For more info contact Nero AG through Mpeg4AAClicense@nero.com."

//! DRM SBR (ES 201 980 clause 5.3.1.3): the SBR data sit at the end of the audio frame, written backwards, behind an 8-bit CRC. They are
//! an `sbr_extension_data()` without the extension type, and a single channel element carries one extra bit (`bs_coupling`). This reader
//! walks the data as FAAD2 does (header, frequency tables, time grid, envelopes, noise floors, sinusoids, extensions), so it knows where they
//! end, checks the CRC, and gives the bits again in MPEG order for a fill element of the AAC-LC block. DRM parametric stereo (extension 0)
//! is noticed and skipped.

use super::bits::{BitIn, BitOut, crc8_bits};
use super::sbr_tables::*;

#[path = "sbr_data.rs"]
mod data;
#[path = "sbr_fbt.rs"]
mod fbt;
use fbt::*;

const FIXFIX: u32 = 0;
const FIXVAR: u32 = 1;
const VARFIX: u32 = 2;
const VARVAR: u32 = 3;
/// SBR time slots of a 960 frame (DRM); HDC's 1024 frame has 16.
const SLOTS: u32 = 15;
/// bs_samplerate_mode is always 1 in DRM: two QMF slots per time slot.
const RATE: u32 = 2;

/// bs_limiter_bands, bs_limiter_gains, bs_interpol_freq, bs_smoothing_mode when the header leaves them out.
const EXTRA2_DEFAULT: [u32; 4] = [2, 2, 1, 1];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Header {
    amp_res: u32,
    start: u32,
    stop: u32,
    xover: u32,
    freq_scale: u32,
    alter_scale: u32,
    noise_bands: u32,
}

#[derive(Clone, Copy, Default)]
struct Tables {
    /// Bands of the low and high frequency resolution tables.
    n: [u32; 2],
    nq: u32,
    n_high: u32,
}

#[derive(Clone, Copy, Default)]
struct Grid {
    class: u32,
    le: u32,
    lq: u32,
    f: [u32; 6],
}

/// The DRM SBR reader of one stream (its state: the header, the frequency tables, what FAAD2 keeps between frames).
pub(crate) struct DrmSbr {
    /// SBR sample rate (twice the core rate).
    rate: u32,
    /// SBR time slots of a frame.
    slots: u32,
    stereo: bool,
    h: Header,
    /// bs_limiter_bands, bs_limiter_gains, bs_interpol_freq, bs_smoothing_mode of the header (they do not change the tables).
    extra2: [u32; 4],
    /// The AAC decoder started again while the header was kept: write the header into the next frame that has none.
    reinsert: bool,
    prev: Option<Header>,
    header_count: u32,
    tab: Tables,
    grid: [Grid; 2],
    coupling: bool,
    /// DRM parametric stereo data in the last frame.
    pub(crate) drm_ps: bool,
    /// On bad SBR data, do as FAAD2 2.11.2 (SBR off until the next header) instead of as fdk-aac (this frame without SBR, the next ones
    /// with the last good header); for comparing with FAAD2.
    pub(crate) faad_resync: bool,
    /// A text line per frame with what was read (for comparing with an instrumented FAAD2), when switched on.
    pub(crate) trace: Option<Vec<String>>,
    tr: String,
}

fn huff(r: &mut BitIn, t: &[[i8; 2]]) -> i32 {
    let mut i: i32 = 0;
    while i >= 0 {
        let b = r.get(1) as usize;
        i = t[i as usize][b] as i32;
    }
    i + 64
}

impl DrmSbr {
    pub(crate) fn new(core_rate: u32, stereo: bool) -> Self {
        DrmSbr {
            rate: 2 * core_rate,
            slots: SLOTS,
            stereo,
            h: Header::default(),
            extra2: EXTRA2_DEFAULT,
            reinsert: false,
            prev: None,
            header_count: 0,
            tab: Tables::default(),
            grid: Default::default(),
            coupling: false,
            drm_ps: false,
            faad_resync: false,
            trace: None,
            tr: String::new(),
        }
    }

    /// The AAC decoder starts again (after a bad frame) but the SBR header and tables stay: the next frame without a header gets the
    /// last one written into it, so SBR goes on at once (fdk-aac keeps SBR going over a bad frame too). With `faad_resync`, [`Self::reset`].
    pub(crate) fn restart(&mut self) {
        if self.faad_resync {
            self.reset();
        } else {
            self.reinsert = self.header_count != 0;
        }
    }

    /// FAAD2 sbrReset: a header is needed again; the header fields it does not send take their defaults.
    pub(crate) fn reset(&mut self) {
        self.header_count = 0;
        self.prev = None;
        self.h.freq_scale = 2;
        self.h.alter_scale = 1;
        self.h.noise_bands = 2;
    }

    fn t(&mut self, s: std::fmt::Arguments) {
        if self.trace.is_some() {
            use std::fmt::Write;
            let _ = write!(self.tr, "{s} ");
        }
    }

    /// The SBR data of a frame whose AAC part used `used_bits` (CRC byte not counted): the bits of an MPEG `sbr_extension_data()` (no
    /// extension type) when they read well and their CRC is good, else None: the frame goes without SBR and the state stays as before it
    /// (with `faad_resync`, SBR stays off until the next header, as in FAAD2).
    pub(crate) fn read(&mut self, frame: &[u8], used_bits: usize) -> Option<BitOut> {
        self.drm_ps = false;
        self.tr.clear();
        let kept = (
            self.h,
            self.extra2,
            self.prev,
            self.header_count,
            self.tab,
            self.grid,
            self.coupling,
        );
        let total = frame.len() * 8;
        let count = (total.saturating_sub(used_bits)).div_ceil(8);
        let rev: Vec<u8> = frame.iter().rev().map(|b| b.reverse_bits()).collect();
        let mut r = BitIn::new(&rev, count * 8);
        let crc = r.get(8) as u8;
        let start = r.pos;
        let mut skip_bit = None;
        let ok = self.extension_data(&mut r, count, &mut skip_bit);
        let end = r.pos;
        let good = ok && crc8_bits(&r, start, end) == crc;
        if !good {
            if self.faad_resync {
                self.header_count = 0;
            } else {
                // a damaged frame (the SBR data has no protection but this CRC): forget what it said, keep the state before it
                (
                    self.h,
                    self.extra2,
                    self.prev,
                    self.header_count,
                    self.tab,
                    self.grid,
                    self.coupling,
                ) = kept;
            }
        }
        if let Some(t) = self.trace.as_mut() {
            t.push(format!(
                "SBR ok={} bits={} {}",
                good as u8,
                end - start,
                self.tr.trim_end()
            ));
        }
        if !good {
            return None;
        }
        let mut o = BitOut::default();
        let mut from = start;
        if self.reinsert && r.bit_at(start) == 0 {
            // bs_header_flag 1 and the kept header, every field written out
            let h = self.h;
            o.put(1, 1);
            o.put(h.amp_res, 1);
            o.put(h.start, 4);
            o.put(h.stop, 4);
            o.put(h.xover, 3);
            o.put(0, 2);
            o.put(1, 1);
            o.put(1, 1);
            o.put(h.freq_scale, 2);
            o.put(h.alter_scale, 1);
            o.put(h.noise_bands, 2);
            o.put(self.extra2[0], 2);
            o.put(self.extra2[1], 2);
            o.put(self.extra2[2], 1);
            o.put(self.extra2[3], 1);
            from = start + 1;
        }
        self.reinsert = false;
        for p in from..end {
            if Some(p) != skip_bit {
                o.put(r.bit_at(p), 1);
            }
        }
        Some(o)
    }

    /// HD Radio (HDC): the same SBR syntax as DRM (no extension type, the extra bit in a single channel element; FAAD2 with nrsc5's
    /// HDC patch takes DRM's path for both), on a 1024 frame at a 22.05 kHz core, sent forwards and without a CRC.
    pub(crate) fn new_hdc(stereo: bool) -> Self {
        DrmSbr {
            slots: 16,
            ..DrmSbr::new(22_050, stereo)
        }
    }

    /// Walks the SBR data in the first `bits` bits of `d` (forwards, no CRC, as HDC sends them). True when they read well; on an error
    /// the state stays as it was before them. [`Self::drm_ps`] then says whether they carried parametric stereo. Gives the bits read.
    pub(crate) fn walk(&mut self, d: &[u8], bits: usize) -> Option<usize> {
        self.drm_ps = false;
        self.tr.clear();
        let kept = (
            self.h,
            self.extra2,
            self.prev,
            self.header_count,
            self.tab,
            self.grid,
            self.coupling,
        );
        let mut r = BitIn::new(d, bits);
        let mut skip_bit = None;
        let ok = self.extension_data(&mut r, bits.div_ceil(8), &mut skip_bit) && !r.bad;
        if !ok {
            (
                self.h,
                self.extra2,
                self.prev,
                self.header_count,
                self.tab,
                self.grid,
                self.coupling,
            ) = kept;
            self.drm_ps = false;
        }
        ok.then_some(r.pos)
    }

    /// FAAD2 sbr_extension_data (DRM): true when it read without an error.
    fn extension_data(&mut self, r: &mut BitIn, cnt: usize, skip_bit: &mut Option<usize>) -> bool {
        let saved = self.h;
        let b1 = r.pos;
        let header_flag = r.get(1) != 0;
        self.t(format_args!("hf={}", header_flag as u8));
        if header_flag {
            self.header_count += 1;
            self.h.amp_res = r.get(1);
            self.h.start = r.get(4);
            self.h.stop = r.get(4);
            self.h.xover = r.get(3);
            r.get(2);
            let e1 = r.get(1) != 0;
            let e2 = r.get(1) != 0;
            if e1 {
                self.h.freq_scale = r.get(2);
                self.h.alter_scale = r.get(1);
                self.h.noise_bands = r.get(2);
            } else {
                self.h.freq_scale = 2;
                self.h.alter_scale = 1;
                self.h.noise_bands = 2;
            }
            self.extra2 = if e2 {
                [r.get(2), r.get(2), r.get(1), r.get(1)]
            } else {
                EXTRA2_DEFAULT
            };
            let h = self.h;
            self.t(format_args!(
                "hdr={},{},{},{},{},{},{}",
                h.amp_res, h.start, h.stop, h.xover, h.freq_scale, h.alter_scale, h.noise_bands
            ));
        }
        // FAAD2 does not save bs_noise_bands: the fall-back tables use the new one
        let saved = Header {
            noise_bands: self.h.noise_bands,
            ..saved
        };
        let reset = self.prev != Some(self.h);
        self.prev = Some(self.h);
        let mut result = 0;
        if self.header_count != 0 {
            if reset {
                match calc_tables(&self.h, self.rate) {
                    Some(t) => self.tab = t,
                    None => match calc_tables(&saved, self.rate) {
                        Some(t) => self.tab = t,
                        None => result += 1,
                    },
                }
            }
            if result == 0 {
                let ok = if self.stereo {
                    self.cpe(r)
                } else {
                    self.sce(r, skip_bit)
                };
                if !ok {
                    result += 1;
                    if reset && let Some(t) = calc_tables(&saved, self.rate) {
                        self.tab = t;
                    }
                }
            }
        } else {
            result = 1;
        }
        let read = r.pos - b1;
        if 8 * cnt < read {
            r.pos = b1 + 8 * cnt;
        }
        result == 0
    }

    fn extended(&mut self, r: &mut BitIn) -> bool {
        if r.get(1) == 0 {
            return true;
        }
        let mut cnt = r.get(4);
        if cnt == 15 {
            cnt += r.get(8);
        }
        let mut left = 8 * cnt as i32;
        let mut ps_read = false;
        while left > 7 {
            let id = r.get(2);
            let mut used = 2;
            self.t(format_args!("ext={id}"));
            if id == 0 || id == 2 {
                if ps_read {
                    return false;
                }
                ps_read = true;
            }
            if id == 0 {
                // DRM parametric stereo: not reconstructed; FAAD2 reads its fields, which take at most what is left
                self.drm_ps = true;
                let p = r.pos;
                let used_ps = drm_ps_len(r);
                used += (r.pos - p) as i32;
                let _ = used_ps;
            } else if id == 2 {
                // MPEG PS (newer DRM streams may carry it): not read here; its bits stay in the extension data handed to rusty_aac,
                // which decodes it as for HE-AAC v2
                r.pos += (left - 2).max(0) as usize;
                used += (left - 2).max(0);
            } else {
                r.get(6);
                used += 6;
            }
            if used > left {
                return false;
            }
            left -= used;
        }
        if left > 0 {
            r.pos += left as usize;
        }
        true
    }

    fn sce(&mut self, r: &mut BitIn, skip_bit: &mut Option<usize>) -> bool {
        if r.get(1) != 0 {
            r.get(4);
        }
        // DRM: bs_coupling of the channel pair syntax, read and not used
        *skip_bit = Some(r.pos);
        r.get(1);
        self.coupling = false;
        if !self.grid(r, 0) {
            return false;
        }
        let (de, dq) = self.dtdf(r, 0);
        self.invf(r);
        self.envelope(r, 0, &de);
        self.noise(r, 0, &dq);
        self.harmonic(r, 0);
        self.extended(r)
    }

    fn cpe(&mut self, r: &mut BitIn) -> bool {
        if r.get(1) != 0 {
            r.get(4);
            r.get(4);
        }
        self.coupling = r.get(1) != 0;
        if self.coupling {
            if !self.grid(r, 0) {
                return false;
            }
            self.grid[1] = self.grid[0];
            let (de0, dq0) = self.dtdf(r, 0);
            let (de1, dq1) = self.dtdf(r, 1);
            self.invf(r);
            self.envelope(r, 0, &de0);
            self.noise(r, 0, &dq0);
            self.envelope(r, 1, &de1);
            self.noise(r, 1, &dq1);
        } else {
            let saved = self.grid[0];
            if !self.grid(r, 0) {
                return false;
            }
            if !self.grid(r, 1) {
                self.grid[0] = saved;
                return false;
            }
            let (de0, dq0) = self.dtdf(r, 0);
            let (de1, dq1) = self.dtdf(r, 1);
            self.invf(r);
            self.invf(r);
            self.envelope(r, 0, &de0);
            self.envelope(r, 1, &de1);
            self.noise(r, 0, &dq0);
            self.noise(r, 1, &dq1);
        }
        self.harmonic(r, 0);
        self.harmonic(r, 1);
        self.extended(r)
    }
}

/// DRM parametric stereo data (FAAD2 drm_ps_data): read for their length only. Bits used.
fn drm_ps_len(r: &mut BitIn) -> usize {
    let p = r.pos;
    let sa = r.get(1) != 0;
    let pan = r.get(1) != 0;
    if sa {
        let dt = r.get(1) != 0;
        let t: &[[i8; 2]] = if dt {
            &DRM_T_HUFFMAN_SA
        } else {
            &DRM_F_HUFFMAN_SA
        };
        for _ in 0..8 {
            drm_huff(r, t);
        }
    }
    if pan {
        let dt = r.get(1) != 0;
        let t: &[[i8; 2]] = if dt {
            &DRM_T_HUFFMAN_PAN
        } else {
            &DRM_F_HUFFMAN_PAN
        };
        for _ in 0..20 {
            drm_huff(r, t);
        }
    }
    r.pos - p
}

fn drm_huff(r: &mut BitIn, t: &[[i8; 2]]) -> i32 {
    let mut i: i32 = 0;
    while i >= 0 {
        let b = r.get(1) as usize;
        i = t[i as usize][b] as i32;
    }
    i + 15
}
