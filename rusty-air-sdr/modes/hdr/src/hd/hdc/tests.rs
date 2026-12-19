// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Known answers against FAAD2 2.11.2 with nrsc5's HDC patch (float build, 16-bit output), and damaged packets.
//!
//! `kut_hd1`: the first six HD1 packets of nrsc5's sample recording (`support/sample.xz`, KUT, stereo + SBR, block type 2).
//! `mono_lc` and `mono_sbr`: mono packets made with `examples/hdc_pack` from AAC-LC (22.05 kHz) and HE-AAC (fdk-aac's encoder) streams of the
//! same programme; FAAD2-HDC decodes them to the same samples as stock FAAD2 decodes the streams they were made from. The reference files
//! hold FAAD2-HDC's output for packets 3 to 5 (`mono_sbr`: 2 to 4); FAAD2 gives nothing for the first packet, so its output frame k is
//! our packet k.

use super::*;

const KUT: &[u8] = include_bytes!("../../../tests/data/kut_hd1.hdc");
const KUT_REF: &[u8] = include_bytes!("../../../tests/data/kut_hd1.faad.i16");
const MONO_LC: &[u8] = include_bytes!("../../../tests/data/mono_lc.hdc");
const MONO_LC_REF: &[u8] = include_bytes!("../../../tests/data/mono_lc.faad.i16");
const MONO_SBR: &[u8] = include_bytes!("../../../tests/data/mono_sbr.hdc");
const MONO_SBR_REF: &[u8] = include_bytes!("../../../tests/data/mono_sbr.faad.i16");

/// Packets of an `nrsc5 --dump-hdc` file.
fn packets(d: &[u8]) -> Vec<Vec<u8>> {
    let mut v = Vec::new();
    let mut i = 0;
    while i + 7 <= d.len() {
        let len =
            ((d[i + 3] & 3) as usize) << 11 | (d[i + 4] as usize) << 3 | (d[i + 5] as usize) >> 5;
        v.push(d[i + 7..i + len].to_vec());
        i += len;
    }
    v
}

/// Decodes `pk` and compares packets `first..` with the reference: (max, RMS) difference in LSB on 16 bits.
fn against(pk: &[Vec<u8>], refs: &[u8], first: usize, mono_type: Option<u32>) -> (f32, f64) {
    let refs: Vec<i16> = refs
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    let mut d = HdcDecoder::new();
    let (mut worst, mut sq, mut n) = (0f32, 0f64, 0usize);
    for (k, p) in pk.iter().enumerate() {
        let mut p = p.clone();
        if let Some(t) = mono_type {
            p[0] = (p[0] & 0x1F) | (t << 5) as u8;
        }
        let s = d.decode(&p).expect("decodes");
        assert_eq!(s.len(), 2 * FRAME_OUT);
        if k < first {
            continue;
        }
        let r = &refs[(k - first) * 2 * FRAME_OUT..(k - first + 1) * 2 * FRAME_OUT];
        for (a, &b) in s.iter().zip(r) {
            let v = (a * 32768.0).round_ties_even().clamp(-32768.0, 32767.0);
            let e = (v - b as f32).abs();
            worst = worst.max(e);
            sq += (e * e) as f64;
            n += 1;
        }
    }
    assert_eq!(n, refs.len());
    (worst, (sq / n as f64).sqrt())
}

/// Real stereo packets with SBR: within 1 LSB of FAAD2-HDC (packets where FAAD2's and FFmpeg's SBR agree; see the PR for the rest).
#[test]
fn kut_stereo_sbr_matches_faad_hdc() {
    let pk = packets(KUT);
    assert_eq!(pk.len(), 6);
    assert!(pk.iter().all(|p| p[0] >> 5 == 2));
    let (worst, rms) = against(&pk, KUT_REF, 3, None);
    assert!(worst <= 1.0 && rms <= 0.29, "max {worst} RMS {rms}");
    // block type 7 is also a stereo layer
    let (worst, _) = against(&pk, KUT_REF, 3, Some(7));
    assert!(worst <= 1.0);
}

/// Mono core (single channel element, upsampled to 44.1 kHz without SBR data as FAAD2-HDC does), every mono block type.
#[test]
fn mono_core_matches_faad_hdc() {
    let pk = packets(MONO_LC);
    for t in [0, 1, 5, 6] {
        let (worst, rms) = against(&pk, MONO_LC_REF, 3, Some(t));
        assert!(
            worst <= 1.0 && rms <= 0.29,
            "type {t}: max {worst} RMS {rms}"
        );
    }
}

/// Mono with SBR: the extra HDC bit of the SBR single channel element.
#[test]
fn mono_sbr_matches_faad_hdc() {
    let pk = packets(MONO_SBR);
    let (worst, rms) = against(&pk, MONO_SBR_REF, 2, None);
    assert!(worst <= 1.0 && rms <= 0.29, "max {worst} RMS {rms}");
}

/// The repacker and the decoder's transcoder are each other's reverse on real packets.
#[test]
fn transcode_and_repack_round_trip() {
    for p in packets(KUT) {
        let f = syntax::parse(&p).unwrap();
        let (raw, sbr) = syntax::write_raw(&f, &p, true);
        assert!(sbr);
        let back = repack::hdc_from_raw(&raw, 0).unwrap();
        // the same packet, followed by the padding of the MPEG fill element
        assert_eq!(&back[..p.len()], &p[..]);
        assert!(back[p.len()..].iter().all(|&b| b == 0));
    }
}

/// Damaged packets: bit flips, cuts, random bytes, empty. Nothing panics, the output stays finite and within [`MAX_PEAK`] (louder packets
/// are refused as [`FrameError::Loud`]), and good packets decode again afterwards.
#[test]
fn damaged_packets() {
    let pk = packets(KUT);
    let mut d = HdcDecoder::new();
    let mut seed = 0x2545F491u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let check = |s: &[f32]| assert!(s.iter().all(|v| v.is_finite() && v.abs() <= MAX_PEAK));
    let mut loud = 0;
    for round in 0..2000 {
        let mut p = pk[round % pk.len()].clone();
        match round % 4 {
            0 => {
                for _ in 0..1 + rnd() % 8 {
                    let b = rnd() as usize % (p.len() * 8);
                    p[b / 8] ^= 0x80 >> (b % 8);
                }
            }
            1 => p.truncate(rnd() as usize % p.len()),
            2 => p.iter_mut().for_each(|b| *b = rnd() as u8),
            _ => p.clear(),
        }
        match d.decode(&p) {
            Ok(s) => check(s),
            Err(FrameError::Loud) => loud += 1,
            Err(_) => {}
        }
        // a good packet right after
        if let Ok(s) = d.decode(&pk[(round + 1) % pk.len()]) {
            check(s);
        }
    }
    // clean sound again
    for p in &pk {
        check(d.decode(p).expect("good packet after damage"));
    }
    assert!(d.sbr);
    assert!(
        loud > 0,
        "some damaged packets decode far over full scale and are refused"
    );
}

/// What FAAD2-HDC refuses is refused: reserved bit, ms_mask_present 3, max_sfb past the bands.
#[test]
fn refused_headers() {
    let p = packets(KUT)[0].clone();
    let mut q = p.clone();
    q[0] |= 0x10; // ics_reserved_bit
    assert_eq!(syntax::parse(&q).unwrap_err(), FrameError::Reserved);
    // long window, max_sfb 63 > 47
    let mut q = p.clone();
    q[0] = (q[0] & 0xF0) | 0x01; // shape 0, window sequence 0 ... (first max_sfb bit)
    q[1] = 0xFF;
    assert!(syntax::parse(&q).is_err());
}

/// The SBR data of the bits `from..to` of `p`, as bytes.
fn sbr_bits(p: &[u8], from: usize, to: usize) -> bits::BitOut {
    let mut o = bits::BitOut::default();
    o.bits_from(&bits::BitIn::new(p), from, to);
    o
}

/// HDC parametric stereo is noticed: the SBR data of real-syntax mono packets walk (DRM's SBR reader, 16 slots) without it; the same packet
/// with a parametric stereo extension added (no stereo positions, no ambience) says so and still plays, in mono.
#[test]
fn parametric_stereo_is_noticed() {
    use rusty_air_sdr_mode_drm::aacdec::hdc_sbr::HdcSbr;
    let pk = packets(MONO_SBR);
    let mut d = HdcDecoder::new();
    let mut w = HdcSbr::new(false);
    let mut walked = 0;
    for p in &pk {
        d.decode(p).expect("decodes");
        assert!(d.sbr && !d.ps_seen);
        let (a, b) = syntax::parse(p).unwrap().sbr.unwrap();
        let o = sbr_bits(p, a, b);
        if w.read(&o.b, o.n) == Some(false) {
            walked += 1;
        }
    }
    assert_eq!(walked, pk.len(), "every packet's SBR data walk");

    let k = 3;
    let mut d = HdcDecoder::new();
    let mut w = HdcSbr::new(false);
    for p in &pk[..k] {
        d.decode(p).unwrap();
        let (a, b) = syntax::parse(p).unwrap().sbr.unwrap();
        let o = sbr_bits(p, a, b);
        w.read(&o.b, o.n).unwrap();
    }
    let p = &pk[k];
    let (a, b) = syntax::parse(p).unwrap().sbr.unwrap();
    let o = sbr_bits(p, a, b);
    assert_eq!(w.read(&o.b, o.n), Some(false));
    // bs_extended_data is the last bit read: set it, then 1 byte of extension: id 0 (DRM PS), sa 0, pan 0, fill
    let mut q = bits::BitOut::default();
    q.bits_from(&bits::BitIn::new(p), 0, a + w.used - 1);
    q.put(1, 1);
    q.put(1, 4);
    q.put(0, 2);
    q.put(0, 2);
    q.put(0, 4);
    let n = q.n;
    q.put(0, (8 - n % 8) as u32 % 8);
    let s = d.decode(&q.b).expect("plays").to_vec();
    assert!(d.ps_seen, "parametric stereo noticed");
    assert!(s.chunks_exact(2).all(|f| f[0] == f[1]), "played in mono");
    // the next packet has none
    d.decode(&pk[k + 1]).unwrap();
    assert!(!d.ps_seen);
}

/// SBR data longer than an MPEG fill element holds (269 bytes; FAAD2-HDC plays them): the packet plays its core alone, upsampled, and the
/// next packets have SBR again.
#[test]
fn long_sbr_data_play_the_core() {
    let pk = packets(KUT);
    let mut d = HdcDecoder::new();
    for p in &pk[..3] {
        d.decode(p).unwrap();
    }
    let mut p = pk[3].clone();
    p.extend(std::iter::repeat_n(0u8, 300));
    let s = d.decode(&p).expect("plays");
    assert_eq!(s.len(), 2 * FRAME_OUT);
    assert!(!d.sbr);
    let s = d.decode(&pk[4]).unwrap();
    assert_eq!(s.len(), 2 * FRAME_OUT);
    assert!(d.sbr);
}
