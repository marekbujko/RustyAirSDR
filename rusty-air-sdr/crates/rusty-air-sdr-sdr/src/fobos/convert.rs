// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The radio's raw samples to float I/Q, as RigExpert's libraries make them
//! (ported from `fobos_rx_convert_samples` / `fobos_rx_calibrate` of
//! libfobos and `fobos_sdr_convert_all` / `fobos_sdr_convert_buff` of
//! libfobos-sdr-agile, LGPL-2.1-or-later, RigExpert). Two 14-bit converter
//! words per sample in 16-bit little-endian words; a slow DC filter; the
//! amplitude of Q follows I (the analogue I/Q paths differ a little). The
//! output keeps the libraries' scale (full scale = 0.25), so the same code
//! after it serves our driver and the vendor library.

/// libfobos `FOBOS_SWAP_IQ_HW`: the board swaps I and Q.
const SWAP_IQ_HW: bool = true;
/// libfobos' DC filter coefficient.
const DC_K: f32 = 0.0004;
/// One pack of the agile firmware: 4096 samples, 16384 bytes.
pub const AGILE_PACK: usize = 0x4000;

/// The conversion state of one radio.
#[derive(Debug, Clone)]
pub struct Conv {
    /// The agile firmware (frame flags in the data) or the stock one.
    pub agile: bool,
    /// The HF inputs are sampled directly (no calibration, fixed order).
    pub direct: bool,
    /// The band plan swaps I and Q (stock firmware: set by the tuning).
    pub swap_iq: bool,
    dc: (f32, f32),
    avg: (f32, f32),
    scale: (f32, f32),
    /// Blocks dropped because they were not a whole transfer.
    pub short: u64,
}

impl Conv {
    pub fn new(agile: bool) -> Conv {
        Conv {
            agile,
            direct: false,
            swap_iq: false,
            dc: (8192.0, 8192.0),
            avg: (0.0, 0.0),
            scale: (1.0 / 32768.0, 1.0 / 32768.0),
            short: 0,
        }
    }

    /// A new stream: the libraries reset the calibration average at each
    /// `read_async`.
    pub fn restart(&mut self) {
        self.avg = (0.0, 0.0);
    }

    /// One transfer of `size` bytes (`size` = what the stream was started
    /// with) to interleaved I/Q floats. A shorter block is dropped, as the
    /// libraries do.
    pub fn transfer(&mut self, raw: &[u8], size: usize, out: &mut Vec<f32>) {
        if raw.len() != size || !size.is_multiple_of(16) {
            self.short += 1;
            return;
        }
        let words: Vec<i16> = raw
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        let start = out.len();
        out.resize(start + words.len(), 0.0);
        let dst = &mut out[start..];
        if self.agile {
            self.agile_all(&words, dst);
        } else {
            self.buff(&words, dst, 0.001);
        }
    }

    /// `fobos_sdr_convert_all`: the first two words carry flags (bit 15:
    /// I/Q swapped, bit 14: the two packs of each pair arrive in reverse).
    fn agile_all(&mut self, w: &[i16], dst: &mut [f32]) {
        let (p0, p1) = (w[0] as u16, w[1] as u16);
        self.swap_iq = p0 & 0x8000 != 0 && p1 & 0x8000 != 0;
        let packs_swapped = p0 & 0x4000 != 0 && p1 & 0x4000 != 0;
        if !self.direct {
            self.calibrate(&w[..w.len() / 16], 0.0001);
        }
        let pack = AGILE_PACK / 2; // words in a pack
        if packs_swapped && w.len() >= 2 * pack {
            for p in 0..w.len() / (2 * pack) {
                let a = &w[p * 2 * pack..(p * 2 + 1) * pack];
                let b = &w[(p * 2 + 1) * pack..(p * 2 + 2) * pack];
                let (d0, d1) = dst[p * 2 * pack..(p * 2 + 2) * pack].split_at_mut(pack);
                self.buff(b, d0, 0.0001);
                self.buff(a, d1, 0.0001);
            }
        } else {
            self.buff(w, dst, 0.0001);
        }
    }

    /// `fobos_rx_calibrate`: the mean absolute deviation of I and of Q
    /// (averaged slowly with `k`) sets the scale of Q. The libraries carry
    /// the mean into the deviation sum; kept so, to match them.
    fn calibrate(&mut self, w: &[i16], k: f32) {
        let n = w.len() / 2;
        if n == 0 {
            return;
        }
        let chunks = n / 4;
        let (mut sr, mut si) = (0i64, 0i64);
        for c in w.chunks_exact(8).take(chunks) {
            sr += i64::from(c[0]) + i64::from(c[2]) + i64::from(c[4]) + i64::from(c[6]);
            si += i64::from(c[1]) + i64::from(c[3]) + i64::from(c[5]) + i64::from(c[7]);
        }
        // C divides by a size_t: a negative sum wraps (raw words with the
        // top bits set); done the same way
        sr = ((sr as u64) / n as u64) as i64;
        si = ((si as u64) / n as u64) as i64;
        let (ar, ai) = (sr as i16 as i32, si as i16 as i32);
        for c in w.chunks_exact(8).take(chunks) {
            for j in 0..4 {
                sr += i64::from((i32::from(c[2 * j]) - ar).abs());
                si += i64::from((i32::from(c[2 * j + 1]) - ai).abs());
            }
        }
        self.avg.0 += k * (sr as f32 - self.avg.0);
        self.avg.1 += k * (si as f32 - self.avg.1);
        if self.avg.0 > 0.0 && self.avg.1 > 0.0 && !self.direct {
            let ratio = self.avg.0 / self.avg.1;
            if ratio < 1.6 && ratio > 0.625 {
                self.scale.1 = self.scale.0 * ratio;
            }
        }
    }

    /// `fobos_rx_convert_samples` / `fobos_sdr_convert_buff` over whole
    /// groups of four samples.
    fn buff(&mut self, w: &[i16], dst: &mut [f32], k: f32) {
        let mut swap = self.swap_iq ^ SWAP_IQ_HW;
        let mut scale = (1.0 / 32768.0, 1.0 / 32768.0);
        if self.direct {
            swap = SWAP_IQ_HW;
        } else {
            self.calibrate(&w[..w.len() / 16], k);
            scale = self.scale;
        }
        let (mut dr, mut di) = self.dc;
        let n = w.len() / 8 * 8;
        for (s, d) in w[..n].chunks_exact(2).zip(dst.chunks_exact_mut(2)) {
            let (a, b) = (
                f32::from(s[0] as u16 & 0x3fff),
                f32::from(s[1] as u16 & 0x3fff),
            );
            let (re, im) = if swap { (b, a) } else { (a, b) };
            dr += DC_K * (re - dr);
            di += DC_K * (im - di);
            d[0] = (re - dr) * scale.0;
            d[1] = (im - di) * scale.1;
        }
        self.dc = (dr, di);
    }
}
