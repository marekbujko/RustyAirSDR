// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Band scan tab of the broadcast modes that come in channels (DAB / DAB+ and DVB-T / DVB-T2): the radio steps
//! through the standard channels of a band (from the built-in band plans), the mode's own receiver listens on each,
//! and every channel where it finds a multiplex is listed with its name and services, to tune or play with one tap.
//!
//! The scan is the main receiver of the app: no second radio and no other mode. It needs a radio (a file cannot be
//! retuned). A channel is listened to for a short time; when the receiver finds anything (sync, SNR, a name) it gets
//! longer, until the names stop coming. [`BandScan::step`] has the logic and no UI, so tests drive it with made-up
//! statuses and decodes.

use rusty_air_sdr_core::{Decode, RxStatus};

/// One band that can be scanned: its channels (label, centre in Hz) and their width.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanBand {
    pub name: String,
    pub channels: Vec<(String, f64)>,
    pub width_hz: f64,
    /// ISO codes of the countries whose band plans have the band.
    pub countries: Vec<String>,
}

impl ScanBand {
    /// "UHF TV 470-694 MHz, 28 channels (21-48), 8 MHz".
    pub fn title(&self) -> String {
        let (Some(first), Some(last)) = (self.channels.first(), self.channels.last()) else {
            return self.name.clone();
        };
        let lo = (first.1 - self.width_hz / 2.0) / 1e6;
        let hi = (last.1 + self.width_hz / 2.0) / 1e6;
        format!(
            "{} {lo:.0}-{hi:.0} MHz, {} channels ({}-{}), {:.3} MHz wide",
            self.name,
            self.channels.len(),
            first.0,
            last.0,
            self.width_hz / 1e6
        )
        .replace(".000 MHz wide", " MHz wide")
    }
}

/// The band plan names of the channels that a mode decodes ("DAB / DAB+", "DVB-T"), or None: no band scan.
fn plan_modes(mode: &str) -> Option<&'static [&'static str]> {
    match mode {
        "dab" => Some(&["DAB / DAB+", "DAB"]),
        "dvb" => Some(&["DVB-T2", "DVB-T"]),
        _ => None,
    }
}

/// Does the mode have a Band scan tab?
pub fn supports(mode: &str) -> bool {
    plan_modes(mode).is_some()
}

/// The bands of the built-in band plans with channels of `mode`, each once (the same band is in many plans), the
/// band of the plan of `country` (ISO code, "" = none) first.
pub fn bands_for(mode: &str, country: &str) -> Vec<ScanBand> {
    let Some(names) = plan_modes(mode) else {
        return Vec::new();
    };
    let mut out: Vec<ScanBand> = Vec::new();
    for plan in rusty_air_sdr_store::bandplan::builtin_plans() {
        for b in &plan.bands {
            if !b
                .modes
                .iter()
                .any(|m| names.iter().any(|n| m.eq_ignore_ascii_case(n)))
            {
                continue;
            }
            let channels: Vec<(String, f64)> = b
                .list(200)
                .into_iter()
                .map(|c| (c.label, c.centre_hz))
                .collect();
            if channels.is_empty() {
                continue;
            }
            let width_hz = if b.bandwidth_hz > 0.0 {
                b.bandwidth_hz
            } else {
                b.step_hz
            };
            match out
                .iter_mut()
                .find(|o| o.channels == channels && o.width_hz == width_hz)
            {
                Some(o) => o.countries.extend(plan.countries.iter().cloned()),
                None => out.push(ScanBand {
                    name: b.name.clone(),
                    channels,
                    width_hz,
                    countries: plan.countries.clone(),
                }),
            }
        }
    }
    // first: the UHF band of the user's country, else any band of it, else the longest UHF band (TV is mostly on UHF)
    let cc = country.to_uppercase();
    let here = |b: &ScanBand| !cc.is_empty() && b.countries.contains(&cc);
    let longest_uhf = out
        .iter()
        .enumerate()
        .filter(|(_, b)| b.name.contains("UHF"))
        .max_by_key(|(_, b)| b.channels.len())
        .map(|(i, _)| i);
    if let Some(i) = out
        .iter()
        .position(|b| here(b) && b.name.contains("UHF"))
        .or_else(|| out.iter().position(here))
        .or(longest_uhf)
    {
        let b = out.remove(i);
        out.insert(0, b);
    }
    out
}

/// The country of the locale ("en_GB.UTF-8" -> "GB"), or "".
pub fn locale_country() -> String {
    let loc = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    loc.split(['.', '@'])
        .next()
        .and_then(|l| l.split_once('_'))
        .map(|(_, c)| c.to_uppercase())
        .unwrap_or_default()
}

/// A service of a multiplex.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Service {
    pub name: String,
    /// The DAB SId (hex) or the DVB service id; what the mode's "service" setting takes.
    pub id: String,
    /// "DAB+, 96 kbit/s" or "TV".
    pub info: String,
}

/// A channel where the receiver found a multiplex.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Found {
    pub label: String,
    pub hz: f64,
    /// The ensemble label (DAB) or the signal (DVB: "DVB-T2 32K ..."); empty: sync only.
    pub name: String,
    pub snr_db: Option<f32>,
    /// The receiver's last status text that was not "searching".
    pub status: String,
    pub services: Vec<Service>,
}

/// What the app must do for the scan.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Tune(f64),
    /// The scan ended (finished or stopped): tune here.
    Done(f64),
}

/// What the scan sees of the app this frame.
pub struct Input<'a> {
    /// The mode of the running receiver ("" when none).
    pub mode: &'a str,
    pub running: bool,
    /// The centre the radio is on.
    pub center: f64,
    pub status: &'a RxStatus,
    pub decodes: &'a [Decode],
    /// Seconds (any clock that does not go back).
    pub now: f64,
}

/// How long a channel is listened to, in seconds: with nothing heard, with something heard at most, and the quiet
/// time after the last new name that ends it early.
#[derive(Debug, Clone, Copy)]
pub struct Dwell {
    pub empty: f64,
    pub most: f64,
    pub quiet: f64,
}

pub fn dwell(mode: &str) -> Dwell {
    match mode {
        // DAB: sync in about 0.3 s, the ensemble label in about 1 s, the service labels in a few seconds
        "dab" => Dwell {
            empty: 2.5,
            most: 12.0,
            quiet: 3.0,
        },
        // DVB-T2 frames are up to 250 ms, the search is slower than real time on a slow PC
        _ => Dwell {
            empty: 4.0,
            most: 15.0,
            quiet: 3.0,
        },
    }
}

/// Seconds since the first call: the clock of [`Input::now`] in the app.
pub fn clock() -> f64 {
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T0.get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
}

/// After the radio is on the channel: status and decodes of the channel before are not counted.
const SETTLE_S: f64 = 0.4;
/// A radio that does not get to the channel in this time: the channel is skipped.
const TUNE_TIMEOUT_S: f64 = 4.0;

#[derive(Debug, Clone)]
struct Visit {
    idx: usize,
    t_tune: f64,
    t_on: Option<f64>,
    heard: bool,
    last_new: f64,
    found: Found,
}

/// The state of the Band scan tab (not saved).
#[derive(Debug, Default)]
pub struct BandScan {
    /// The band picked in the list (index into `bands`).
    pub band: usize,
    bands: Vec<ScanBand>,
    bands_mode: String,
    scan_mode: String,
    scan_channels: Vec<(String, f64)>,
    visit: Option<Visit>,
    return_to: f64,
    pub found: Vec<Found>,
    pub note: String,
    /// Phone layout: finger-sized buttons.
    pub phone: bool,
}

impl BandScan {
    /// The bands of `mode` (read from the band plans once per mode).
    pub fn bands(&mut self, mode: &str) -> &[ScanBand] {
        if self.bands_mode != mode {
            self.bands = bands_for(mode, &locale_country());
            self.bands_mode = mode.to_owned();
            self.band = 0;
        }
        &self.bands
    }

    pub fn running(&self) -> bool {
        self.visit.is_some()
    }

    /// (channel now, its label, of how many) while running.
    pub fn progress(&self) -> Option<(usize, &str, f64, usize)> {
        let v = self.visit.as_ref()?;
        let (label, hz) = self.scan_channels.get(v.idx)?;
        Some((v.idx, label.as_str(), *hz, self.scan_channels.len()))
    }

    /// Start on the picked band of `mode`; the radio is at `center` now (it goes back there when nothing is found).
    pub fn start(&mut self, mode: &str, center: f64, now: f64) -> Option<Action> {
        let pick = self.band;
        let band = self.bands(mode).get(pick)?.clone();
        let first = band.channels.first()?.1;
        self.scan_mode = mode.to_owned();
        self.scan_channels = band.channels;
        self.return_to = center;
        self.found.clear();
        self.note.clear();
        self.visit = Some(Visit {
            idx: 0,
            t_tune: now,
            t_on: None,
            heard: false,
            last_new: now,
            found: Found::default(),
        });
        Some(Action::Tune(first))
    }

    /// Stop now; the radio goes to the first multiplex found, else back to where it was.
    pub fn stop(&mut self, why: &str) -> Option<Action> {
        self.visit.take()?;
        self.note = why.to_owned();
        Some(Action::Done(
            self.found.first().map_or(self.return_to, |f| f.hz),
        ))
    }

    /// One frame of the scan.
    pub fn step(&mut self, inp: &Input<'_>) -> Option<Action> {
        let v = self.visit.as_mut()?;
        if !inp.running {
            // a scan started with the radio off waits for it a while
            if v.idx == 0 && v.t_on.is_none() && inp.now - v.t_tune < TUNE_TIMEOUT_S {
                return None;
            }
            return self.stop("Stopped: the radio stopped.");
        }
        if inp.mode != self.scan_mode {
            return self.stop("Stopped: the mode changed.");
        }
        let (label, hz) = self.scan_channels[v.idx].clone();
        let t_on = match v.t_on {
            Some(t) => t,
            None if (inp.center - hz).abs() < 25e3 => {
                v.t_on = Some(inp.now);
                v.last_new = inp.now;
                return None;
            }
            None if inp.now - v.t_tune > TUNE_TIMEOUT_S => {
                self.note = format!("The radio did not tune to {label}: skipped.");
                return self.next(inp.now);
            }
            None => return None,
        };
        if inp.now - t_on < SETTLE_S {
            return None;
        }
        let f = &mut v.found;
        for d in inp.decodes.iter().filter(|d| d.mode.0 == self.scan_mode) {
            if take_decode(f, d) {
                v.last_new = inp.now;
            }
        }
        let st = inp.status;
        if st.locked || st.snr_db.is_some() {
            v.heard = true;
            f.snr_db = Some(
                f.snr_db
                    .unwrap_or(f32::MIN)
                    .max(st.snr_db.unwrap_or(f32::MIN)),
            )
            .filter(|s| *s > f32::MIN);
        }
        if !st.text.is_empty() && !st.text.to_lowercase().contains("searching") {
            v.heard = true;
            f.status = st.text.clone();
        }
        let d = dwell(&self.scan_mode);
        let t = inp.now - t_on - SETTLE_S;
        let something = v.heard || !f.name.is_empty();
        let done = if something {
            t >= d.most || (!f.name.is_empty() && t >= d.empty && inp.now - v.last_new >= d.quiet)
        } else {
            t >= d.empty
        };
        if !done {
            return None;
        }
        let mut found = std::mem::take(&mut v.found);
        if something
            && (!found.name.is_empty() || found.snr_db.is_some() || !found.services.is_empty())
        {
            (found.label, found.hz) = (label, hz);
            self.keep(found);
        }
        self.next(inp.now)
    }

    /// A multiplex heard on two neighbouring channels (DAB 10A and 10N) is listed once, on the better one.
    fn keep(&mut self, f: Found) {
        let same = |o: &Found| !f.name.is_empty() && o.name == f.name && (o.hz - f.hz).abs() < 1e6;
        match self.found.iter().position(same) {
            Some(i) if f.snr_db.unwrap_or(f32::MIN) > self.found[i].snr_db.unwrap_or(f32::MIN) => {
                self.found[i] = f
            }
            Some(_) => {}
            None => self.found.push(f),
        }
    }

    fn next(&mut self, now: f64) -> Option<Action> {
        let v = self.visit.as_mut()?;
        v.idx += 1;
        match self.scan_channels.get(v.idx) {
            Some(&(_, hz)) => {
                (v.t_tune, v.t_on, v.heard, v.found) = (now, None, false, Found::default());
                Some(Action::Tune(hz))
            }
            None => {
                let n = self.found.len();
                let why = match n {
                    0 => {
                        "Done: nothing found. Check the antenna and the gain, or try another band."
                            .to_owned()
                    }
                    1 => "Done: 1 multiplex found.".to_owned(),
                    _ => format!("Done: {n} multiplexes found."),
                };
                self.stop(&why)
            }
        }
    }
}

/// Take a decode of the receiver into `f`; true when it brought something new.
fn take_decode(f: &mut Found, d: &Decode) -> bool {
    let field = |k: &str| {
        d.fields
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    if let Some(name) = d
        .summary
        .strip_prefix("Ensemble ")
        .or_else(|| d.summary.strip_prefix("Signal: "))
    {
        let new = f.name != name;
        f.name = name.trim().to_owned();
        return new;
    }
    let Some(rest) = d.summary.strip_prefix("Service ") else {
        return false;
    };
    // DAB: "Service <label>" with SId; DVB: "Service <id>: <name> (<type>)" with service_id and name
    let (id, name) = match field("SId").as_str() {
        "" => (field("service_id"), field("name")),
        sid => (sid.to_owned(), rest.trim().to_owned()),
    };
    if name.is_empty() {
        return false;
    }
    let info = [field("type"), field("bit rate")]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let s = Service { name, id, info };
    let full = f.services.len() >= 256;
    match f
        .services
        .iter_mut()
        .find(|o| o.id == s.id && !s.id.is_empty())
    {
        Some(o) if *o == s => false,
        Some(o) => {
            *o = s;
            true
        }
        None if !full => {
            f.services.push(s);
            true
        }
        None => false,
    }
}

#[path = "band_scan_ui.rs"]
mod ui;
pub use ui::UiAction;

#[cfg(test)]
#[path = "band_scan_tests.rs"]
mod tests;
