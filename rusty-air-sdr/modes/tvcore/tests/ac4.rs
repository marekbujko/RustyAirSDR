// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! AC-4 in the TV player: DVB carriage (stream type 0x06 with the AC-4 descriptor, sync frames in private stream 1
//! PES) through the whole front end, on real frames (the first 150 frames of shaka-packager's AC-4 test stream, in
//! `crates/rusty-air-sdr-ac4/tests/data`), with and without CRC, and with lost TS packets.

use rusty_air_sdr_ac4::decoder::{Config, Decoder, Frame, LAYOUT_2_0};
use rusty_air_sdr_core::{ModeId, RxOutput};
use rusty_air_sdr_mode_tvcore::TsSink;
use rusty_air_sdr_mode_tvcore::TvFrontEnd;
use rusty_air_sdr_mode_tvcore::audio::OUT_RATE;
use rusty_air_sdr_mode_tvcore::ts::{
    TS_PACKET, finish_section, make_pes, pes_packets, section_packets,
};

const UNITS: &[u8] =
    include_bytes!("../../../crates/rusty-air-sdr-ac4/tests/data/shaka_ac4_head150.units");
const PMT_PID: u16 = 0x100;
const AUDIO_PID: u16 = 0x101;

fn units() -> Vec<&'static [u8]> {
    let mut v = Vec::new();
    let mut p = 0;
    while p + 4 <= UNITS.len() {
        let l = u32::from_le_bytes(UNITS[p..p + 4].try_into().unwrap()) as usize;
        v.push(&UNITS[p + 4..p + 4 + l]);
        p += 4 + l;
    }
    v
}

fn crc16(d: &[u8]) -> u16 {
    let mut c: u32 = 0;
    for &b in d {
        c ^= (b as u32) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 {
                (c << 1) ^ 0x8005
            } else {
                c << 1
            };
        }
        c &= 0xFFFF;
    }
    c as u16
}

fn syncframe(f: &[u8], crc: bool) -> Vec<u8> {
    let mut v = vec![
        0xAC,
        if crc { 0x41 } else { 0x40 },
        (f.len() >> 8) as u8,
        f.len() as u8,
    ];
    v.extend_from_slice(f);
    if crc {
        let c = crc16(&v[2..]);
        v.extend_from_slice(&c.to_be_bytes());
    }
    v
}

/// One service whose audio is the AC-4 frames (one sync frame per PES); `drop(i)` drops the i-th audio TS packet.
fn multiplex(crc: bool, drop: impl Fn(usize) -> bool) -> Vec<[u8; TS_PACKET]> {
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
    // stream type 0x06, DVB extension descriptor AC-4 (tag extension 0x15)
    pmt.extend_from_slice(&[
        0x06,
        0xE0 | (AUDIO_PID >> 8) as u8,
        AUDIO_PID as u8,
        0xF0,
        4,
        0x7F,
        2,
        0x15,
        0x00,
    ]);
    let pmt = finish_section(pmt);
    let mut n_audio = 0;
    for (k, fr) in units().iter().enumerate() {
        if k % 8 == 0 {
            section_packets(0, &pat, &mut cc_pat, &mut out);
            section_packets(PMT_PID, &pmt, &mut cc_pmt, &mut out);
        }
        let pes = make_pes(
            0xBD,
            Some(1.0 + k as f64 * 1001.0 / 30000.0),
            &syncframe(fr, crc),
            false,
        );
        let mut pk = Vec::new();
        pes_packets(AUDIO_PID, &pes, &mut cc_a, None, &mut pk);
        for p in pk {
            if !drop(n_audio) {
                out.push(p);
            }
            n_audio += 1;
        }
    }
    out
}

fn play(packets: &[[u8; TS_PACKET]]) -> (TvFrontEnd, Vec<f32>) {
    let mut fe = TvFrontEnd::new(ModeId("test"));
    let mut pcm = Vec::new();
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

/// The decoder's own output with the player's settings, as the player hands it out (f32, clamped).
fn reference() -> Vec<f32> {
    let cfg = Config {
        layout: LAYOUT_2_0,
        loudness: true,
        target_level: -24.0,
        lookahead: 12,
        ..Default::default()
    };
    let mut d = Decoder::new(&cfg).unwrap();
    let mut fr = Frame::default();
    let mut v = Vec::new();
    for u in units() {
        if d.decode_frame(Some(u), &mut fr) {
            for i in 0..fr.n_samples {
                for c in 0..2 {
                    v.push((fr.pcm[c][i] as f32).clamp(-1.0, 1.0));
                }
            }
        }
    }
    v
}

#[test]
fn front_end_plays_dvb_ac4() {
    let want = reference();
    assert!(want.len() > 100_000);
    for crc in [false, true] {
        let (fe, pcm) = play(&multiplex(crc, |_| false));
        let s = fe.status().text;
        assert!(s.contains("AC-4 48000 Hz"), "{s}");
        assert_eq!(fe.player().counters().1, 0, "no frame concealed");
        // every frame but those still in the decoder's delay line, and without a CRC the last one (it waits for the
        // next sync word): then the sound is one frame (1601 or 1602 samples at 29.97 fps) shorter
        assert_eq!(fe.player().counters().0, 150 - 12 - !crc as u64);
        let short = want.len() - pcm.len();
        if crc {
            assert_eq!(short, 0);
        } else {
            assert!((2 * 1601..=2 * 1602).contains(&short), "{short}");
        }
        assert!(
            pcm == want[..pcm.len()],
            "the player's sound is the decoder's"
        );
        let rms = (pcm.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / pcm.len() as f64).sqrt();
        assert!(rms > 0.01, "{rms}");
    }
}

#[test]
fn lost_ts_packets_lose_frames_not_the_stream() {
    let (fe, pcm) = play(&multiplex(true, |i| i % 11 == 5));
    let s = fe.status().text;
    assert!(s.contains("AC-4"), "{s}");
    let (frames, errors, _) = fe.player().counters();
    // a PES with a lost packet is dropped whole: its frame never reaches the decoder, which sees the gap in the
    // sequence counter; the frames around it play
    assert!(frames > 100 && frames < 137, "{frames}");
    assert!(errors < 10, "{errors}");
    assert!(pcm.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
}
