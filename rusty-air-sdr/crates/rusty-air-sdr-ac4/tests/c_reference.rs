// SPDX-License-Identifier: Apache-2.0
//! The decoder's output on the streams in tests/data against hashes of libac4dec's output (tools/c_pcm.c, built
//! with -ffp-contract=off, glibc), so a change that moves one bit fails without the C at hand. The hash is FNV-1a
//! 64 over c_pcm's output format. Only checked on Linux x86_64 with glibc, where the C was run: other C libraries
//! round sin / cos / pow / exp differently in the last bit.
//!
//! Streams: androidx_* from androidx/media (Apache-2.0) test data ts_sample_ac4.ts, a 7.0 stream with two
//! presentations; shaka_* the first 150 frames of shaka-project/shaka-packager (BSD-3-Clause) test data
//! ac4-sample/ac4.mp4, stereo; libac4dec_* synthetic streams of libac4dec's tests (A-JOC, objects, bitstream
//! version 0 with associated audio, version 1 presentation config 7); *_damaged_* the same with bit errors, cut and
//! lost frames (tools mutation, seeds 5 and 7).

use rusty_air_sdr_ac4::decoder::{Config, Decoder, Frame, LAYOUT_2_0, Status};

fn put(b: &mut Vec<u8>, f: &Frame) {
    let st = match f.status {
        Status::Ok => 0i32,
        Status::Concealed => 1,
        Status::Bad => 2,
    };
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
        r[..s.len().min(31)].copy_from_slice(&s.as_bytes()[..s.len().min(31)]);
    }
    b.extend_from_slice(&r);
    for c in 0..f.n_channels {
        for v in &f.pcm[c][..f.n_samples] {
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
}

pub fn decode_units(units: &[u8], cfg: &Config) -> Vec<u8> {
    let mut d = Decoder::new(cfg).unwrap();
    let mut fr = Frame::default();
    let mut out = Vec::new();
    let mut p = 0;
    while p + 4 <= units.len() {
        let l = u32::from_le_bytes(units[p..p + 4].try_into().unwrap()) as usize;
        p += 4;
        let u = if l != 0 { Some(&units[p..p + l]) } else { None };
        p += l;
        if d.decode_frame(u, &mut fr) {
            put(&mut out, &fr);
        }
    }
    while d.flush(&mut fr) {
        put(&mut out, &fr);
    }
    out
}

fn fnv(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &x in b {
        h ^= x as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn config(i: usize) -> Config {
    match i {
        0 => Config::default(),
        // the TV player's
        _ => Config {
            layout: LAYOUT_2_0,
            loudness: true,
            target_level: -24.0,
            lookahead: 12,
            ..Default::default()
        },
    }
}

const PINNED: &[(&str, usize, u64, usize)] = &[
    ("androidx_damaged_s5.units", 0, 0x5c58ae9dca0c0bde, 615760),
    ("androidx_damaged_s5.units", 1, 0xe35d954af67d5f20, 615760),
    (
        "androidx_ts_sample_ac4.units",
        0,
        0x7e73220257ed1726,
        584972,
    ),
    (
        "androidx_ts_sample_ac4.units",
        1,
        0x07f11e7f4b0c0e65,
        584972,
    ),
    (
        "libac4dec_ajoc_full_aspx.units",
        0,
        0xd565d9d668b0dd7c,
        3693360,
    ),
    (
        "libac4dec_ajoc_full_aspx.units",
        1,
        0x25c2861e0b6fefff,
        1233296,
    ),
    ("libac4dec_objs_isf.units", 0, 0x34e7c084a180cdaf, 3693360),
    ("libac4dec_objs_isf.units", 1, 0x32bb08ce422ea822, 1233296),
    ("libac4dec_v0_assoc.units", 0, 0xb9abf7c05d7d4a02, 1233296),
    ("libac4dec_v0_assoc.units", 1, 0xff939b41f2af8702, 1233296),
    ("libac4dec_v1_cfg7.units", 0, 0xbb9b59b212d09e8f, 1233296),
    ("libac4dec_v1_cfg7.units", 1, 0xe44a08bc5ef0d75a, 1233296),
    ("shaka_ac4_head150.units", 0, 0x4390a932f058470e, 3854040),
    ("shaka_ac4_head150.units", 1, 0x1ad2da17678cef7b, 3854040),
    (
        "shaka_head150_damaged_s7.units",
        0,
        0x32d575d84c693935,
        3905440,
    ),
    (
        "shaka_head150_damaged_s7.units",
        1,
        0x4739c80fb1004b4a,
        3905440,
    ),
];

fn data(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn every_stream_decodes_with_the_c_length() {
    for &(name, ci, _, len) in PINNED {
        let out = decode_units(&data(name), &config(ci));
        assert_eq!(out.len(), len, "{name} config {ci}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
#[test]
fn output_equals_libac4dec_bit_for_bit() {
    for &(name, ci, hash, _) in PINNED {
        let out = decode_units(&data(name), &config(ci));
        assert_eq!(
            fnv(&out),
            hash,
            "{name} config {ci}: differs from libac4dec"
        );
    }
}

#[test]
fn damaged_frames_are_concealed_with_their_reasons() {
    let mut d = Decoder::new(&Config::default()).unwrap();
    let units = data("shaka_head150_damaged_s7.units");
    let mut fr = Frame::default();
    let (mut ok, mut conc) = (0, 0);
    let mut p = 0;
    let mut note = |f: &Frame| match f.status {
        Status::Ok => ok += 1,
        _ => {
            assert!(f.reason.is_some());
            conc += 1;
        }
    };
    while p + 4 <= units.len() {
        let l = u32::from_le_bytes(units[p..p + 4].try_into().unwrap()) as usize;
        p += 4;
        if d.decode_frame((l != 0).then(|| &units[p..p + l]), &mut fr) {
            note(&fr);
        }
        p += l;
    }
    while d.flush(&mut fr) {
        note(&fr);
    }
    assert_eq!((ok, conc), (133, 19));
}
