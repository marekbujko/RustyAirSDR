// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Run an 8-bit IQ recording (rtl-sdr cu8 at 1488375 Hz, as nrsc5's `support/sample.xz`) through the HD Radio receiver.
//! Writes the sound (48 kHz stereo s16le) and, with `--dump prog file`, the HDC packets of a program as `nrsc5 --dump-hdc` does (7-byte
//! ADTS-style header + packet; missing or bad packets are left out), to compare with nrsc5 packet for packet.
//! `cargo run --release -p rusty-air-sdr-mode-hdr --example hdr_file -- in.cu8 out.s16 [--program N] [--dump N file]`

use rusty_air_sdr_core::{Complex32, RxOutput};
use rusty_air_sdr_dsp::resample::Resampler;
use rusty_air_sdr_mode_hdr::hd::rx::{HdrReceiver, RATE};
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: hdr_file in.cu8 out.s16 [--program N] [--dump N file]");
        std::process::exit(2);
    }
    let opt = |k: &str, n: usize| a.iter().position(|x| x == k).and_then(|i| a.get(i + n));
    let d = std::fs::read(&a[1]).expect("read input");
    let mut out = std::fs::File::create(&a[2]).expect("create output");
    let mut rx = HdrReceiver::new();
    if let Some(p) = opt("--program", 1) {
        rx.set_param(
            "program",
            &format!("HD{}", p.parse::<i32>().unwrap_or(0) + 1),
        )
        .expect("program");
    }
    let dump = opt("--dump", 1)
        .and_then(|p| p.parse::<i32>().ok())
        .zip(opt("--dump", 2));
    let mut dump_f = dump.map(|(_, f)| std::fs::File::create(f).expect("create dump"));
    if dump.is_some() {
        rx.packet_log = Some(Vec::new());
    }
    let mut rs = Resampler::with_passband(RATE * 2.0, RATE, 0.9);
    let (mut good, mut slots) = (0usize, 0usize);
    let mut o = RxOutput::default();
    let mut bb = Vec::new();
    for chunk in d.chunks(2 * 65536) {
        let x: Vec<Complex32> = chunk
            .chunks_exact(2)
            .map(|c| Complex32::new((c[0] as f32 - 127.5) / 128.0, (c[1] as f32 - 127.5) / 128.0))
            .collect();
        rs.process(&x, &mut bb);
        o.clear();
        rx.process(&bb, &mut o);
        for t in &o.text {
            print!("{}", t.text);
        }
        for dd in &o.decodes {
            println!("decode: {}", dd.summary);
        }
        if let Some(au) = &o.audio {
            let b: Vec<u8> = au
                .samples
                .iter()
                .flat_map(|&v| {
                    ((v * 32767.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes()
                })
                .collect();
            out.write_all(&b).expect("write");
        }
        if let (Some((prog, _)), Some(f), Some(log)) =
            (dump, dump_f.as_mut(), rx.packet_log.as_mut())
        {
            for p in log.drain(..) {
                if p.program != prog {
                    continue;
                }
                slots += 1;
                if let Some(pk) = p.data {
                    good += 1;
                    let len = pk.len() + 7;
                    let h = [
                        0xFF,
                        0xF1,
                        0x5C,
                        0x80 | ((len >> 11) as u8 & 3),
                        (len >> 3) as u8,
                        ((len & 7) as u8) << 5 | 0x1F,
                        0xFC,
                    ];
                    f.write_all(&h).expect("write");
                    f.write_all(&pk).expect("write");
                }
            }
        }
    }
    use rusty_air_sdr_core::Receiver as _;
    println!("status: {}", rx.status().text);
    if dump.is_some() {
        println!("packet slots {slots}, good {good}");
    }
}
