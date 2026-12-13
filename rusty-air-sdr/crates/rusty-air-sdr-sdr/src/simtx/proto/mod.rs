// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! SimTX game protocol v25 (<https://wiki.simtx.net/index.php/SimTX_API>; port of OnAir's
//! `core/src/net/simtx.cpp`): the few messages RustyAirSDR uses. An anonymous receiver session
//! (ClientHello role RECEIVER, ReceiverStart with an ad-hoc site, ReceiverRetune, IqBlocks) and an
//! anonymous control session that lists the stations and their live sessions (ListStations /
//! StationList). Written from the published schema; no SimTX code is used.
//!
//! Wire format: an 8-byte preface, then frames of a varint length and one ClientFrame /
//! ServerFrame protobuf message. A small hand-written protobuf writer and reader: only the wire
//! types the messages use.

pub const PROTOCOL_VERSION: u32 = 25;
pub const PROTOCOL_REVISION: u32 = 1;
pub const DEFAULT_HOST: &str = "argon.simtx.net";
pub const DEFAULT_PORT: u16 = 5556;
/// The largest frame taken (bytes).
pub const MAX_FRAME: usize = 16 << 20;
/// The rates of a narrowband receiver session (samples per second).
pub const MIN_RATE: u32 = 24_000;
pub const MAX_RATE: u32 = 2_400_000;
/// An anonymous receiver with no place typed stands in the centre of Budapest (never the user's
/// own location).
pub const DEFAULT_LAT: f64 = 47.4979;
pub const DEFAULT_LON: f64 = 19.0402;
/// The callsign of a site when none is typed.
pub const DEFAULT_CALLSIGN: &str = "RustyAirSDR";
/// The client name sent in the hello.
pub const CLIENT_NAME: &str = "RustyAirSDR";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Receiver = 1,
    Control = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    Int16 = 0,
    Int8 = 1,
}

/// SessionStatus states.
pub mod state {
    pub const BOUND: u32 = 1;
    pub const REJECTED: u32 = 2;
    pub const ENDED: u32 = 3;
    pub const UPDATED: u32 = 4;
}

// ---- writer -------------------------------------------------------------------------------------

pub(super) const VARINT: u8 = 0;
pub(super) const FIXED64: u8 = 1;
pub(super) const LEN: u8 = 2;
pub(super) const FIXED32: u8 = 5;

#[derive(Default)]
struct W(Vec<u8>);

impl W {
    fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    fn tag(&mut self, f: u32, t: u8) {
        self.varint(u64::from(f) << 3 | u64::from(t));
    }
    fn u(&mut self, f: u32, v: u64) {
        if v != 0 {
            self.tag(f, VARINT);
            self.varint(v);
        }
    }
    fn boolean(&mut self, f: u32, v: bool) {
        self.u(f, u64::from(v));
    }
    fn bytes(&mut self, f: u32, s: &[u8]) {
        if !s.is_empty() {
            self.tag(f, LEN);
            self.varint(s.len() as u64);
            self.0.extend_from_slice(s);
        }
    }
    fn str(&mut self, f: u32, s: &str) {
        self.bytes(f, s.as_bytes());
    }
    /// Always sent, also when empty (a set oneof member).
    fn msg(&mut self, f: u32, m: &W) {
        self.tag(f, LEN);
        self.varint(m.0.len() as u64);
        self.0.extend_from_slice(&m.0);
    }
    fn dbl(&mut self, f: u32, v: f64) {
        if v != 0.0 {
            self.tag(f, FIXED64);
            self.0.extend_from_slice(&v.to_le_bytes());
        }
    }
    fn flt(&mut self, f: u32, v: f32) {
        if v != 0.0 {
            self.tag(f, FIXED32);
            self.0.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// One whole frame: the length, then a ClientFrame with `member` set to `m`.
fn frame_of(member: u32, m: &W) -> Vec<u8> {
    let mut f = W::default();
    f.msg(member, m);
    let mut out = W::default();
    out.varint(f.0.len() as u64);
    out.0.extend_from_slice(&f.0);
    out.0
}

// ---- client messages ----------------------------------------------------------------------------

/// The 8-byte preface: "SIMT" and the protocol version.
pub fn preface() -> [u8; 8] {
    let v = PROTOCOL_VERSION.to_be_bytes();
    [b'S', b'I', b'M', b'T', v[0], v[1], v[2], v[3]]
}

/// A ClientHello frame. `ticket`: a game ticket for a signed-in session; empty: anonymous.
pub fn hello_frame(
    role: Role,
    client_name: &str,
    client_version: &str,
    features: &[&str],
    revision: u32,
    ticket: &str,
) -> Vec<u8> {
    let mut h = W::default();
    h.u(1, role as u64);
    if !ticket.is_empty() {
        h.u(2, 1); // AUTH_KIND_GAME_TICKET; both unset: anonymous
        h.str(3, ticket);
    }
    h.str(4, client_name);
    h.str(5, client_version);
    for f in features {
        h.str(6, f);
    }
    h.u(7, u64::from(revision));
    frame_of(1, &h)
}

/// Where a receiver stands and what it asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct ReceiverStart {
    /// Shown to other players; empty: [`DEFAULT_CALLSIGN`] (the server refuses a site without one).
    pub callsign: String,
    pub lat_deg: f64,
    pub lon_deg: f64,
    pub alt_m: f64,
    pub antenna: String,
    pub antenna_height_m: f32,
    pub center_hz: f64,
    /// 0: the sample rate.
    pub bandwidth_hz: f32,
    pub sample_rate: u32,
    /// Samples per IqBlock; 0: 40 ms of them (the server refuses 0).
    pub chunk_samples: u32,
    pub format: SampleFormat,
}

impl Default for ReceiverStart {
    fn default() -> Self {
        ReceiverStart {
            callsign: String::new(),
            lat_deg: 0.0,
            lon_deg: 0.0,
            alt_m: 0.0,
            antenna: "DIPOLE".into(),
            antenna_height_m: 10.0,
            center_hz: 0.0,
            bandwidth_hz: 0.0,
            sample_rate: 0,
            chunk_samples: 0,
            format: SampleFormat::Int16,
        }
    }
}

/// The callsign as the server takes it: 1 to 64 printable characters. Control characters and
/// outer blanks go; nothing left: [`DEFAULT_CALLSIGN`].
pub fn site_callsign(typed: &str) -> String {
    let kept: String = typed.chars().filter(|c| !c.is_control()).collect();
    let cut: String = kept.trim_start_matches(' ').chars().take(64).collect();
    let t = cut.trim_end_matches(' ');
    if t.is_empty() {
        DEFAULT_CALLSIGN.to_owned()
    } else {
        t.to_owned()
    }
}

/// A ReceiverStart frame with an ad-hoc site.
pub fn receiver_start_frame(s: &ReceiverStart) -> Vec<u8> {
    let mut gp = W::default();
    gp.dbl(1, s.lat_deg);
    gp.dbl(2, s.lon_deg);
    gp.dbl(3, s.alt_m);
    let mut ant = W::default();
    ant.str(1, &s.antenna);
    ant.flt(2, s.antenna_height_m);
    let mut ad = W::default();
    ad.str(1, &site_callsign(&s.callsign));
    ad.msg(2, &gp);
    ad.msg(3, &ant);
    let mut site = W::default();
    site.msg(2, &ad);
    let mut rs = W::default();
    rs.msg(1, &site);
    rs.dbl(3, s.center_hz);
    rs.flt(
        4,
        if s.bandwidth_hz > 0.0 {
            s.bandwidth_hz
        } else {
            s.sample_rate as f32
        },
    );
    rs.u(5, u64::from(s.sample_rate));
    rs.u(
        6,
        u64::from(if s.chunk_samples > 0 {
            s.chunk_samples
        } else {
            (s.sample_rate / 25).max(256)
        }),
    );
    rs.u(11, s.format as u64);
    frame_of(10, &rs)
}

pub fn retune_frame(center_hz: f64, request_id: i64) -> Vec<u8> {
    let mut m = W::default();
    m.dbl(1, center_hz);
    m.u(2, request_id as u64);
    frame_of(11, &m)
}

pub fn ping_frame(nonce: i64, client_time_ms: i64) -> Vec<u8> {
    let mut m = W::default();
    m.u(1, nonce as u64);
    m.u(2, client_time_ms as u64);
    frame_of(2, &m)
}

pub fn list_stations_frame(request_id: i64, include_sessions: bool) -> Vec<u8> {
    let mut m = W::default();
    m.u(1, request_id as u64);
    m.boolean(2, include_sessions);
    frame_of(30, &m)
}

/// Splits a byte stream into frames: feed bytes, then take whole frames.
#[derive(Debug, Default)]
pub struct Framer {
    buf: Vec<u8>,
    pos: usize,
}

/// What [`Framer::next`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// A whole frame (the range of its body in [`Framer::body`]).
    Frame,
    /// More bytes are needed.
    More,
    /// A bad or too large frame: close the connection.
    Bad,
}

impl Framer {
    pub fn feed(&mut self, d: &[u8]) {
        if self.pos > 0 && self.pos >= self.buf.len() / 2 {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
        self.buf.extend_from_slice(d);
    }

    /// The next frame's body goes into `body`.
    pub fn next(&mut self, body: &mut Vec<u8>) -> Next {
        let mut len = 0u64;
        let mut i = self.pos;
        let mut sh = 0;
        loop {
            let Some(&c) = self.buf.get(i) else {
                return Next::More;
            };
            if sh >= 35 {
                return Next::Bad;
            }
            i += 1;
            len |= u64::from(c & 0x7f) << sh;
            if c & 0x80 == 0 {
                break;
            }
            sh += 7;
        }
        if len > MAX_FRAME as u64 {
            return Next::Bad;
        }
        let len = len as usize;
        if self.buf.len() - i < len {
            return Next::More;
        }
        body.clear();
        body.extend_from_slice(&self.buf[i..i + len]);
        self.pos = i + len;
        Next::Frame
    }
}

/// Human words for a HelloStatus, for the status line.
pub fn hello_status_text(s: u32) -> String {
    match s {
        1 => "accepted".into(),
        2 => "this protocol version is not supported (RustyAirSDR needs an update)".into(),
        3 => "the server wants a login".into(),
        4 => "the login was refused".into(),
        5 => "the account is restricted".into(),
        6 => "this kind of session is not allowed".into(),
        7 => "the server is busy, try again later".into(),
        8 => "this address is banned".into(),
        _ => format!("the server is unavailable ({s})"),
    }
}

mod read;
pub use read::*;
