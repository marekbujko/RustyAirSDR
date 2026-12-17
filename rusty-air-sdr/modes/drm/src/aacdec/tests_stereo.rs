// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Stereo (SDC audio mode 2) known answers. No DRM stereo recording is at hand (the Dream project's samples and the sigidwiki recordings
//! are all mono or parametric stereo), so the frames are made from fdk-aac 2.0.3 AAC-LC stereo (an outside tool, see the codecs repo's
//! tools/drm-aac-compare/stereo.sh) by `lc2drm`, and checked against FAAD2 2.11.2 (DRM build, float, with the short-window de-interleave
//! fix) decoding the same DRM frames. The excerpts have long and short windows, M/S (mask and all bands), intensity stereo, TNS and VCB11.

use super::er::lc2drm::{DrmFrame, lc_to_drm, read_units};
use super::*;

const LC12: &[u8] = include_bytes!("../../tests/data/stereo_lc12.au");
const LC24: &[u8] = include_bytes!("../../tests/data/stereo_lc24.au");
const LC48: &[u8] = include_bytes!("../../tests/data/stereo_lc48.au");
const REF12: &[u8] = include_bytes!("../../tests/data/stereo_lc12.faad.i16");
const REF24: &[u8] = include_bytes!("../../tests/data/stereo_lc24.faad.i16");
const REF48: &[u8] = include_bytes!("../../tests/data/stereo_lc48.faad.i16");
const HE24: &[u8] = include_bytes!("../../tests/data/stereo_he24.au");

fn drm_frames(lc: &[u8], rate: u32) -> Vec<(Vec<u8>, u8)> {
    read_units(lc)
        .into_iter()
        .map(|u| {
            let f = lc_to_drm(u, rate).expect("block written as a DRM frame");
            (f.frame, f.crc)
        })
        .collect()
}

/// DRM stereo + SBR frames of HE-AAC access units. The SBR CRC covers the bits the decoder parses; the length is found with our own
/// SBR reader (the one under test: the outside references then check the CRC too).
fn drm_sbr_frames(he: &[u8], rate: u32) -> Vec<(Vec<u8>, u8)> {
    let mut d = DrmAacDecoder::new(rate, true, 2).unwrap();
    read_units(he)
        .into_iter()
        .map(|u| {
            let f = lc_to_drm(u, rate).expect("block written as a DRM frame");
            let (from, to) = f.sbr.expect("SBR data");
            (0..=(to - from).min(32))
                .map(|cut| f.with_sbr(u, to - from - cut))
                .find(|t| d.transcode(t, f.crc).is_ok() && d.last_sbr.ok)
                .map(|t| (t, f.crc))
                .expect("SBR length found")
        })
        .collect()
}

fn check(lc: &[u8], reference: &[u8], rate: u32, frames: usize) {
    let fr = drm_frames(lc, rate);
    assert_eq!(fr.len(), frames);
    let refs: Vec<i16> = reference
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    assert_eq!(refs.len(), (frames - 1) * 2 * FRAME);
    let mut d = DrmAacDecoder::new(rate, false, 2).unwrap();
    let (mut worst, mut sq, mut n) = (0f32, 0f64, 0usize);
    for (k, (f, crc)) in fr.iter().enumerate() {
        let pcm = d.decode(f, *crc).unwrap();
        assert_eq!(
            (pcm.rate, pcm.channels, pcm.samples.len()),
            (rate, 2, 2 * FRAME)
        );
        // FAAD2's first output frame is empty; the reference starts at its second, which lines up with our second
        if k == 0 {
            continue;
        }
        let r = &refs[(k - 1) * 2 * FRAME..k * 2 * FRAME];
        for (a, &b) in pcm.samples.iter().zip(r) {
            let v = (a * 32768.0).round().clamp(-32768.0, 32767.0);
            let e = (v - b as f32).abs();
            worst = worst.max(e);
            sq += (e * e) as f64;
            n += 1;
        }
    }
    let rms = (sq / n as f64).sqrt();
    assert!(worst <= 1.0, "{rate} Hz: max difference {worst} LSB");
    assert!(rms <= 0.29, "{rate} Hz: RMS difference {rms} LSB");
}

#[test]
fn stereo_12k_matches_reference() {
    check(LC12, REF12, 12_000, 12);
}

#[test]
fn stereo_24k_matches_reference() {
    check(LC24, REF24, 24_000, 24);
}

#[test]
fn stereo_48k_matches_reference() {
    check(LC48, REF48, 48_000, 14);
}

/// Stereo AAC 24 kHz + SBR (fdk-aac HE-AAC with coupled and independent SBR channel pairs): every frame decodes with good SBR data to
/// 48 kHz stereo. Against FAAD2 (codecs repo stereo.sh) the SBR parameters are the same and the low band is within 0.3 LSB.
#[test]
fn stereo_sbr_decodes() {
    let fr = drm_sbr_frames(HE24, 24_000);
    assert_eq!(fr.len(), 24);
    let mut d = DrmAacDecoder::new(24_000, true, 2).unwrap();
    for (f, crc) in &fr {
        let pcm = d.decode(f, *crc).unwrap();
        assert!(d.last_sbr.ok && !d.last_sbr.drm_ps);
        assert_eq!(
            (pcm.rate, pcm.channels, pcm.samples.len()),
            (48_000, 2, 4 * FRAME)
        );
        assert!(pcm.samples.iter().all(|v| v.is_finite()));
    }
}

/// Damaged stereo frames, with the CRC made to fit so that the damage reaches the side information and spectrum: no panic, finite sound.
#[test]
fn damaged_stereo_frames_are_safe() {
    let mut s = 0x2545_F491_4F6C_DD1Du64;
    let mut rnd = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    for (lc, rate) in [(LC12, 12_000), (LC24, 24_000), (LC48, 48_000)] {
        let fr = drm_frames(lc, rate);
        let mut d = DrmAacDecoder::new(rate, false, 2).unwrap();
        for _round in 0..20 {
            for (f, crc) in &fr {
                let mut b = f.clone();
                match rnd() % 4 {
                    0 => {
                        for _ in 0..1 + rnd() % 6 {
                            let p = (rnd() as usize) % (8 * b.len());
                            b[p / 8] ^= 0x80 >> (p % 8);
                        }
                    }
                    1 => b.truncate((rnd() as usize) % (b.len() + 1)),
                    2 => {
                        for x in b.iter_mut().take(1 + (rnd() as usize) % 12) {
                            *x = rnd() as u8;
                        }
                    }
                    _ => {}
                }
                let mut out = d.decode(&b, *crc);
                if matches!(out, Err(FrameError::Crc)) {
                    for c in 0..=255u8 {
                        out = d.decode(&b, c);
                        if !matches!(out, Err(FrameError::Crc)) {
                            break;
                        }
                    }
                }
                if let Ok(p) = out {
                    assert!(p.samples.iter().all(|v| v.is_finite()));
                }
            }
        }
    }
}

/// Writes the DRM stereo frames of `fdk_enc_lc` access units (`DRM_LC_IN`, rate `DRM_LC_RATE`) as `drm_frames` lines to `DRM_LC_OUT`, for
/// the outside references (codecs repo tools/drm-aac-compare/stereo.sh).
#[test]
#[ignore]
fn write_stereo_frames() {
    let d = std::fs::read(std::env::var("DRM_LC_IN").unwrap()).unwrap();
    let rate: u32 = std::env::var("DRM_LC_RATE").unwrap().parse().unwrap();
    let mut out = String::new();
    let mut skips = std::collections::BTreeMap::new();
    for u in read_units(&d) {
        match lc_to_drm(u, rate) {
            Ok(DrmFrame { frame: f, crc, .. }) => {
                let hex: String = f.iter().map(|x| format!("{x:02x}")).collect();
                out += &format!("A 0 0 2 {rate} {crc:02x} {hex}\n");
            }
            Err(e) => *skips.entry(format!("{e:?}")).or_insert(0) += 1,
        }
    }
    eprintln!("blocks not written: {skips:?}");
    std::fs::write(std::env::var("DRM_LC_OUT").unwrap(), out).unwrap();
}

/// Writes the DRM stereo + SBR frames of HE-AAC access units (`DRM_HE_IN`, core rate `DRM_HE_RATE`) to `DRM_HE_OUT`.
#[test]
#[ignore]
fn write_stereo_sbr_frames() {
    let d = std::fs::read(std::env::var("DRM_HE_IN").unwrap()).unwrap();
    let rate: u32 = std::env::var("DRM_HE_RATE").unwrap().parse().unwrap();
    let mut out = String::new();
    for (f, crc) in drm_sbr_frames(&d, rate) {
        let hex: String = f.iter().map(|x| format!("{x:02x}")).collect();
        out += &format!("A 0 1 2 {rate} {crc:02x} {hex}\n");
    }
    std::fs::write(std::env::var("DRM_HE_OUT").unwrap(), out).unwrap();
}
