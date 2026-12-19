// SPDX-License-Identifier: Apache-2.0
//! The Rust AC-4 decoder over an access-unit file (tools/c_units.c format), writing the same output as
//! tools/c_pcm.c so the two can be compared byte for byte:
//! `cargo run --release -p rusty-air-sdr-ac4 --example ac4_pcm -- IN.units OUT [opt=val ...]`

use rusty_air_sdr_ac4::decoder::{Config, Decoder, Frame, Status};
use std::io::{Read, Write};

fn put(o: &mut impl Write, f: &Frame) {
    let st = match f.status {
        Status::Ok => 0i32,
        Status::Concealed => 1,
        Status::Bad => 2,
    };
    let mut b = Vec::new();
    b.extend_from_slice(&st.to_le_bytes());
    b.extend_from_slice(&f.index.to_le_bytes());
    for v in [
        f.sequence_counter,
        f.iframe as i32,
        f.seq_jump as i32,
        f.n_channels as i32,
        f.n_samples as i32,
        f.sample_rate,
    ] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    let mut r = [0u8; 32];
    if let Some(s) = f.reason {
        let n = s.len().min(31);
        r[..n].copy_from_slice(&s.as_bytes()[..n]);
    }
    b.extend_from_slice(&r);
    for c in 0..f.n_channels {
        for v in &f.pcm[c][..f.n_samples] {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    o.write_all(&b).unwrap();
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: ac4_pcm IN.units OUT [opt=val ...]");
        std::process::exit(2);
    }
    let mut c = Config::default();
    for o in &a[3..] {
        let (k, v) = o.split_once('=').unwrap_or((o.as_str(), ""));
        let i = || v.parse::<i32>().unwrap_or(0);
        let f = || v.parse::<f64>().unwrap_or(0.0);
        match k {
            "element" => c.element = i(),
            "layout" => c.layout = i(),
            "channels" => c.channels = i(),
            "lookahead" => c.lookahead = i(),
            "presentation" => c.presentation = i(),
            "language" => c.language = v.chars().take(15).collect(),
            "target" => c.target_level = f(),
            "drc" => c.drc = i(),
            "de" => c.de_level = f(),
            "substream" => c.substream = i(),
            "assoc" => c.assoc_gain = f(),
            "ch_mode" => c.ch_mode = i(),
            "present" => c.present = i(),
            "stereo_dmx" => c.stereo_dmx = i(),
            "internal" => c.internal_rate = true,
            "no_guard" => c.no_guard = true,
            "loudness" => c.loudness = true,
            "no_mix" => c.no_mix = true,
            "ajoc_core" => c.ajoc_core = true,
            _ => {
                eprintln!("unknown option {o}");
                std::process::exit(2);
            }
        }
    }
    let Some(mut d) = Decoder::new(&c) else {
        eprintln!("bad config");
        std::process::exit(2);
    };
    let mut data = Vec::new();
    std::fs::File::open(&a[1])
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    let mut o = std::io::BufWriter::new(std::fs::File::create(&a[2]).unwrap());
    let mut fr = Frame::default();
    let mut p = 0;
    while p + 4 <= data.len() {
        let l = u32::from_le_bytes(data[p..p + 4].try_into().unwrap()) as usize;
        p += 4;
        if l > 65537 || p + l > data.len() {
            break;
        }
        let unit = if l != 0 { Some(&data[p..p + l]) } else { None };
        p += l;
        if d.decode_frame(unit, &mut fr) {
            put(&mut o, &fr);
        }
    }
    while d.flush(&mut fr) {
        put(&mut o, &fr);
    }
}
