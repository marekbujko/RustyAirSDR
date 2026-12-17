// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Known answers from real DRM frames (Dream project sample recordings: Radio Netherlands Worldwide, AAC 12 kHz; Deutsche Welle, AAC
//! 24 kHz + SBR) and damaged-frame robustness.

use super::*;
use crate::sound::DrmSound;

struct Frame {
    rate: u32,
    sbr: bool,
    mode: i32,
    crc: u8,
    data: Vec<u8>,
}

/// `A coding sbr mode rate crc hex` lines (the `drm_frames` dump).
fn frames(text: &str) -> Vec<Frame> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() != 7 || f[0] != "A" {
                return None;
            }
            let hex = f[6];
            Some(Frame {
                sbr: f[2] == "1",
                mode: f[3].parse().ok()?,
                rate: f[4].parse().ok()?,
                crc: u8::from_str_radix(f[5], 16).ok()?,
                data: (0..hex.len() / 2)
                    .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                    .collect(),
            })
        })
        .collect()
}

const RNW: &str = include_str!("../../tests/data/rnw_aac12.txt");
const RNW_FAAD: &[u8] = include_bytes!("../../tests/data/rnw_aac12.faad.i16");
const DW: &str = include_str!("../../tests/data/dw_aac24_sbr.txt");

/// AAC 12 kHz with long and short (grouped) windows against FAAD2 2.11.2 (DRM build, float output, with the short-window
/// de-interleave fix): within 1 LSB on 16 bits. Without the de-interleave frame 6 (eight short windows in four groups) is far off.
#[test]
fn rnw_matches_reference() {
    let fr = frames(RNW);
    assert_eq!(fr.len(), 16);
    let refs: Vec<i16> = RNW_FAAD
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    let mut d = DrmAacDecoder::new(fr[0].rate, fr[0].sbr, fr[0].mode).unwrap();
    let mut worst = 0f32;
    let mut sq = 0f64;
    let mut n = 0usize;
    for (k, f) in fr.iter().enumerate() {
        let pcm = d.decode(&f.data, f.crc).unwrap();
        assert_eq!(
            (pcm.rate, pcm.channels as usize, pcm.samples.len()),
            (12_000, 1, FRAME)
        );
        // the reference file starts at FAAD2's second output frame (its first is empty), which lines up with our second frame
        if k == 0 {
            continue;
        }
        let r = &refs[(k - 1) * FRAME..k * FRAME];
        for (a, &b) in pcm.samples.iter().zip(r) {
            let v = (a * 32768.0).round().clamp(-32768.0, 32767.0);
            let e = (v - b as f32).abs();
            worst = worst.max(e);
            sq += (e * e) as f64;
            n += 1;
        }
    }
    let rms = (sq / n as f64).sqrt();
    assert!(worst <= 1.0, "max difference {worst} LSB");
    assert!(rms <= 0.29, "RMS difference {rms} LSB");
}

/// AAC 24 kHz + SBR: every frame and its SBR data read, 48 kHz out, sound in the SBR band.
#[test]
fn dw_sbr_decodes() {
    let fr = frames(DW);
    assert_eq!(fr.len(), 40);
    let mut d = DrmAacDecoder::new(fr[0].rate, fr[0].sbr, fr[0].mode).unwrap();
    let mut out: Vec<f32> = Vec::new();
    for f in &fr {
        let pcm = d.decode(&f.data, f.crc).unwrap();
        assert_eq!(pcm.rate, 48_000);
        assert_eq!(pcm.samples.len(), 2 * FRAME * pcm.channels as usize);
        assert!(d.last_sbr.ok || out.is_empty(), "SBR data refused");
        out.extend(pcm.samples.iter().step_by(pcm.channels as usize));
    }
    // energy above the core band (12 kHz) is SBR's
    let hp: f64 = out
        .windows(2)
        .map(|w| ((w[1] - w[0]) as f64).powi(2))
        .sum::<f64>()
        / out.len() as f64;
    assert!(hp > 1e-6, "no high band: {hp}");
}

/// A frame with a wrong CRC byte is refused, and the decoder goes on with the next one.
#[test]
fn bad_crc_refused() {
    let fr = frames(RNW);
    let mut d = DrmAacDecoder::new(12_000, false, 0).unwrap();
    assert!(d.decode(&fr[0].data, fr[0].crc ^ 0x40).is_err());
    assert!(d.decode(&fr[1].data, fr[1].crc).is_ok());
}

fn lcg(s: &mut u64) -> u64 {
    *s = s
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *s >> 33
}

/// Damaged frames (bit flips, cut, lengthened, random) never panic and give finite samples; through the receiver's sound path too.
#[test]
fn damaged_frames_are_safe() {
    let mut s = 1u64;
    for text in [RNW, DW] {
        let fr = frames(text);
        let mut d = DrmAacDecoder::new(fr[0].rate, fr[0].sbr, fr[0].mode).unwrap();
        let mut snd = DrmSound::new();
        for round in 0..150 {
            for f in &fr {
                let mut b = f.data.clone();
                let mut crc = f.crc;
                match lcg(&mut s) % 6 {
                    0 => {
                        let n = 1 + lcg(&mut s) % 8;
                        for _ in 0..n {
                            let p = (lcg(&mut s) as usize) % (8 * b.len());
                            b[p / 8] ^= 0x80 >> (p % 8);
                        }
                    }
                    1 => b.truncate((lcg(&mut s) as usize) % (b.len() + 1)),
                    2 => b.extend((0..lcg(&mut s) % 64).map(|_| lcg(&mut s) as u8)),
                    3 => {
                        for v in b.iter_mut() {
                            *v = lcg(&mut s) as u8;
                        }
                        crc = lcg(&mut s) as u8;
                    }
                    4 => {
                        // flips past the protected part only: the CRC still passes, the spectrum and SBR data are hit
                        let half = b.len() / 2;
                        for _ in 0..4 {
                            let p = half + (lcg(&mut s) as usize) % (b.len() - half).max(1);
                            if p < b.len() {
                                b[p] ^= 1 << (lcg(&mut s) % 8);
                            }
                        }
                    }
                    _ => {}
                }
                if let Ok(p) = d.decode(&b, crc) {
                    assert!(p.samples.iter().all(|v| v.is_finite()), "round {round}");
                }
                snd.frame(f.rate, f.sbr, f.mode, &b, crc);
                if lcg(&mut s).is_multiple_of(50) {
                    snd.lost(1 + (lcg(&mut s) % 10) as usize);
                }
            }
            assert!(snd.take().iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        }
    }
}

/// Bad and lost frames keep the sound's timing: every frame gives its length of sound, good or not.
#[test]
fn concealment_keeps_time() {
    let fr = frames(RNW);
    let mut snd = DrmSound::new();
    for (k, f) in fr.iter().enumerate() {
        let crc = if k % 3 == 1 { f.crc ^ 1 } else { f.crc };
        snd.frame(f.rate, f.sbr, f.mode, &f.data, crc);
    }
    snd.lost(4);
    let got = snd.take().len() / 2;
    // 20 frames of 80 ms at 48 kHz, less the resampler's delay
    let want = 20 * 3840;
    assert!(
        got <= want && got + 200 >= want,
        "{got} samples, want about {want}"
    );
    assert_eq!(snd.stats.frames_lost, 4);
    assert!(snd.stats.frames_bad >= 5);
}
