// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The server's side of the SimTX protocol: a small protobuf reader, the server messages
//! RustyAirSDR uses, the IQ of an IqBlock, and the transmitters of a station list.

use super::{FIXED32, FIXED64, LEN, SampleFormat, VARINT};
use rusty_air_sdr_core::Complex32;

// ---- reader -------------------------------------------------------------------------------------

struct R<'a> {
    b: &'a [u8],
    bad: bool,
}

impl<'a> R<'a> {
    fn new(b: &'a [u8]) -> R<'a> {
        R { b, bad: false }
    }
    fn more(&self) -> bool {
        !self.bad && !self.b.is_empty()
    }
    fn fail(&mut self) {
        self.bad = true;
        self.b = &[];
    }
    fn varint(&mut self) -> u64 {
        let mut v = 0u64;
        for sh in (0..64).step_by(7) {
            let Some((&c, rest)) = self.b.split_first() else {
                self.fail();
                return 0;
            };
            self.b = rest;
            v |= u64::from(c & 0x7f) << sh;
            if c & 0x80 == 0 {
                return v;
            }
        }
        self.fail();
        0
    }
    fn fixed(&mut self, n: usize) -> u64 {
        if self.b.len() < n {
            self.fail();
            return 0;
        }
        let v = self.b[..n]
            .iter()
            .rev()
            .fold(0u64, |a, &x| a << 8 | u64::from(x));
        self.b = &self.b[n..];
        v
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.varint();
        if self.bad || n > self.b.len() as u64 {
            self.fail();
            return &[];
        }
        let (s, rest) = self.b.split_at(n as usize);
        self.b = rest;
        s
    }
    fn string(&mut self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
    fn dbl(&mut self) -> f64 {
        f64::from_bits(self.fixed(8))
    }
    fn flt(&mut self) -> f32 {
        f32::from_bits(self.fixed(4) as u32)
    }
    /// The next field number and wire type.
    fn next(&mut self) -> Option<(u32, u8)> {
        if !self.more() {
            return None;
        }
        let k = self.varint();
        let f = (k >> 3) as u32;
        if self.bad || f == 0 {
            self.fail();
            return None;
        }
        Some((f, (k & 7) as u8))
    }
    fn skip(&mut self, t: u8) {
        match t {
            VARINT => {
                self.varint();
            }
            FIXED64 => {
                self.fixed(8);
            }
            LEN => {
                self.bytes();
            }
            FIXED32 => {
                self.fixed(4);
            }
            _ => self.fail(), // groups are never used
        }
    }
}

// ---- server messages ----------------------------------------------------------------------------

/// A session at a station.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveSession {
    pub tx: bool,
    pub rx: bool,
    pub callsign: String,
    pub modulation: String,
    pub frequency_hz: f64,
    pub power_w: f32,
    pub bandwidth_hz: f32,
    pub pos: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Station {
    pub name: String,
    pub callsign: String,
    pub owner: String,
    pub kind: u32,
    pub pos: Option<(f64, f64)>,
    pub sessions: Vec<LiveSession>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    None,
    Hello,
    Pong,
    Error,
    Status,
    Descriptor,
    Iq,
    Stations,
    Other,
}

/// One server frame, read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerMsg<'a> {
    pub kind: Kind,
    /// Hello: HelloStatus (1 accepted); Status: the session state; Error: the code.
    pub status: u32,
    /// Status: ErrorCode.
    pub code: u32,
    /// Hello / Error message, Status reason.
    pub text: String,
    /// Status, Descriptor.
    pub frequency_hz: f64,
    pub sample_rate: u32,
    pub chunk_samples: u32,
    pub format: u32,
    /// Iq.
    pub scale: f32,
    /// Iq: big-endian int16 (or int8) I, Q pairs; points into the frame.
    pub samples: &'a [u8],
    /// Iq: 1, 2, ... (0: not numbered).
    pub sequence: u64,
    pub request_id: i64,
    pub nonce: i64,
    pub stations: Vec<Station>,
}

fn geo(s: &[u8]) -> Option<(f64, f64)> {
    let mut r = R::new(s);
    let (mut lat, mut lon) = (0.0, 0.0);
    while let Some((f, t)) = r.next() {
        match (f, t) {
            (1, FIXED64) => lat = r.dbl(),
            (2, FIXED64) => lon = r.dbl(),
            _ => r.skip(t),
        }
    }
    (!r.bad).then_some((lat, lon))
}

fn live_session(s: &[u8]) -> Option<LiveSession> {
    let mut r = R::new(s);
    let mut o = LiveSession::default();
    while let Some((f, t)) = r.next() {
        match (f, t) {
            (2, VARINT) => {
                let v = r.varint();
                o.tx = v == 1;
                o.rx = v == 2;
            }
            (4, LEN) => o.callsign = r.string(),
            (5, FIXED64) => o.frequency_hz = r.dbl(),
            (6, LEN) => o.modulation = r.string(),
            (7, FIXED32) => o.power_w = r.flt(),
            (8, FIXED32) => o.bandwidth_hz = r.flt(),
            (10, LEN) => o.pos = geo(r.bytes()),
            _ => r.skip(t),
        }
    }
    (!r.bad).then_some(o)
}

fn station(s: &[u8]) -> Option<Station> {
    let mut r = R::new(s);
    let mut o = Station::default();
    while let Some((f, t)) = r.next() {
        match (f, t) {
            (1, LEN) => {
                let mut c = R::new(r.bytes());
                while let Some((g, u)) = c.next() {
                    match (g, u) {
                        (3, VARINT) => o.kind = c.varint() as u32,
                        (4, LEN) => o.name = c.string(),
                        (5, LEN) => o.callsign = c.string(),
                        (6, LEN) => o.owner = c.string(),
                        (8, LEN) => o.pos = geo(c.bytes()),
                        _ => c.skip(u),
                    }
                }
                if c.bad {
                    return None;
                }
            }
            (2, LEN) => o.sessions.push(live_session(r.bytes())?),
            _ => r.skip(t),
        }
    }
    (!r.bad).then_some(o)
}

/// Reads one ServerFrame body (without its length). None: malformed.
pub fn parse_server_frame(body: &[u8]) -> Option<ServerMsg<'_>> {
    let mut o = ServerMsg::default();
    let mut r = R::new(body);
    while let Some((f, t)) = r.next() {
        if t != LEN {
            r.skip(t);
            continue;
        }
        let m = r.bytes();
        if r.bad {
            break;
        }
        let mut s = R::new(m);
        match f {
            1 => {
                o.kind = Kind::Hello;
                while let Some((g, u)) = s.next() {
                    match (g, u) {
                        (1, VARINT) => o.status = s.varint() as u32,
                        (2, LEN) => o.text = s.string(),
                        _ => s.skip(u),
                    }
                }
            }
            2 => {
                o.kind = Kind::Pong;
                while let Some((g, u)) = s.next() {
                    match (g, u) {
                        (1, VARINT) => o.nonce = s.varint() as i64,
                        _ => s.skip(u),
                    }
                }
            }
            3 => {
                o.kind = Kind::Error;
                while let Some((g, u)) = s.next() {
                    match (g, u) {
                        (1, VARINT) => o.status = s.varint() as u32,
                        (2, LEN) => o.text = s.string(),
                        (3, VARINT) => o.request_id = s.varint() as i64,
                        _ => s.skip(u),
                    }
                }
            }
            10 => {
                o.kind = Kind::Status;
                while let Some((g, u)) = s.next() {
                    match (g, u) {
                        (1, VARINT) => o.status = s.varint() as u32,
                        (2, LEN) => o.text = s.string(),
                        (3, VARINT) => o.code = s.varint() as u32,
                        (6, FIXED64) => o.frequency_hz = s.dbl(),
                        (9, VARINT) => o.request_id = s.varint() as i64,
                        _ => s.skip(u),
                    }
                }
            }
            11 => {
                o.kind = Kind::Descriptor;
                while let Some((g, u)) = s.next() {
                    match (g, u) {
                        (1, VARINT) => o.sample_rate = s.varint() as u32,
                        (2, FIXED64) => o.frequency_hz = s.dbl(),
                        (3, VARINT) => o.chunk_samples = s.varint() as u32,
                        (4, VARINT) => o.format = s.varint() as u32,
                        _ => s.skip(u),
                    }
                }
            }
            12 => {
                o.kind = Kind::Iq;
                while let Some((g, u)) = s.next() {
                    match (g, u) {
                        (1, FIXED32) => o.scale = s.flt(),
                        (2, LEN) => o.samples = s.bytes(),
                        (5, FIXED64) => o.sequence = s.fixed(8),
                        _ => s.skip(u),
                    }
                }
            }
            30 => {
                o.kind = Kind::Stations;
                while let Some((g, u)) = s.next() {
                    match (g, u) {
                        (1, VARINT) => o.request_id = s.varint() as i64,
                        (3, LEN) => o.stations.push(station(s.bytes())?),
                        _ => s.skip(u),
                    }
                }
            }
            _ => {
                o.kind = Kind::Other; // a member RustyAirSDR does not use
                continue;
            }
        }
        if s.bad {
            return None;
        }
    }
    (!r.bad).then_some(o)
}

/// Complex samples from an IqBlock: x = q * scale / 32767 (int8: / 127). Returns the count.
pub fn iq_to_complex(b: &[u8], scale: f32, format: u32, out: &mut Vec<Complex32>) -> usize {
    out.clear();
    if format == SampleFormat::Int8 as u32 {
        let k = scale / 127.0;
        out.extend(
            b.chunks_exact(2)
                .map(|p| Complex32::new(f32::from(p[0] as i8) * k, f32::from(p[1] as i8) * k)),
        );
    } else {
        let k = scale / 32767.0;
        out.extend(b.chunks_exact(4).map(|p| {
            Complex32::new(
                f32::from(i16::from_be_bytes([p[0], p[1]])) * k,
                f32::from(i16::from_be_bytes([p[2], p[3]])) * k,
            )
        }));
    }
    out.len()
}

/// A transmitting session, for the list of who is on the air and the marks on the spectrum.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TxMark {
    pub frequency_hz: f64,
    pub bandwidth_hz: f32,
    pub power_w: f32,
    pub callsign: String,
    pub modulation: String,
    pub station: String,
    pub pos: Option<(f64, f64)>,
}

/// The transmitting sessions of a station list, sorted by frequency.
pub fn tx_marks(stations: &[Station]) -> Vec<TxMark> {
    let mut out: Vec<TxMark> = stations
        .iter()
        .flat_map(|st| {
            st.sessions
                .iter()
                .filter(|s| s.tx && s.frequency_hz > 0.0)
                .map(move |s| TxMark {
                    frequency_hz: s.frequency_hz,
                    bandwidth_hz: s.bandwidth_hz,
                    power_w: s.power_w,
                    callsign: if s.callsign.is_empty() {
                        st.callsign.clone()
                    } else {
                        s.callsign.clone()
                    },
                    modulation: s.modulation.clone(),
                    station: st.name.clone(),
                    pos: s.pos.or(st.pos),
                })
        })
        .collect();
    out.sort_by(|a, b| a.frequency_hz.total_cmp(&b.frequency_hz));
    out
}
