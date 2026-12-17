// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! AAC in the TV player: ADTS and LATM/LOAS, AAC-LC, HE-AAC and HE-AAC v2, mono to 5.1, through `AudioDecoder` and
//! through the whole front end (PAT, PMT, PES), with lost TS packets.
//!
//! The streams in `tests/data` were made for these tests (see `tests/data/README.md`); each `.rms` file holds the
//! block RMS of FFmpeg 6.1.1's decode of the same stream, after the player's down-mix to stereo.

use rusty_air_sdr_core::{ModeId, RxOutput};
use rusty_air_sdr_mode_tvcore::TsSink;
use rusty_air_sdr_mode_tvcore::TvFrontEnd;
use rusty_air_sdr_mode_tvcore::audio::{AudioCodec, AudioDecoder, OUT_RATE};
use rusty_air_sdr_mode_tvcore::ts::{
    TS_PACKET, finish_section, make_pes, pes_packets, section_packets,
};

const HE_V1_MONO: &[u8] = include_bytes!("data/he_v1_mono_48k.adts");
const HE_V1_STEREO: &[u8] = include_bytes!("data/he_v1_stereo_48k.loas");
const HE_V2: &[u8] = include_bytes!("data/he_v2_48k.adts");
const LC_51: &[u8] = include_bytes!("data/lc_5ch1_48k.loas");

/// (name, stream, FFmpeg's block RMS, transport frames).
type Vector = (&'static str, &'static [u8], Vec<[f64; 2]>, usize);

fn vectors() -> Vec<Vector> {
    let rms = |t: &str| -> Vec<[f64; 2]> {
        t.lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                let v: Vec<f64> = l.split_whitespace().map(|x| x.parse().unwrap()).collect();
                [v[0], v[1]]
            })
            .collect()
    };
    vec![
        (
            "he_v1_mono_48k.adts",
            HE_V1_MONO,
            rms(include_str!("data/he_v1_mono_48k.adts.rms")),
            31,
        ),
        (
            "he_v1_stereo_48k.loas",
            HE_V1_STEREO,
            rms(include_str!("data/he_v1_stereo_48k.loas.rms")),
            31,
        ),
        (
            "he_v2_48k.adts",
            HE_V2,
            rms(include_str!("data/he_v2_48k.adts.rms")),
            32,
        ),
        (
            "lc_5ch1_48k.loas",
            LC_51,
            rms(include_str!("data/lc_5ch1_48k.loas.rms")),
            31,
        ),
    ]
}

/// Transport frames of an ADTS or LOAS stream.
fn frames(d: &[u8]) -> Vec<&[u8]> {
    let mut v = Vec::new();
    let mut p = 0;
    while p + 7 <= d.len() {
        let len = if d[p] == 0x56 {
            3 + ((((d[p + 1] & 0x1F) as usize) << 8) | d[p + 2] as usize)
        } else {
            (((d[p + 3] & 3) as usize) << 11)
                | ((d[p + 4] as usize) << 3)
                | (d[p + 5] >> 5) as usize
        };
        v.push(&d[p..p + len]);
        p += len;
    }
    v
}

/// Decode a whole stream in pieces of `chunk` bytes.
fn decode(codec_name: &str, data: &[u8], chunk: usize) -> (AudioDecoder, Vec<f32>) {
    let mut d = AudioDecoder::new(AudioCodec::from_codec_name(codec_name));
    let mut pcm = Vec::new();
    for c in data.chunks(chunk) {
        d.push(c, None);
        pcm.extend(d.take());
    }
    (d, pcm)
}

fn block_rms(pcm: &[f32]) -> Vec<[f64; 2]> {
    pcm.chunks_exact(4096)
        .map(|b| {
            let mut s = [0.0f64; 2];
            for f in b.chunks_exact(2) {
                s[0] += (f[0] as f64).powi(2);
                s[1] += (f[1] as f64).powi(2);
            }
            [(s[0] / 2048.0).sqrt(), (s[1] / 2048.0).sqrt()]
        })
        .collect()
}

#[test]
fn every_vector_decodes_like_ffmpeg() {
    for (name, data, want, n_frames) in vectors() {
        assert_eq!(frames(data).len(), n_frames, "{name}");
        // the PMT name must not matter: the transport is read from the bytes
        for codec in ["AAC", "HE-AAC"] {
            let (d, pcm) = decode(codec, data, 1000);
            assert_eq!(d.codec(), AudioCodec::Aac);
            assert_eq!(d.errors, 0, "{name}");
            // the last frame waits for the header after it; it is never decoded out of lock at the end of the data
            assert!(
                d.frames as usize >= n_frames - 1,
                "{name}: {} frames",
                d.frames
            );
            assert_eq!((d.channels(), d.stream_rate), (2, 48_000), "{name}");
            let got = block_rms(&pcm);
            assert!(
                got.len() + 1 >= want.len(),
                "{name}: {} blocks of {}",
                got.len(),
                want.len()
            );
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                for c in 0..2 {
                    // FFmpeg and rusty_aac differ by at most 1 LSB per sample here; 1e-4 of full scale is far above that
                    assert!(
                        (g[c] - w[c]).abs() < 1e-4,
                        "{name} block {i} ch {c}: {} vs FFmpeg {}",
                        g[c],
                        w[c]
                    );
                }
            }
        }
    }
}

#[test]
fn piece_size_does_not_matter() {
    for (name, data, _, _) in vectors() {
        let (_, a) = decode("AAC", data, 1);
        let (_, b) = decode("AAC", data, 188);
        let (_, c) = decode("AAC", data, data.len());
        assert_eq!(a, b, "{name}");
        assert_eq!(a, c, "{name}");
    }
}

/// ADTS frames that carry two raw data blocks (`number_of_raw_data_blocks_in_frame` = 1, no CRC) play both blocks,
/// the same sound as the stream with one block per frame.
#[test]
fn adts_frames_with_two_raw_blocks_play_both() {
    for (name, data) in [("he_v1_mono", HE_V1_MONO), ("he_v2", HE_V2)] {
        let f = frames(data);
        let n = f.len() / 2 * 2;
        let single: Vec<u8> = f[..n].concat();
        let mut double = Vec::new();
        for p in f[..n].chunks_exact(2) {
            assert_eq!(p[0][1] & 1, 1, "{name}: test needs frames without CRC");
            let len = 7 + (p[0].len() - 7) + (p[1].len() - 7);
            let mut h = p[0][..7].to_vec();
            h[3] = (h[3] & !3) | (len >> 11) as u8;
            h[4] = (len >> 3) as u8;
            h[5] = (h[5] & 0x1F) | ((len & 7) as u8) << 5;
            h[6] = (h[6] & !3) | 1;
            double.extend_from_slice(&h);
            double.extend_from_slice(&p[0][7..]);
            double.extend_from_slice(&p[1][7..]);
        }
        let (a, pa) = decode("AAC", &single, 188);
        let (b, pb) = decode("AAC", &double, 188);
        assert_eq!(b.errors, 0, "{name}");
        assert_eq!(a.frames, b.frames * 2, "{name}: frames");
        assert_eq!(pa.len(), pb.len(), "{name}: samples");
        let max = pa.iter().zip(&pb).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max);
        assert!(max < 1.0 / 32768.0, "{name}: max difference {max}");
    }
}

#[test]
fn a_false_sync_in_junk_is_never_decoded() {
    // random junk with ADTS and LOAS sync patterns (and plausible lengths) at random places, before a real stream
    let mut x = 0x9E37_79B9u32;
    let mut junk = Vec::new();
    for _ in 0..40_000 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        match x % 97 {
            0 => {
                junk.extend_from_slice(&[0xFF, 0xF1, 0x50, 0x80, (x >> 8) as u8 & 0x3F, 0x1F, 0xFC])
            }
            1 => junk.extend_from_slice(&[0x56, 0xE0, (x >> 8) as u8]),
            _ => junk.push((x >> 16) as u8),
        }
    }
    for (name, data, _, n_frames) in vectors() {
        let mut s = junk.clone();
        s.extend_from_slice(data);
        let (d, pcm) = decode("AAC", &s, 500);
        let (_, clean) = decode("AAC", data, 500);
        // a junk header that happens to be followed by another may reach the decoder, which refuses it
        assert!(d.errors < 10, "{name}: {} errors", d.errors);
        assert!(
            d.frames as usize >= n_frames - 1,
            "{name}: {} frames",
            d.frames
        );
        let first_diff = pcm.iter().zip(&clean).position(|(a, b)| a != b);
        assert!(
            pcm.len() == clean.len() && first_diff.is_none(),
            "{name}: junk was played: {} vs {} samples, first difference at {first_diff:?}",
            pcm.len(),
            clean.len()
        );
    }
}

#[test]
fn a_loss_restarts_the_decoder_and_play_goes_on() {
    let data = HE_V1_STEREO;
    let f = frames(data);
    let mut d = AudioDecoder::new(AudioCodec::Aac);
    for (i, fr) in f.iter().enumerate() {
        if i == 10 {
            // half a frame, then the loss
            d.push(&fr[..fr.len() / 2], None);
            d.loss();
            continue;
        }
        d.push(fr, None);
    }
    assert_eq!(d.errors, 0);
    // frame 10 is gone; frame 9 waited for a header after it and is lost with the partial data too
    assert!(d.frames as usize >= f.len() - 3, "{}", d.frames);
    assert!(d.take().iter().all(|v| v.is_finite() && v.abs() <= 1.0));
}

#[test]
fn random_and_damaged_input_never_panics() {
    let mut x = 0x1234_5678u32;
    let mut rnd = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    };
    for (_, data, _, _) in vectors() {
        for round in 0..40 {
            let mut s = data.to_vec();
            for _ in 0..(1 + round) {
                let i = rnd() as usize % s.len();
                s[i] ^= 1 << (rnd() % 8);
            }
            if round % 5 == 0 {
                let cut = rnd() as usize % s.len();
                s.truncate(cut);
            }
            let mut d = AudioDecoder::new(AudioCodec::Aac);
            for c in s.chunks(1 + rnd() as usize % 700) {
                d.push(c, None);
                if rnd() % 50 == 0 {
                    d.loss();
                }
                // the resampler may ring a little past full scale on a damaged rate change
                assert!(d.take().iter().all(|v| v.is_finite() && v.abs() <= 2.0));
            }
        }
    }
}

// ---- the whole front end: PAT, PMT and PES packets ----

const PMT_PID: u16 = 0x100;
const AUDIO_PID: u16 = 0x101;

/// A multiplex with one service whose audio is `es` (one transport frame per PES); `stream_type` 0x0F or 0x11.
/// `drop(i)` drops the i-th audio TS packet.
fn multiplex(
    es: &[u8],
    stream_type: u8,
    drop: impl Fn(usize) -> bool,
) -> (Vec<[u8; TS_PACKET]>, usize) {
    let mut out = Vec::new();
    let (mut cc_pat, mut cc_pmt, mut cc_a) = (0u8, 0u8, 0u8);
    let pat = finish_section(vec![
        0x00,
        0xB0,
        0,
        0x00,
        0x01,
        0xC1,
        0,
        0,
        0x00,
        0x01,
        0xE0 | (PMT_PID >> 8) as u8,
        PMT_PID as u8,
    ]);
    let mut pmt = vec![
        0x02,
        0xB0,
        0,
        0x00,
        0x01,
        0xC1,
        0,
        0,
        0xE0 | (AUDIO_PID >> 8) as u8,
        AUDIO_PID as u8,
        0xF0,
        0,
    ];
    pmt.extend_from_slice(&[
        stream_type,
        0xE0 | (AUDIO_PID >> 8) as u8,
        AUDIO_PID as u8,
        0xF0,
        0,
    ]);
    let pmt = finish_section(pmt);
    let mut n_audio = 0;
    let mut damaged = std::collections::BTreeSet::new();
    for (k, fr) in frames(es).iter().enumerate() {
        if k % 8 == 0 {
            section_packets(0, &pat, &mut cc_pat, &mut out);
            section_packets(PMT_PID, &pmt, &mut cc_pmt, &mut out);
        }
        let pes = make_pes(0xC0, Some(k as f64 * 2048.0 / 48_000.0), fr, false);
        let mut pk = Vec::new();
        pes_packets(AUDIO_PID, &pes, &mut cc_a, None, &mut pk);
        for p in pk {
            if drop(n_audio) {
                damaged.insert(k);
            } else {
                out.push(p);
            }
            n_audio += 1;
        }
    }
    (out, damaged.len())
}

fn play(packets: &[[u8; TS_PACKET]]) -> (TvFrontEnd, Vec<f32>) {
    let mut fe = TvFrontEnd::new(ModeId("test"));
    let mut pcm = Vec::new();
    // the player is set up when time passes after the PMT (as in the app, where blocks are short): two packets per
    // step, then 2 s more to hand out what is left
    let steps = packets.len().div_ceil(2);
    for k in 0..steps + 200 {
        for p in packets.iter().skip(k * 2).take(2) {
            fe.push_packet(p);
        }
        fe.advance(0.01);
        let mut out = RxOutput::default();
        fe.output(&mut out);
        if let Some(a) = out.audio {
            assert_eq!((a.rate, a.channels), (OUT_RATE, 2));
            pcm.extend(a.samples);
        }
    }
    (fe, pcm)
}

#[test]
fn front_end_plays_latm_he_aac() {
    // (stream, stream type, samples per channel of a frame); HE_V2 is ADTS also under the LATM stream type
    for (es, st, spf) in [
        (HE_V1_STEREO, 0x11, 2048),
        (HE_V2, 0x0F, 2048),
        (LC_51, 0x11, 1024),
        (HE_V2, 0x11, 2048),
    ] {
        let (packets, _) = multiplex(es, st, |_| false);
        let (fe, pcm) = play(&packets);
        let n = frames(es).len();
        assert_eq!(fe.player().counters().0 as usize, n, "every frame decoded");
        assert_eq!(fe.player().counters().1, 0, "no decode error");
        assert_eq!(pcm.len(), 2 * spf * n, "{}", fe.status().text);
        assert!(
            !fe.status().text.contains("no decoder"),
            "{}",
            fe.status().text
        );
        let rms = (pcm.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / pcm.len() as f64).sqrt();
        assert!(rms > 0.01, "{rms}");
    }
}

#[test]
fn lost_ts_packets_drop_their_frames_and_reset_the_decoder() {
    for (es, st) in [(HE_V1_STEREO, 0x11), (HE_V2, 0x0F)] {
        let total = frames(es).len();
        let (clean, _) = multiplex(es, st, |_| false);
        let (_, clean_pcm) = play(&clean);
        // every 9th audio packet lost: the middle or the end of a PES, or the start of one
        let (packets, damaged) = multiplex(es, st, |i| i % 9 == 4);
        assert!(damaged >= 5, "{damaged}");
        let (fe, pcm) = play(&packets);
        let s = fe.status().text;
        assert!(!s.contains("no decoder"), "{s}");
        // no damaged frame reaches the decoder: no decode error, and fewer samples than the clean run
        let frame_out = 2048 * 2;
        assert!(
            pcm.len() + damaged * frame_out <= clean_pcm.len() + frame_out,
            "{} {}",
            pcm.len(),
            clean_pcm.len()
        );
        assert!(
            pcm.len() >= (total - 3 * damaged - 2) * frame_out,
            "{} of {total} frames",
            pcm.len() / frame_out
        );
        assert!(pcm.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
    }
}
