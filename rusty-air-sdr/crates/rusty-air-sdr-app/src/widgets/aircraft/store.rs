// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The aircraft of the Aircraft tab: one row per aircraft, merged from every
//! aviation mode (ADS-B, UAT, ACARS, VDL2, HFDL, Inmarsat Aero, Iridium,
//! ADS-L, FLARM ...). An aircraft is known by its 24-bit address when the
//! decode has one, else by its registration, else by its flight number; a
//! decode that names both an address and a registration teaches the store
//! that they are one aircraft, so a later ACARS message with only the
//! registration lands on the same row.

use rusty_air_sdr_core::Decode;
use std::collections::{HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

/// The modes whose decodes are aircraft.
pub const AVIATION_MODES: &[&str] = &[
    "adsb",
    "uat",
    "acars",
    "vdl2",
    "vdl3",
    "vdl4",
    "hfdl",
    "inmarsat_aero",
    "iridium",
    "ads_l",
    "flarm",
    "fanet",
    "ogn_tracker",
    "pilotaware_p3i",
    "mode_s_uplink",
    "mode_a_c",
    "asterix",
];

/// True when the Aircraft tab belongs to this mode.
pub fn is_aviation(mode: &str) -> bool {
    AVIATION_MODES.contains(&mode)
}

/// Points kept in the trail of one aircraft.
pub const MAX_TRAIL: usize = 400;
/// Messages kept per aircraft (the text of ACARS and the like).
pub const MAX_MESSAGES: usize = 20;
/// Most aircraft kept; the ones not heard for longest go first.
pub const MAX_AIRCRAFT: usize = 2000;

/// One position of the trail.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fix {
    /// Unix seconds.
    pub t: f64,
    pub lat: f64,
    pub lon: f64,
    pub alt_ft: Option<f64>,
}

/// A text message an aircraft sent or got (ACARS, CPDLC ...).
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub t: f64,
    pub mode: String,
    pub label: String,
    pub text: String,
}

/// One aircraft.
#[derive(Debug, Clone, Default)]
pub struct Aircraft {
    /// The key of the row: "icao:4CA1B2", "reg:G-ABCD" or "flt:BA123".
    pub key: String,
    /// The 24-bit address, six hex digits, when known.
    pub icao: Option<String>,
    pub callsign: Option<String>,
    pub registration: Option<String>,
    pub squawk: Option<String>,
    pub alt_ft: Option<f64>,
    pub speed_kt: Option<f64>,
    /// Track over ground (or heading when that is all there is), degrees.
    pub track_deg: Option<f64>,
    pub vrate_fpm: Option<f64>,
    pub on_ground: bool,
    pub trail: VecDeque<Fix>,
    pub messages: VecDeque<Message>,
    /// The modes this aircraft was heard on, first heard first.
    pub modes: Vec<String>,
    pub count: u64,
    pub first_seen: f64,
    pub last_seen: f64,
    pub snr_db: Option<f64>,
    /// When the speed and track were last given, Unix seconds.
    pub velocity_t: Option<f64>,
}

impl Aircraft {
    /// The name to show: callsign, registration, address.
    pub fn name(&self) -> &str {
        self.callsign
            .as_deref()
            .or(self.registration.as_deref())
            .or(self.icao.as_deref())
            .unwrap_or(&self.key)
    }

    pub fn last_fix(&self) -> Option<&Fix> {
        self.trail.back()
    }

    /// Where the aircraft should be at `now` if it kept its speed and track
    /// since its last position (no further than `max_age` seconds ahead).
    /// None without a position, a speed and a track, or when the position is
    /// older than `max_age`.
    pub fn predicted(&self, now: f64, max_age: f64) -> Option<(f64, f64)> {
        let f = self.last_fix()?;
        let (kt, trk) = (self.speed_kt?, self.track_deg?);
        let dt = now - f.t;
        if !(0.0..=max_age).contains(&dt) || self.on_ground {
            return None;
        }
        let km = kt * 1.852 * dt / 3600.0;
        Some(rusty_air_sdr_geo::locator::destination(f.lat, f.lon, trk, km))
    }

    /// An emergency squawk: hijack, radio failure, general emergency.
    pub fn emergency(&self) -> Option<&'static str> {
        match self.squawk.as_deref()? {
            "7500" => Some("hijack"),
            "7600" => Some("radio failure"),
            "7700" => Some("emergency"),
            _ => None,
        }
    }
}

/// The value of a field, trimmed, None when empty.
fn field<'a>(d: &'a Decode, k: &str) -> Option<&'a str> {
    d.fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
}

fn num(d: &Decode, k: &str) -> Option<f64> {
    field(d, k).and_then(|v| v.trim_end_matches(|c: char| c.is_alphabetic() || c == ' ').parse::<f64>().ok()).filter(|v| v.is_finite())
}

/// Six hex digits (a 24-bit address), upper case.
fn hex24(s: &str) -> Option<String> {
    let s = s.trim().trim_start_matches("0x").trim_start_matches('~');
    (s.len() == 6 && s.chars().all(|c| c.is_ascii_hexdigit()) && s != "000000").then(|| s.to_ascii_uppercase())
}

/// What one decode says about one aircraft.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub icao: Option<String>,
    pub callsign: Option<String>,
    pub registration: Option<String>,
    pub squawk: Option<String>,
    pub alt_ft: Option<f64>,
    pub speed_kt: Option<f64>,
    pub track_deg: Option<f64>,
    pub vrate_fpm: Option<f64>,
    pub on_ground: bool,
    /// The decoder's own air / ground state (ADS-B `on_ground`): a change drops what no longer holds.
    pub ground_state: Option<bool>,
    pub position: Option<(f64, f64)>,
    pub snr_db: Option<f64>,
    pub message: Option<(String, String)>,
}

impl Report {
    /// Read a decode of an aviation mode; None when it names no aircraft.
    pub fn of(d: &Decode) -> Option<Report> {
        let mode = d.mode.0;
        if !is_aviation(mode) {
            return None;
        }
        let mut r = Report { icao: field(d, "icao").and_then(hex24).or_else(|| field(d, "address").and_then(hex24)), ..Report::default() };
        // VDL2: the source is the aircraft when it says so
        if r.icao.is_none() && field(d, "src_type") == Some("aircraft") {
            r.icao = field(d, "src").and_then(hex24);
        }
        if r.icao.is_none() && field(d, "dst_type") == Some("aircraft") {
            r.icao = field(d, "dst").and_then(hex24);
        }
        r.callsign = field(d, "callsign").or_else(|| field(d, "flight")).map(|s| s.trim_start_matches('.').to_ascii_uppercase()).filter(|s| !s.is_empty());
        r.registration =
            field(d, "registration").or_else(|| field(d, "reg")).map(|s| s.trim_start_matches('.').to_ascii_uppercase()).filter(|s| !s.is_empty());
        r.squawk = field(d, "squawk").filter(|s| s.len() == 4 && s.chars().all(|c| ('0'..='7').contains(&c))).map(str::to_owned);
        r.alt_ft = num(d, "altitude_ft")
            .or_else(|| num(d, "alt_ft"))
            .or_else(|| num(d, "alt_m").map(|m| m / 0.3048))
            .or_else(|| num(d, "altitude_m").map(|m| m / 0.3048))
            .or_else(|| num(d, "geo_altitude_ft"));
        r.speed_kt = num(d, "speed_kt").or_else(|| num(d, "speed_ms").map(|v| v / 0.514_444)).or_else(|| num(d, "speed_kmh").map(|v| v / 1.852));
        r.track_deg = num(d, "track_deg").or_else(|| num(d, "heading_deg")).map(|v| v.rem_euclid(360.0));
        r.vrate_fpm = num(d, "vrate_fpm").or_else(|| num(d, "vertical_rate_fpm")).or_else(|| num(d, "climb_ms").map(|v| v * 196.85));
        r.ground_state = match field(d, "on_ground") {
            Some("true") => Some(true),
            Some("false") => Some(false),
            _ => None,
        };
        r.on_ground = r.ground_state == Some(true) || field(d, "message") == Some("surface position") || field(d, "altitude") == Some("ground");
        r.snr_db = num(d, "snr_db");
        r.position = d.position.filter(|(la, lo)| la.is_finite() && lo.is_finite() && la.abs() <= 90.0 && lo.abs() <= 180.0 && (*la, *lo) != (0.0, 0.0));
        let text = field(d, "text").or_else(|| field(d, "detail"));
        if let Some(t) = text {
            r.message = Some((field(d, "label").unwrap_or("").to_owned(), t.to_owned()));
        }
        if r.icao.is_none() && r.registration.is_none() && r.callsign.is_none() {
            return None;
        }
        Some(r)
    }
}

/// The aircraft heard.
#[derive(Debug, Default)]
pub struct AircraftStore {
    rows: HashMap<String, Aircraft>,
    /// "reg:X" and "flt:X" of aircraft whose address is known, to their key.
    alias: HashMap<String, String>,
    /// Counts changes, for views that cache.
    pub generation: u64,
}

fn unix(t: SystemTime) -> f64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

impl AircraftStore {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn get(&self, key: &str) -> Option<&Aircraft> {
        self.rows.get(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Aircraft> {
        self.rows.values()
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.alias.clear();
        self.generation += 1;
    }

    /// Take the decodes of a frame (those of other modes are skipped).
    pub fn feed(&mut self, decodes: &[Decode]) {
        for d in decodes {
            if let Some(r) = Report::of(d) {
                self.add(d.mode.0, unix(d.time), r);
            }
        }
    }

    /// The row of a report: its address, or a registration or flight the
    /// store has learnt belongs to an address, or the registration, or the
    /// flight.
    fn key_of(&mut self, r: &Report) -> String {
        let reg = r.registration.as_ref().map(|s| format!("reg:{s}"));
        let flt = r.callsign.as_ref().map(|s| format!("flt:{s}"));
        if let Some(icao) = &r.icao {
            let key = format!("icao:{icao}");
            // a row that was known only by its registration or flight joins this one
            for k in [&reg, &flt].into_iter().flatten() {
                if let Some(old) = self.rows.remove(k) {
                    let row = self.rows.entry(key.clone()).or_default();
                    merge(row, old);
                    row.key = key.clone();
                }
                self.alias.insert(k.clone(), key.clone());
            }
            return key;
        }
        for k in [&reg, &flt].into_iter().flatten() {
            if let Some(a) = self.alias.get(k) {
                return a.clone();
            }
        }
        // a flight number heard before on a row with a registration
        if let (Some(reg), Some(flt)) = (&reg, &flt)
            && let Some(old) = self.rows.remove(flt)
        {
            let row = self.rows.entry(reg.clone()).or_default();
            merge(row, old);
            row.key = reg.clone();
            self.alias.insert(flt.clone(), reg.clone());
            return reg.clone();
        }
        if let (Some(reg), Some(flt)) = (&reg, &flt) {
            self.alias.insert(flt.clone(), reg.clone());
        }
        reg.or(flt).expect("a report names its aircraft")
    }

    /// Add one report of `mode` heard at `t` (Unix seconds).
    pub fn add(&mut self, mode: &str, t: f64, r: Report) {
        let key = self.key_of(&r);
        let a = self.rows.entry(key.clone()).or_default();
        if a.key.is_empty() {
            a.key = key;
            a.first_seen = t;
        }
        a.count += 1;
        a.last_seen = a.last_seen.max(t);
        if !a.modes.iter().any(|m| m == mode) {
            a.modes.push(mode.to_owned());
        }
        if r.icao.is_some() {
            a.icao = r.icao;
        }
        if r.callsign.is_some() {
            a.callsign = r.callsign;
        }
        if r.registration.is_some() {
            a.registration = r.registration;
        }
        if r.squawk.is_some() {
            a.squawk = r.squawk;
        }
        if let Some(g) = r.ground_state {
            if g != a.on_ground {
                // take-off or landing: a flight speed is not a taxi speed, nor a flight level a ground altitude
                a.speed_kt = None;
                a.track_deg = None;
                a.vrate_fpm = None;
                a.velocity_t = None;
                if g {
                    a.alt_ft = None;
                }
            }
            a.on_ground = g;
        }
        if r.alt_ft.is_some() {
            a.alt_ft = r.alt_ft;
        }
        if r.speed_kt.is_some() || r.track_deg.is_some() {
            a.velocity_t = Some(t);
        }
        if r.speed_kt.is_some() {
            a.speed_kt = r.speed_kt;
        }
        if r.track_deg.is_some() {
            a.track_deg = r.track_deg;
        }
        if r.vrate_fpm.is_some() {
            a.vrate_fpm = r.vrate_fpm;
        }
        if r.snr_db.is_some() {
            a.snr_db = r.snr_db;
        }
        if r.ground_state.is_none() && (r.position.is_some() || r.alt_ft.is_some()) {
            a.on_ground = r.on_ground;
        }
        if let Some((lat, lon)) = r.position {
            // the same point again (a repeated report) is not a new fix
            if a.trail.back().is_none_or(|f| f.lat != lat || f.lon != lon) {
                a.trail.push_back(Fix { t, lat, lon, alt_ft: a.alt_ft });
                if a.trail.len() > MAX_TRAIL {
                    a.trail.pop_front();
                }
            } else if let Some(f) = a.trail.back_mut() {
                f.t = t;
            }
        }
        if let Some((label, text)) = r.message {
            a.messages.push_back(Message { t, mode: mode.to_owned(), label, text });
            if a.messages.len() > MAX_MESSAGES {
                a.messages.pop_front();
            }
        }
        self.generation += 1;
        if self.rows.len() > MAX_AIRCRAFT {
            self.purge_oldest(self.rows.len() - MAX_AIRCRAFT);
        }
    }

    fn purge_oldest(&mut self, n: usize) {
        let mut v: Vec<(f64, String)> = self.rows.values().map(|a| (a.last_seen, a.key.clone())).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, k) in v.into_iter().take(n) {
            self.rows.remove(&k);
        }
        let rows = &self.rows;
        self.alias.retain(|_, k| rows.contains_key(k));
    }

    /// Forget the aircraft not heard for `max_age` seconds.
    pub fn purge(&mut self, now: f64, max_age: f64) {
        let before = self.rows.len();
        self.rows.retain(|_, a| now - a.last_seen <= max_age);
        if self.rows.len() != before {
            let rows = &self.rows;
            self.alias.retain(|_, k| rows.contains_key(k));
            self.generation += 1;
        }
    }
}

/// Fold an older row into `into` (the newer facts win).
fn merge(into: &mut Aircraft, old: Aircraft) {
    if into.key.is_empty() {
        *into = old;
        return;
    }
    into.first_seen = into.first_seen.min(old.first_seen);
    into.count += old.count;
    for m in old.modes {
        if !into.modes.contains(&m) {
            into.modes.push(m);
        }
    }
    into.callsign = into.callsign.take().or(old.callsign);
    into.registration = into.registration.take().or(old.registration);
    let mut trail: Vec<Fix> = old.trail.into_iter().chain(into.trail.drain(..)).collect();
    trail.sort_by(|a, b| a.t.total_cmp(&b.t));
    into.trail = trail.into_iter().rev().take(MAX_TRAIL).rev().collect();
    let mut msgs: Vec<Message> = old.messages.into_iter().chain(into.messages.drain(..)).collect();
    msgs.sort_by(|a, b| a.t.total_cmp(&b.t));
    into.messages = msgs.into_iter().rev().take(MAX_MESSAGES).rev().collect();
    if old.last_seen > into.last_seen {
        into.last_seen = old.last_seen;
    }
}
