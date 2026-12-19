// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Decode HDC packets with the Rust HDC decoder, for comparing with FAAD2 + nrsc5's HDC patch.
//! Input: an `nrsc5 --dump-hdc` file (each packet behind a 7-byte ADTS-style header whose 13-bit length counts the header).
//! Output: 16-bit little-endian stereo PCM at 44.1 kHz, rounded and clipped as FAAD2's 16-bit output; packets that do not decode give nothing
//! (as FAAD2), and a line per packet on stdout: index, length, block type, error.
//! `--adts file` also writes the AAC-LC (+ SBR) blocks the packets were turned into as ADTS (22.05 kHz, implicit SBR), which stock FAAD2
//! and FFmpeg decode: a check of the transcoding that does not go through `rusty_aac`.
//! `--core`: no SBR (22.05 kHz core only, 1024 frames per packet; the ADTS then has no SBR either).
//! `--f32 file` writes the samples as f32 scaled to +-32768 (FAAD2's float output).
//! `cargo run --release -p rusty-air-sdr-mode-hdr --example hdc_pcm -- in.hdc out.s16 [--adts out.aac] [--f32 out.f32] [--core]`

use rusty_air_sdr_mode_hdr::hd::hdc::HdcDecoder;
use std::io::Write;

fn adts(raw: &[u8], stereo: bool) -> Vec<u8> {
    let len = raw.len() + 7;
    let ch = if stereo { 2u8 } else { 1 };
    let mut h = vec![
        0xFF,
        0xF1,
        (1 << 6) | (7 << 2) | (ch >> 2),
        ((ch & 3) << 6) | ((len >> 11) as u8 & 3),
        (len >> 3) as u8,
        ((len & 7) as u8) << 5 | 0x1F,
        0xFC,
    ];
    h.extend_from_slice(raw);
    h
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: hdc_pcm in.hdc out.s16 [--adts out.aac] [--f32 out.f32]");
        std::process::exit(2);
    }
    let opt = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1));
    let d = std::fs::read(&a[1]).expect("read input");
    let mut out = std::fs::File::create(&a[2]).expect("create output");
    let mut aac = opt("--adts").map(|p| std::fs::File::create(p).expect("create adts"));
    let mut f32o = opt("--f32").map(|p| std::fs::File::create(p).expect("create f32"));
    let mut dec = HdcDecoder::new();
    if a.iter().any(|x| x == "--core") {
        dec.core_only(true);
    }
    let (mut i, mut n) = (0usize, 0usize);
    while i + 7 <= d.len() {
        let len =
            (((d[i + 3] & 3) as usize) << 11 | (d[i + 4] as usize) << 3 | (d[i + 5] as usize) >> 5)
                .max(7);
        let Some(p) = d.get(i + 7..i + len) else {
            break;
        };
        let r = dec.decode(p).map(|s| s.to_vec());
        if let Ok(s) = &r {
            let mut b = Vec::with_capacity(s.len() * 2);
            for &x in s {
                let v = (x * 32768.0).clamp(-32768.0, 32767.0).round_ties_even() as i16;
                b.extend_from_slice(&v.to_le_bytes());
            }
            out.write_all(&b).expect("write");
            if let Some(f) = f32o.as_mut() {
                let fb: Vec<u8> = s
                    .iter()
                    .flat_map(|&x| (x * 32768.0).to_le_bytes())
                    .collect();
                f.write_all(&fb).expect("write");
            }
            if let Some(f) = aac.as_mut() {
                f.write_all(&adts(&dec.last_raw, matches!(dec.block_type, 2 | 7)))
                    .expect("write");
            }
        }
        println!(
            "{n} {} bt={} {:?}",
            p.len(),
            p.first().map(|b| b >> 5).unwrap_or(0),
            r.err()
        );
        i += len;
        n += 1;
    }
}
