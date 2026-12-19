// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Bit reading and writing for the HDC frame (most significant bit first).

/// Reads bits from a byte slice; past the end it gives zeros and remembers that it ran out.
#[derive(Clone)]
pub(crate) struct BitIn<'a> {
    d: &'a [u8],
    /// Bits that may be read.
    n: usize,
    pub(crate) pos: usize,
    pub(crate) bad: bool,
}

impl<'a> BitIn<'a> {
    pub(crate) fn new(d: &'a [u8]) -> Self {
        BitIn {
            d,
            n: d.len() * 8,
            pos: 0,
            bad: false,
        }
    }

    /// A reader over the bits `from..to` of the same data, at `from`.
    pub(crate) fn at(&self, from: usize, to: usize) -> Self {
        BitIn {
            d: self.d,
            n: to.min(self.d.len() * 8),
            pos: from,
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

    pub(crate) fn next_bit(&mut self) -> Option<u32> {
        if self.pos >= self.n {
            self.bad = true;
            return None;
        }
        self.pos += 1;
        Some(self.bit_at(self.pos - 1))
    }

    pub(crate) fn get(&mut self, k: u32) -> u32 {
        let mut v = 0u32;
        for _ in 0..k {
            v = (v << 1) | self.next_bit().unwrap_or(0);
        }
        v
    }

    pub(crate) fn skip(&mut self, k: usize) {
        if self.pos + k > self.n {
            self.bad = true;
            self.pos = self.n;
        } else {
            self.pos += k;
        }
    }

    /// The next `k` bits without reading them, `None` when fewer are left.
    pub(crate) fn peek(&self, k: u32) -> Option<u32> {
        if self.pos + k as usize > self.n {
            return None;
        }
        Some((0..k as usize).fold(0, |v, i| (v << 1) | self.bit_at(self.pos + i)))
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
            self.bit((v >> i) & 1);
        }
    }

    fn bit(&mut self, v: u32) {
        if self.n & 7 == 0 {
            self.b.push(0);
        }
        if v != 0
            && let Some(l) = self.b.last_mut()
        {
            *l |= 0x80 >> (self.n & 7);
        }
        self.n += 1;
    }

    /// Copies the bits `from..to` of `src`.
    pub(crate) fn bits_from(&mut self, src: &BitIn, from: usize, to: usize) {
        for p in from..to {
            self.bit(src.bit_at(p));
        }
    }

    /// Copies everything written to `o`.
    pub(crate) fn append(&mut self, o: &BitOut) {
        for p in 0..o.n {
            self.bit(((o.b[p >> 3] >> (7 - (p & 7))) & 1) as u32);
        }
    }
}
