// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The bulk stream's 1024-byte blocks into samples.

use super::*;

fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

/// One block's samples.
pub fn unpack_block(f: Format, b: &[u8], out: &mut Vec<Complex32>) {
    let s = &b[16..];
    const K: f32 = 1.0 / 32768.0;
    let v16 = |x: u16| f32::from(x as i16) * K;
    match f {
        Format::S14 => out.extend(s.chunks_exact(4).take(252).map(|p| {
            Complex32::new(
                v16(u16::from(p[0]) << 2 | u16::from(p[1]) << 10),
                v16(u16::from(p[2]) << 2 | u16::from(p[3]) << 10),
            )
        })),
        Format::S12 => out.extend(s.chunks_exact(3).take(336).map(|p| {
            Complex32::new(
                v16(u16::from(p[0]) << 4 | u16::from(p[1] & 0x0f) << 12),
                v16(u16::from(p[1] & 0xf0) | u16::from(p[2]) << 8),
            )
        })),
        Format::S10 => {
            for grp in 0..6 {
                let gp = &s[grp * 164..];
                let range = le32(&gp[160..]);
                for k in 0..16 {
                    let p = &gp[k * 10..];
                    let mut v = [0u16; 8];
                    for h in 0..2 {
                        let q = &p[5 * h..];
                        let (q0, q1, q2, q3, q4) = (
                            u16::from(q[0]),
                            u16::from(q[1]),
                            u16::from(q[2]),
                            u16::from(q[3]),
                            u16::from(q[4]),
                        );
                        v[4 * h] = q0 << 6 | (q1 & 0x03) << 14;
                        v[4 * h + 1] = (q1 & 0xfc) << 4 | (q2 & 0x0f) << 12;
                        v[4 * h + 2] = (q2 & 0xf0) << 2 | (q3 & 0x3f) << 10;
                        v[4 * h + 3] = (q3 & 0xc0) | q4 << 8;
                    }
                    let sc = match (range >> (2 * k)) & 3 {
                        0 => 0.25,
                        1 => 0.5,
                        _ => 1.0,
                    };
                    for j in 0..4 {
                        out.push(Complex32::new(v16(v[2 * j]) * sc, v16(v[2 * j + 1]) * sc));
                    }
                }
            }
        }
        Format::S8 => {
            out.extend(s.chunks_exact(2).take(504).map(|p| {
                Complex32::new(f32::from(p[0] as i8) / 128.0, f32::from(p[1] as i8) / 128.0)
            }))
        }
    }
}

impl Unpacker {
    pub fn new(format: Format) -> Unpacker {
        Unpacker {
            format,
            carry: Vec::new(),
            expect: None,
            lost: 0,
        }
    }

    pub fn feed(&mut self, mut p: &[u8], out: &mut Vec<Complex32>) {
        if !self.carry.is_empty() {
            let m = (BLOCK - self.carry.len()).min(p.len());
            self.carry.extend_from_slice(&p[..m]);
            p = &p[m..];
            if self.carry.len() < BLOCK {
                return;
            }
            let b = std::mem::take(&mut self.carry);
            self.take(&b, out);
        }
        let mut blocks = p.chunks_exact(BLOCK);
        for b in &mut blocks {
            self.take(b, out);
        }
        self.carry.extend_from_slice(blocks.remainder());
    }

    fn take(&mut self, b: &[u8], out: &mut Vec<Complex32>) {
        let ctr = le32(b);
        if let Some(e) = self.expect {
            let gap = ctr.wrapping_sub(e);
            if gap < 0x8000_0000 {
                self.lost += u64::from(gap);
            }
        }
        self.expect = Some(ctr.wrapping_add(super::device::finfo(self.format).2 as u32));
        unpack_block(self.format, b, out);
    }
}
