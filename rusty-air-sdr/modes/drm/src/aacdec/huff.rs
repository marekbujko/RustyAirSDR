// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The AAC Huffman codebooks as prefix trees (scale factors and spectral codebooks 1 to 11), and the reverse: symbol to code word.

use super::tables::*;
use std::sync::OnceLock;

/// A spectral codebook: tuple size, signed or not, largest value, codes.
pub(crate) struct Cb {
    pub(crate) dim: usize,
    pub(crate) signed: bool,
    pub(crate) lav: i32,
    pub(crate) code: &'static [u16],
    pub(crate) bits: &'static [u8],
}

pub(crate) fn cb(c: usize) -> &'static Cb {
    static T: [Cb; 12] = [
        Cb {
            dim: 0,
            signed: false,
            lav: 0,
            code: &[],
            bits: &[],
        },
        Cb {
            dim: 4,
            signed: true,
            lav: 1,
            code: &SPEC_CODE_1,
            bits: &SPEC_BITS_1,
        },
        Cb {
            dim: 4,
            signed: true,
            lav: 1,
            code: &SPEC_CODE_2,
            bits: &SPEC_BITS_2,
        },
        Cb {
            dim: 4,
            signed: false,
            lav: 2,
            code: &SPEC_CODE_3,
            bits: &SPEC_BITS_3,
        },
        Cb {
            dim: 4,
            signed: false,
            lav: 2,
            code: &SPEC_CODE_4,
            bits: &SPEC_BITS_4,
        },
        Cb {
            dim: 2,
            signed: true,
            lav: 4,
            code: &SPEC_CODE_5,
            bits: &SPEC_BITS_5,
        },
        Cb {
            dim: 2,
            signed: true,
            lav: 4,
            code: &SPEC_CODE_6,
            bits: &SPEC_BITS_6,
        },
        Cb {
            dim: 2,
            signed: false,
            lav: 7,
            code: &SPEC_CODE_7,
            bits: &SPEC_BITS_7,
        },
        Cb {
            dim: 2,
            signed: false,
            lav: 7,
            code: &SPEC_CODE_8,
            bits: &SPEC_BITS_8,
        },
        Cb {
            dim: 2,
            signed: false,
            lav: 12,
            code: &SPEC_CODE_9,
            bits: &SPEC_BITS_9,
        },
        Cb {
            dim: 2,
            signed: false,
            lav: 12,
            code: &SPEC_CODE_10,
            bits: &SPEC_BITS_10,
        },
        Cb {
            dim: 2,
            signed: false,
            lav: 16,
            code: &SPEC_CODE_11,
            bits: &SPEC_BITS_11,
        },
    ];
    &T[c.min(11)]
}

/// The values of symbol `idx` (first value most significant).
pub(crate) fn values(c: usize, mut idx: usize, v: &mut [i32; 4]) {
    let b = cb(c);
    let base = if b.signed { 2 * b.lav + 1 } else { b.lav + 1 } as usize;
    for i in (0..b.dim).rev() {
        v[i] = (idx % base) as i32;
        idx /= base;
        if b.signed {
            v[i] -= b.lav;
        }
    }
}

/// The symbol of values `v` (unsigned codebooks: magnitudes; codebook 11: 16 stands for the escape).
pub(crate) fn index(c: usize, v: &[i32]) -> usize {
    let b = cb(c);
    let base = if b.signed { 2 * b.lav + 1 } else { b.lav + 1 };
    let mut idx = 0i32;
    for &x in v.iter().take(b.dim) {
        idx = idx * base + if b.signed { x + b.lav } else { x };
    }
    idx as usize
}

/// A binary prefix tree: node 0 is the root; `child[bit]` < 0 is none; `sym` >= 0 at a leaf.
pub(crate) struct Tree {
    nodes: Vec<([i32; 2], i32)>,
}

impl Tree {
    fn build(code: impl Iterator<Item = (u32, u8)>) -> Tree {
        let mut nodes = vec![([-1, -1], -1)];
        for (s, (c, n)) in code.enumerate() {
            let mut cur = 0usize;
            for b in (0..n).rev() {
                let bit = ((c >> b) & 1) as usize;
                if nodes[cur].0[bit] < 0 {
                    nodes[cur].0[bit] = nodes.len() as i32;
                    nodes.push(([-1, -1], -1));
                }
                cur = nodes[cur].0[bit] as usize;
            }
            nodes[cur].1 = s as i32;
        }
        Tree { nodes }
    }

    /// The next symbol, reading bits with `next` (`None` when they run out): `Ok(sym)`, `Err(true)` out of bits, `Err(false)` no such code.
    pub(crate) fn read(&self, mut next: impl FnMut() -> Option<u32>) -> Result<usize, bool> {
        let mut cur = 0usize;
        loop {
            let b = next().ok_or(true)? as usize;
            let c = self.nodes[cur].0[b & 1];
            if c < 0 {
                return Err(false);
            }
            cur = c as usize;
            if self.nodes[cur].1 >= 0 {
                return Ok(self.nodes[cur].1 as usize);
            }
        }
    }
}

pub(crate) fn scale_tree() -> &'static Tree {
    static T: OnceLock<Tree> = OnceLock::new();
    T.get_or_init(|| {
        Tree::build(
            SCALE_CODE
                .iter()
                .zip(SCALE_BITS.iter())
                .map(|(&c, &n)| (c, n)),
        )
    })
}

pub(crate) fn spec_tree(c: usize) -> &'static Tree {
    static T: OnceLock<Vec<Tree>> = OnceLock::new();
    &T.get_or_init(|| {
        (0..12)
            .map(|c| {
                let b = cb(c);
                Tree::build(
                    b.code
                        .iter()
                        .zip(b.bits.iter())
                        .map(|(&c, &n)| (c as u32, n)),
                )
            })
            .collect()
    })[c.clamp(1, 11)]
}
