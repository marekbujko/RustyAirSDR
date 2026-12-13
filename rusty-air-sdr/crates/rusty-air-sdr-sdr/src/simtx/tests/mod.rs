// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! SimTX protocol v25 (port of OnAir's `tests/net/test_simtx.cpp`): the wiki's example bytes, the
//! frame splitter, the IQ conversion, and a fake game server on this computer (no TLS: the
//! loopback development path) for the receiver source and the station-list poller.

use super::proto::{self, Kind, Next};
use super::*;

mod server;

pub(super) fn unhex(h: &str) -> Vec<u8> {
    h.split_whitespace()
        .map(|b| u8::from_str_radix(b, 16).unwrap())
        .collect()
}

/// A protobuf writer for the server's side.
#[derive(Default, Clone)]
pub(super) struct Pw(pub Vec<u8>);

impl Pw {
    pub(super) fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    pub(super) fn u(mut self, f: u64, v: u64) -> Pw {
        self.varint(f << 3);
        self.varint(v);
        self
    }
    pub(super) fn bytes(mut self, f: u64, s: &[u8]) -> Pw {
        self.varint(f << 3 | 2);
        self.varint(s.len() as u64);
        self.0.extend_from_slice(s);
        self
    }
    pub(super) fn str(self, f: u64, s: &str) -> Pw {
        self.bytes(f, s.as_bytes())
    }
    pub(super) fn msg(self, f: u64, m: &Pw) -> Pw {
        self.bytes(f, &m.0)
    }
    pub(super) fn dbl(mut self, f: u64, d: f64) -> Pw {
        self.varint(f << 3 | 1);
        self.0.extend_from_slice(&d.to_le_bytes());
        self
    }
    pub(super) fn flt(mut self, f: u64, d: f32) -> Pw {
        self.varint(f << 3 | 5);
        self.0.extend_from_slice(&d.to_le_bytes());
        self
    }
    pub(super) fn f64(mut self, f: u64, x: u64) -> Pw {
        self.varint(f << 3 | 1);
        self.0.extend_from_slice(&x.to_le_bytes());
        self
    }
}

pub(super) fn server_frame(member: u64, m: &Pw) -> Vec<u8> {
    let f = Pw::default().msg(member, m);
    let mut o = Pw::default();
    o.varint(f.0.len() as u64);
    o.0.extend(f.0);
    o.0
}

/// The body of the one frame in `whole`.
pub(super) fn body_of(whole: &[u8]) -> Vec<u8> {
    let mut f = proto::Framer::default();
    f.feed(whole);
    let mut b = Vec::new();
    assert_eq!(f.next(&mut b), Next::Frame);
    b
}

#[test]
fn example_bytes() {
    assert_eq!(proto::preface(), *b"SIMT\0\0\0\x19");
    // hello_anonymous_receiver from the wiki (no protocol_revision in that example)
    let hello = proto::hello_frame(
        proto::Role::Receiver,
        "SimTX Golden",
        "25.0.0",
        &["pointing"],
        0,
        "",
    );
    assert_eq!(
        hello,
        unhex(
            "24 0A 22 08 01 22 0C 53 69 6D 54 58 20 47 6F 6C 64 65 6E 2A 06 32 35 2E 30 2E 30 32 08 70 6F 69 6E 74 69 6E 67"
        )
    );
    // ping and pong from the wiki
    assert_eq!(
        proto::ping_frame(99, 1_793_000_000_000),
        unhex("0B 12 09 08 63 10 80 94 83 B9 97 34")
    );
    let mut fr = proto::Framer::default();
    let pong = unhex("12 12 10 08 63 10 80 94 83 B9 97 34 18 8C 94 83 B9 97 34");
    let mut body = Vec::new();
    for c in &pong {
        assert_eq!(fr.next(&mut body), Next::More); // byte by byte: whole only at the end
        fr.feed(&[*c]);
    }
    assert_eq!(fr.next(&mut body), Next::Frame);
    let m = proto::parse_server_frame(&body).unwrap();
    assert_eq!((m.kind, m.nonce), (Kind::Pong, 99));
    assert_eq!(fr.next(&mut body), Next::More);
    // an unknown member is skipped, a broken one refused, a giant length refused
    let unk = Pw::default().u(1, 5);
    assert_eq!(
        proto::parse_server_frame(&Pw::default().msg(99, &unk).0)
            .unwrap()
            .kind,
        Kind::Other
    );
    assert!(proto::parse_server_frame(&unhex("0A 05 08")).is_none());
    let mut big = proto::Framer::default();
    big.feed(&unhex("FF FF FF FF 0F"));
    assert_eq!(big.next(&mut body), Next::Bad);
    // IQ: big-endian int16, x = q * scale / 32767
    let mut iq = Vec::new();
    assert_eq!(
        proto::iq_to_complex(&unhex("7F FF 80 01 40 00 C0 00"), 0.5, 0, &mut iq),
        2
    );
    assert!((iq[0].re - 0.5).abs() < 1e-6 && (iq[0].im + 0.5).abs() < 1e-6);
    assert!((iq[1].re - 0.25).abs() < 1e-4 && (iq[1].im + 0.25).abs() < 1e-4);
    assert_eq!(proto::iq_to_complex(&unhex("7F 81"), 1.0, 1, &mut iq), 1);
    assert!((iq[0].re - 1.0).abs() < 1e-6 && (iq[0].im + 1.0).abs() < 1e-6);
}

/// One field of a message: its bytes (LEN) or its number (VARINT).
pub(super) fn field(b: &[u8], want: u64) -> Option<(Vec<u8>, u64)> {
    let mut i = 0;
    let varint = |i: &mut usize| {
        let mut v = 0u64;
        let mut sh = 0;
        while *i < b.len() {
            let c = b[*i];
            *i += 1;
            v |= u64::from(c & 0x7f) << sh;
            sh += 7;
            if c & 0x80 == 0 {
                break;
            }
        }
        v
    };
    while i < b.len() {
        let k = varint(&mut i);
        let (mut s, mut v) = (Vec::new(), 0);
        match k & 7 {
            0 => v = varint(&mut i),
            1 => i += 8,
            5 => i += 4,
            _ => {
                let n = varint(&mut i) as usize;
                s = b.get(i..i + n)?.to_vec();
                i += n;
            }
        }
        if k >> 3 == want {
            return Some((s, v));
        }
    }
    None
}

/// What the real server refuses (argon.simtx.net, as OnAir found on 2026-12-13): an ad-hoc site
/// without a callsign, a start without a block size.
pub(super) fn start_refusal(body: &[u8]) -> &'static str {
    let Some((start, _)) = field(body, 10) else {
        return "no receiver_start";
    };
    let Some((site, _)) = field(&start, 1) else {
        return "no receiver_start";
    };
    if let Some((adhoc, _)) = field(&site, 2) {
        match field(&adhoc, 1) {
            Some((call, _))
                if !call.is_empty()
                    && call.len() <= 256
                    && String::from_utf8_lossy(&call).chars().count() <= 64 => {}
            _ => return "callsign must be 1 to 64 printable characters",
        }
    }
    match field(&start, 6) {
        Some((_, n)) if n > 0 => "",
        _ => "chunkSamples must be positive",
    }
}

#[test]
fn default_start_is_taken() {
    assert_eq!(proto::site_callsign(""), proto::DEFAULT_CALLSIGN);
    assert_eq!(proto::site_callsign(" \t "), proto::DEFAULT_CALLSIGN);
    assert_eq!(proto::site_callsign("  LY1ABC\n "), "LY1ABC");
    assert_eq!(proto::site_callsign(&"A".repeat(80)), "A".repeat(64));
    assert_eq!(proto::site_callsign(&"ę".repeat(70)), "ę".repeat(64));
    for rate in [24_000, 48_000, 240_000, 2_400_000] {
        let rs = proto::ReceiverStart {
            center_hz: 100e6,
            sample_rate: rate,
            ..Default::default()
        };
        assert_eq!(
            start_refusal(&body_of(&proto::receiver_start_frame(&rs))),
            ""
        );
    }
    assert_eq!(
        start_refusal(&unhex("52 02 0A 00")),
        "chunkSamples must be positive"
    ); // the check itself refuses a bare start
    assert!(start_refusal(&unhex("52 04 0A 02 12 00")).starts_with("callsign")); // and an ad-hoc site without a name
    assert_eq!(simtx_rate(0.0), 240_000);
    assert_eq!(simtx_rate(10e6), proto::MAX_RATE);
    assert_eq!(simtx_rate(1000.0), proto::MIN_RATE);
}
