// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! Error codes, the bit reader, variable_bits and Huffman decoding (libac4dec `ac4_internal.h`). In the C a broken
//! rule ends the frame's parse with a longjmp carrying a code; here it is an `Err(code)` passed up with `?`.

/// Error codes; the names are libac4dec's (and its Python reference's robust.py) reason strings.
pub mod e {
    pub const TOC_PARSE: u8 = 1;
    pub const TOC_SEQ_RANGE: u8 = 2;
    pub const TOC_SIZES: u8 = 3;
    pub const TOC_VERSION: u8 = 4;
    pub const TOC_RATE: u8 = 5;
    pub const TOC_SHAPE: u8 = 6;
    pub const MP4_SIZE: u8 = 7;
    pub const AUDIO_OVERRUN: u8 = 8;
    pub const AUDIO_CLOSURE: u8 = 9;
    pub const ELEMENT_MODE: u8 = 10;
    pub const ELEMENT_PARSE: u8 = 11;
    pub const SECT_CB: u8 = 12;
    pub const SECT_LEN: u8 = 13;
    pub const MAX_SFB: u8 = 14;
    pub const QUANT: u8 = 15;
    pub const SF_RANGE: u8 = 16;
    pub const LEVEL: u8 = 17;
    pub const INTERNAL: u8 = 18;
    pub const UNKNOWN_ELEMENT: u8 = 19;
    pub const SEQ_OUTLIER: u8 = 20;
    pub const ASPX_CONFIG: u8 = 21;
    pub const ASPX_PARSE: u8 = 22;
    pub const ASPX_NUM_ENV: u8 = 23;
    pub const ASPX_BORDERS: u8 = 24;
    pub const ACPL_PARSE: u8 = 25;
    pub const AUDIO_LATE: u8 = 26;
    pub const GUARD_LEVEL: u8 = 27;
    pub const ASPX_LEVEL: u8 = 28;
    pub const TOC_PRESENTATION: u8 = 29;
    pub const TOC_UNSUPPORTED: u8 = 30;
    pub const TRANSF_LEN: u8 = 31;
    pub const CHEL_MATSEL: u8 = 32;
    pub const ADD_CH: u8 = 33;
    pub const GUARD_TRUEPK: u8 = 34;
    pub const COUNT: u8 = 35;
}

const REASONS: [&str; e::COUNT as usize] = [
    "none",
    "toc.parse",
    "toc.seq_range",
    "toc.sizes",
    "toc.version",
    "toc.rate",
    "toc.shape",
    "mp4.size",
    "audio_size.overrun",
    "audio_size.closure",
    "element.mode",
    "element.parse",
    "asf.sect_cb",
    "asf.sect_len",
    "asf.max_sfb",
    "asf.quant",
    "asf.sf_range",
    "asf.level",
    "decoder.internal",
    "element.unknown",
    "seq.outlier",
    "aspx.config",
    "aspx.parse",
    "aspx.num_env",
    "aspx.borders",
    "acpl.parse",
    "audio_size.late",
    "guard.level",
    "aspx.level",
    "toc.presentation",
    "toc.unsupported_rate",
    "asf.transf_length",
    "asf.chel_matsel",
    "asf.add_ch",
    "guard.truepk",
];

/// The reason string of a code.
pub fn reason_name(code: u8) -> &'static str {
    if code == 0 || code >= e::COUNT {
        "decoder.internal"
    } else {
        REASONS[code as usize]
    }
}

pub type R<T> = Result<T, u8>;

/// MSB-first bit reader over `nbits` bits of `d`; reading past the end gives `Err(eof_code)`.
#[derive(Clone)]
pub struct Bits<'a> {
    pub d: &'a [u8],
    pub nbits: usize,
    pub p: usize,
    pub eof_code: u8,
}

impl<'a> Bits<'a> {
    pub fn new(d: &'a [u8], eof_code: u8) -> Bits<'a> {
        Bits {
            d,
            nbits: d.len() * 8,
            p: 0,
            eof_code,
        }
    }

    /// u(n), 0 <= n <= 32.
    #[inline]
    pub fn u(&mut self, n: u32) -> R<u32> {
        let p = self.p;
        if n == 0 {
            if p > self.nbits {
                return Err(self.eof_code);
            }
            return Ok(0);
        }
        if p + n as usize > self.nbits {
            return Err(self.eof_code);
        }
        let q = p >> 3;
        let sh = (p & 7) as u32;
        let nb = ((sh + n + 7) >> 3) as usize;
        let mut acc: u64 = 0;
        for i in 0..nb {
            acc = (acc << 8) | self.d[q + i] as u64;
        }
        acc >>= nb as u32 * 8 - sh - n;
        self.p = p + n as usize;
        if n == 32 {
            return Ok(acc as u32);
        }
        Ok((acc & ((1u64 << n) - 1)) as u32)
    }

    /// u(n) as i32 (n < 32).
    #[inline]
    pub fn ui(&mut self, n: u32) -> R<i32> {
        Ok(self.u(n)? as i32)
    }

    #[inline]
    pub fn bit(&mut self) -> R<u32> {
        let p = self.p;
        if p >= self.nbits {
            return Err(self.eof_code);
        }
        self.p = p + 1;
        Ok(((self.d[p >> 3] >> (7 - (p & 7))) & 1) as u32)
    }

    #[inline]
    pub fn flag(&mut self) -> R<bool> {
        Ok(self.bit()? != 0)
    }

    /// Skip n bits.
    pub fn skip(&mut self, n: usize) -> R<()> {
        if self.p + n > self.nbits {
            return Err(self.eof_code);
        }
        self.p += n;
        Ok(())
    }

    pub fn align(&mut self) {
        self.p = (self.p + 7) & !7;
    }

    /// variable_bits(n) (Table 3); above 32 bits it fails with the eof code.
    pub fn vb(&mut self, n: u32) -> R<u64> {
        let mut val: u64 = 0;
        loop {
            val += self.u(n)? as u64;
            if self.bit()? == 0 {
                return Ok(val);
            }
            if val >> 32 != 0 {
                return Err(self.eof_code);
            }
            val <<= n;
            val += 1u64 << n;
        }
    }
}

/// A Huffman decoding tree: two entries per node, > 0 child, < 0 -(symbol + 1), 0 no code.
pub struct Huff {
    node: Vec<i32>,
}

impl Huff {
    /// None when the book is not a prefix code.
    pub fn build(bk: &crate::tables::Book) -> Option<Huff> {
        let total: usize = bk.len.iter().map(|&l| l as usize).sum();
        let cap = total + 2;
        let mut node = vec![0i32; cap * 2];
        let mut n_nodes = 1usize;
        let mut ok = true;
        for (i, (&l, &code)) in bk.len.iter().zip(bk.cw.iter()).enumerate() {
            let l = l as u32;
            if l == 0 {
                continue;
            }
            let mut nd = 0usize;
            for k in 0..l {
                let bit = ((code >> (l - 1 - k)) & 1) as usize;
                let slot = 2 * nd + bit;
                if k == l - 1 {
                    if node[slot] != 0 {
                        ok = false;
                    }
                    node[slot] = -(i as i32 + 1);
                } else {
                    if node[slot] < 0 {
                        ok = false;
                        break;
                    }
                    if node[slot] == 0 {
                        if n_nodes >= cap {
                            ok = false;
                            break;
                        }
                        node[slot] = n_nodes as i32;
                        n_nodes += 1;
                    }
                    nd = node[slot] as usize;
                }
            }
        }
        ok.then_some(Huff { node })
    }

    #[inline]
    pub fn decode(&self, b: &mut Bits) -> R<i32> {
        let mut nd = 0usize;
        loop {
            let nx = self.node[2 * nd + b.bit()? as usize];
            if nx < 0 {
                return Ok(-nx - 1);
            }
            if nx == 0 {
                return Err(b.eof_code);
            }
            nd = nx as usize;
        }
    }
}

/// numpy's pairwise summation (np.add.reduce over a contiguous run).
pub fn np_sum(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        let mut r = 0.0;
        for v in a {
            r += *v;
        }
        r
    } else if n <= 128 {
        let mut r = [0.0f64; 8];
        r.copy_from_slice(&a[..8]);
        let mut i = 8;
        while i < n - (n % 8) {
            for j in 0..8 {
                r[j] += a[i + j];
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        while i < n {
            res += a[i];
            i += 1;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        np_sum(&a[..n2]) + np_sum(&a[n2..])
    }
}
