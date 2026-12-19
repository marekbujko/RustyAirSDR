// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Test material: an ADTS AAC-LC stream at 22.05 or 24 kHz (with or without SBR) written as HDC packets in the `nrsc5 --dump-hdc` layout,
//! so that FAAD2-HDC and the Rust decoder can be compared on mono packets and other block types (there is no HDC encoder). Frames HDC
//! cannot carry are left out; the stream with the frames kept is written too (`kept.aac`), for decoding with stock FAAD2.
//! `cargo run --release -p rusty-air-sdr-mode-hdr --example hdc_pack -- in.aac out.hdc kept.aac [mono block type, default 0]`

use rusty_air_sdr_mode_hdr::hd::hdc::repack::hdc_from_raw;
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        eprintln!("usage: hdc_pack in.aac out.hdc kept.aac [mono block type]");
        std::process::exit(2);
    }
    let bt: u32 = a.get(4).and_then(|v| v.parse().ok()).unwrap_or(0);
    let d = std::fs::read(&a[1]).expect("read");
    let mut o = std::fs::File::create(&a[2]).expect("create");
    let mut k = std::fs::File::create(&a[3]).expect("create");
    let (mut i, mut n, mut kept) = (0usize, 0usize, 0usize);
    while i + 7 <= d.len() {
        if d[i] != 0xFF || d[i + 1] & 0xF0 != 0xF0 {
            break;
        }
        let len =
            ((d[i + 3] & 3) as usize) << 11 | (d[i + 4] as usize) << 3 | (d[i + 5] as usize) >> 5;
        let hl = if d[i + 1] & 1 == 0 { 9 } else { 7 };
        let Some(raw) = d.get(i + hl..i + len) else {
            break;
        };
        if let Some(p) = hdc_from_raw(raw, bt) {
            let l = p.len() + 7;
            let h = [
                0xFF,
                0xF1,
                0x5C,
                0x80 | ((l >> 11) as u8 & 3),
                (l >> 3) as u8,
                ((l & 7) as u8) << 5 | 0x1F,
                0xFC,
            ];
            o.write_all(&h).expect("write");
            o.write_all(&p).expect("write");
            k.write_all(&d[i..i + len]).expect("write");
            kept += 1;
        }
        n += 1;
        i += len;
    }
    println!("frames {n}, kept {kept}");
}
