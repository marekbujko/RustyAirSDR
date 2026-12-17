// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Dump the audio frames of a DRM recording, one line each (see `DrmReceiver::dump_frames`), for comparing the audio decoder with a reference.
//! Input: a WAV file of complex baseband (stereo, I left and Q right, 16/24/32-bit integer or 32-bit float) with the DRM signal at 0 Hz,
//! at 48 kHz (DRM30, brought up to the receiver's 192 kHz here) or 192 kHz; or a mono WAV of a real intermediate frequency signal (as the Dream
//! project's sample recordings), mixed down from `--if <Hz>` (default 12000).
//! `cargo run --release -p rusty-air-sdr-mode-drm --example drm_frames -- in.wav [--swap] [--if 12000] > frames.txt`

use rusty_air_sdr_core::{Complex32, Receiver, RxOutput};
use rusty_air_sdr_mode_drm::DrmReceiver;

fn read_wav(path: &str, if_hz: f64) -> (u32, Vec<Complex32>) {
    let d = std::fs::read(path).expect("read the file");
    assert!(&d[..4] == b"RIFF" && &d[8..12] == b"WAVE", "not a WAV file");
    let (mut fmt, mut at) = (None, 12usize);
    while at + 8 <= d.len() {
        let id = &d[at..at + 4];
        let len = u32::from_le_bytes(d[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &d[at + 8..(at + 8 + len).min(d.len())];
        if id == b"fmt " {
            let tag = u16::from_le_bytes([body[0], body[1]]);
            let ch = u16::from_le_bytes([body[2], body[3]]);
            let rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            let bits = u16::from_le_bytes([body[14], body[15]]);
            assert!(
                ch == 1 || ch == 2,
                "the WAV file must have one channel (real) or two (I and Q)"
            );
            fmt = Some((tag, rate, bits, ch as usize));
        } else if id == b"data" {
            let (tag, rate, bits, ch) = fmt.expect("fmt before data");
            let bps = bits as usize / 8;
            let v = |s: &[u8]| -> f32 {
                match (tag, bits) {
                    (3, 32) => f32::from_le_bytes(s.try_into().unwrap()),
                    (_, 16) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
                    (_, 24) => {
                        (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0
                    }
                    (_, 32) => i32::from_le_bytes(s.try_into().unwrap()) as f32 / 2_147_483_648.0,
                    _ => panic!("unsupported sample format {tag}/{bits}"),
                }
            };
            if ch == 1 {
                let w = -2.0 * std::f64::consts::PI * if_hz / rate as f64;
                let iq = body
                    .chunks_exact(bps)
                    .enumerate()
                    .map(|(n, f)| {
                        let a = w * n as f64;
                        Complex32::new(a.cos() as f32, a.sin() as f32) * v(f)
                    })
                    .collect();
                return (rate, iq);
            }
            let iq = body
                .chunks_exact(2 * bps)
                .map(|f| Complex32::new(v(&f[..bps]), v(&f[bps..])))
                .collect();
            return (rate, iq);
        }
        at += 8 + len + (len & 1);
    }
    panic!("no data chunk");
}

/// Up by 4 (zero stuffing and a windowed-sinc low pass at the old Nyquist rate).
fn up4(x: &[Complex32]) -> Vec<Complex32> {
    const H: usize = 64;
    let taps: Vec<f32> = (0..=2 * H)
        .map(|i| {
            let t = (i as f32 - H as f32) / 4.0;
            let s = if t == 0.0 {
                1.0
            } else {
                (std::f32::consts::PI * t).sin() / (std::f32::consts::PI * t)
            };
            let w =
                0.5 + 0.5 * (std::f32::consts::PI * (i as f32 - H as f32) / (H as f32 + 1.0)).cos();
            s * w
        })
        .collect();
    let n = x.len() * 4;
    (0..n)
        .map(|k| {
            let mut acc = Complex32::new(0.0, 0.0);
            for (i, &t) in taps.iter().enumerate() {
                let j = k as isize + i as isize - H as isize;
                if j >= 0 && (j as usize) < n && j % 4 == 0 {
                    acc += x[j as usize / 4] * t;
                }
            }
            acc
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args
        .get(1)
        .expect("usage: drm_frames in.wav [--if Hz] [--swap] [--wav sound.wav]");
    let if_hz = args
        .iter()
        .position(|a| a == "--if")
        .and_then(|i| args.get(i + 1))
        .map_or(12_000.0, |v| v.parse().expect("--if <Hz>"));
    let (rate, mut iq) = read_wav(path, if_hz);
    if args.iter().any(|a| a == "--swap") {
        for v in iq.iter_mut() {
            *v = Complex32::new(v.im, v.re);
        }
    }
    let iq = match rate {
        48_000 => up4(&iq),
        192_000 => iq,
        r => panic!("{r} Hz: use 48 or 192 kHz"),
    };
    let mut rx = DrmReceiver::new();
    rx.dump_frames(true);
    let wav = args
        .iter()
        .position(|a| a == "--wav")
        .and_then(|i| args.get(i + 1));
    let mut sound: Vec<f32> = Vec::new();
    for c in iq.chunks(19_200) {
        let mut out = RxOutput::default();
        rx.process(c, &mut out);
        for l in rx.take_dump() {
            println!("{l}");
        }
        if let Some(a) = out.audio {
            sound.extend_from_slice(&a.samples);
        }
    }
    eprintln!("{}", rx.status().text);
    if let Some(w) = wav {
        // 48 kHz stereo, 16 bit
        let mut b = Vec::with_capacity(44 + 2 * sound.len());
        let data = (2 * sound.len()) as u32;
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&48_000u32.to_le_bytes());
        b.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data.to_le_bytes());
        for v in &sound {
            b.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
        }
        std::fs::write(w, b).expect("write the WAV");
        eprintln!("{} s of sound in {w}", sound.len() / 2 / 48_000);
    }
}
