// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Bit reading and writing for the DRM AAC frame (most significant bit first).

/// Reads bits from a byte slice; past the end it gives zeros and remembers that it ran out.
pub(crate) struct BitIn<'a> {
    d: &'a [u8],
    /// Bits that may be read.
    n: usize,
    pub(crate) pos: usize,
    pub(crate) bad: bool,
}

impl<'a> BitIn<'a> {
    pub(crate) fn new(d: &'a [u8], bits: usize) -> Self {
        BitIn {
            d,
            n: bits.min(d.len() * 8),
            pos: 0,
            bad: false,
        }
    }

    pub(crate) fn bit_at(&self, p: usize) -> u32 {
        if p < self.n {
            ((self.d[p >> 3] >> (7 - (p & 7))) & 1) as u32
        } else {
            0
        }
    }

    pub(crate) fn get(&mut self, k: u32) -> u32 {
        let mut v = 0u32;
        for _ in 0..k {
            if self.pos >= self.n {
                self.bad = true;
                v <<= 1;
                continue;
            }
            v = (v << 1) | self.bit_at(self.pos);
            self.pos += 1;
        }
        v
    }
}

/// Writes bits into bytes.
#[derive(Default)]
pub(crate) struct BitOut {
    pub(crate) b: Vec<u8>,
    pub(crate) n: usize,
}

impl BitOut {
    pub(crate) fn put(&mut self, v: u32, bits: u32) {
        for i in (0..bits).rev() {
            if self.n & 7 == 0 {
                self.b.push(0);
            }
            // more than 32 bits (zero padding of a long segment): the high ones are 0
            if i < 32 && (v >> i) & 1 != 0 {
                *self.b.last_mut().unwrap() |= 0x80 >> (self.n & 7);
            }
            self.n += 1;
        }
    }

    /// Copies the bits `from..to` of `src`.
    pub(crate) fn bits_from(&mut self, src: &BitIn, from: usize, to: usize) {
        for p in from..to {
            self.put(src.bit_at(p), 1);
        }
    }
}

/// The CRC-8 of DRM audio frames (x^8 + x^4 + x^3 + x^2 + 1, all ones at the start, sent inverted) over the bits `from..to` of `src`.
pub(crate) fn crc8_bits(src: &BitIn, from: usize, to: usize) -> u8 {
    let mut r: u32 = 0xFF;
    for p in from..to {
        let b = src.bit_at(p);
        r = ((r << 1) ^ ((b ^ ((r >> 7) & 1)) * 0x11D)) & 0xFF;
    }
    !(r as u8)
}
