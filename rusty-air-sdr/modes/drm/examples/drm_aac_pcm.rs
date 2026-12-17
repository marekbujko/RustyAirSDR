// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Decode a DRM audio frame dump (`drm_frames` lines) with the Rust DRM AAC decoder, for comparing with the FAAD2 reference.
//! Output: per frame a record of u32 channels, u32 samples per channel, u32 rate, i32 error (0 = decoded), then f32 samples (interleaved,
//! scaled to +-32768 as FAAD2's float output). `L` lines (lost super frames) start a new decoder, as the reference tool does.
//! `--loas file` also writes the AAC-LC (+ SBR) blocks the DRM frames were turned into as a LOAS/LATM stream (the configuration in every
//! frame), which FFmpeg can decode: a check of the transcoding that does not go through `rusty_aac`.
//! `cargo run --release -p rusty-air-sdr-mode-drm --example drm_aac_pcm -- frames.txt out.pcm [--trace-sbr] [--faad-sbr] [--loas out.loas]`
//! `--faad-sbr`: after bad SBR data, no SBR until the next SBR header, as FAAD2 does (the default follows fdk-aac).

use rusty_air_sdr_mode_drm::aacdec::{DrmAacDecoder, asc};

/// Bits MSB first.
#[derive(Default)]
struct W {
    b: Vec<u8>,
    n: usize,
}
impl W {
    fn put(&mut self, v: u32, bits: u32) {
        for i in (0..bits).rev() {
            if self.n.is_multiple_of(8) {
                self.b.push(0);
            }
            if (v >> i) & 1 != 0 {
                *self.b.last_mut().unwrap() |= 0x80 >> (self.n % 8);
            }
            self.n += 1;
        }
    }
}

/// One LOAS frame (AudioSyncStream) carrying `raw` with the StreamMuxConfig for `cfg`.
fn loas(cfg: &[u8], cfg_bits: usize, raw: &[u8]) -> Vec<u8> {
    let mut m = W::default();
    m.put(0, 1); // useSameStreamMux
    m.put(0, 1); // audioMuxVersion
    m.put(1, 1); // allStreamsSameTimeFraming
    m.put(0, 6); // numSubFrames
    m.put(0, 4); // numProgram
    m.put(0, 3); // numLayer
    for i in 0..cfg_bits {
        m.put(((cfg[i / 8] >> (7 - i % 8)) & 1) as u32, 1);
    }
    m.put(0, 3); // frameLengthType
    m.put(0xFF, 8); // latmBufferFullness
    m.put(0, 1); // otherDataPresent
    m.put(0, 1); // crcCheckPresent
    let mut l = raw.len();
    while l >= 255 {
        m.put(255, 8);
        l -= 255;
    }
    m.put(l as u32, 8);
    for &b in raw {
        m.put(b as u32, 8);
    }
    let mut o = W::default();
    o.put(0x2B7, 11);
    o.put(m.b.len() as u32, 13);
    for &b in &m.b {
        o.put(b as u32, 8);
    }
    o.b
}
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&a[1]).expect("read the dump");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&a[2]).expect("create the output"));
    let trace = a.iter().any(|x| x == "--trace-sbr");
    let faad_sbr = a.iter().any(|x| x == "--faad-sbr");
    let mut loas_out = a.iter().position(|x| x == "--loas").map(|i| {
        std::io::BufWriter::new(std::fs::File::create(&a[i + 1]).expect("create the LOAS file"))
    });
    let mut dec: Option<(String, DrmAacDecoder)> = None;
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.first() == Some(&"L") {
            dec = None;
            continue;
        }
        if f.len() != 7 || f[0] != "A" || f[1] != "0" {
            continue;
        }
        let key = format!("{} {} {}", f[2], f[3], f[4]);
        if dec.as_ref().is_none_or(|d| d.0 != key) {
            let mut d =
                DrmAacDecoder::new(f[4].parse().unwrap(), f[2] == "1", f[3].parse().unwrap())
                    .expect("decoder");
            d.trace_sbr(trace);
            d.faad_sbr_resync(faad_sbr);
            dec = Some((key, d));
        }
        let d = &mut dec.as_mut().unwrap().1;
        let crc = u8::from_str_radix(f[5], 16).unwrap();
        let bytes: Vec<u8> = (0..f[6].len() / 2)
            .map(|i| u8::from_str_radix(&f[6][2 * i..2 * i + 2], 16).unwrap())
            .collect();
        let res = d.decode(&bytes, crc);
        if let Some(w) = loas_out.as_mut()
            && !d.last_raw.is_empty()
        {
            let (sbr, stereo) = (f[2] == "1", f[3] == "2");
            let c = asc(d.rate(), sbr, stereo);
            let bits = if sbr {
                5 + 4 + 4 + 4 + 5 + 3
            } else {
                5 + 4 + 4 + 3
            };
            w.write_all(&loas(&c, bits, &d.last_raw)).unwrap();
        }
        match res {
            Ok(p) => {
                let n = p.samples.len() / p.channels.max(1) as usize;
                for v in [p.channels as u32, n as u32, p.rate, 0] {
                    out.write_all(&v.to_le_bytes()).unwrap();
                }
                for s in p.samples {
                    out.write_all(&(s * 32768.0).to_le_bytes()).unwrap();
                }
            }
            Err(e) => {
                for v in [0u32, 0, 0, 1 + e as u32] {
                    out.write_all(&v.to_le_bytes()).unwrap();
                }
            }
        }
        if trace {
            for l in d.take_sbr_trace() {
                eprintln!("{l}");
            }
        }
    }
}
