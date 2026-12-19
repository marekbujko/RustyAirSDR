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
use serde::{Deserialize, Serialize};

#[path = "band_scan_bands.rs"]
mod bands;
pub use bands::{ScanBand, bands_for, locale_country, supports};

/// A service of a multiplex.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Service {
    pub name: String,
    /// The DAB SId (hex) or the DVB service id; what the mode's "service" setting takes.
    pub id: String,
    /// "DAB+, 96 kbit/s" or "TV".
    pub info: String,
}

/// A channel where the receiver found a multiplex.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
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
    /// The scan finished: tune to this multiplex (centre on it, no offset).
    Done(f64),
    /// The scan was stopped or found nothing: back to the tuning of before (centre and offset).
    Restore {
        center: f64,
        offset: f64,
    },
}

/// What a scan's results belong to: the mode, the radio and the band it scanned. The list and its Play / Tune
/// buttons are shown only while the app is on the same three.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Scope {
    pub mode: String,
    /// The radio ([`source_key`] of the app).
    pub source: String,
    /// The band's [`ScanBand::title`].
    pub band: String,
}

/// What the scan sees of the app this frame.
pub struct Input<'a> {
    /// The mode of the running receiver ("" when none).
    pub mode: &'a str,
    /// The radio picked now (as in [`Scope::source`]).
    pub source: &'a str,
    pub running: bool,
    /// The centre and the offset the radio is on (from the engine).
    pub center: f64,
    pub offset: f64,
    /// The centre and the offset the app asks for now: the scan's own, unless the user tuned.
    pub want_center: f64,
    pub want_offset: f64,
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

/// After the radio is on the channel: its status of the channel before is not counted. (Decodes are counted from the
/// frame after the one that showed the radio on the channel: the engine resets the receiver and drops the waiting
/// samples when it retunes, so every decode after that is of the new channel. DAB announces its names once, so a
/// name in the first 400 ms must not be lost.)
const SETTLE_S: f64 = 0.4;
/// The app's tuning further than this from the channel the scan asked for: the user tuned away.
const TOOK_OVER_HZ: f64 = 1e3;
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

/// The last scan's results, kept in the settings so that a restart keeps
/// the multiplex list.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedScan {
    pub scope: Scope,
    pub found: Vec<Found>,
}

/// The state of the Band scan tab (the results are saved: [`SavedScan`]).
#[derive(Debug, Default)]
pub struct BandScan {
    /// The band picked in the list (index into `bands`).
    pub band: usize,
    bands: Vec<ScanBand>,
    bands_mode: String,
    scan_channels: Vec<(String, f64)>,
    visit: Option<Visit>,
    /// The centre and the offset before the scan.
    return_to: (f64, f64),
    /// What `found` belongs to (set at the start of a scan).
    scope: Scope,
    /// The multiplexes found; see [`BandScan::results`] for the ones to show.
    pub found: Vec<Found>,
    pub note: String,
    /// Phone layout: finger-sized buttons.
    pub phone: bool,
}

impl BandScan {
    /// The results to save.
    pub fn saved(&self) -> SavedScan {
        SavedScan { scope: self.scope.clone(), found: self.found.clone() }
    }

    /// The results of a scan before the app started.
    pub fn restore(&mut self, saved: SavedScan) {
        (self.scope, self.found) = (saved.scope, saved.found);
    }

    /// The bands of `mode` (read from the band plans once per mode).
    pub fn bands(&mut self, mode: &str) -> &[ScanBand] {
        if self.bands_mode != mode {
            self.bands = bands_for(mode, &locale_country());
            self.bands_mode = mode.to_owned();
            // back in the mode of the last scan: its band again, so its results show
            self.band = if self.scope.mode == mode {
                let b = &self.scope.band;
                self.bands.iter().position(|x| x.title() == *b).unwrap_or(0)
            } else {
                0
            };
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

    /// The title of the band picked now for `mode`, or "".
    fn picked_title(&mut self, mode: &str) -> String {
        self.bands(mode);
        self.bands
            .get(self.band)
            .map(ScanBand::title)
            .unwrap_or_default()
    }

    /// The results to show while the app is on `mode` and `source` with the band picked now: those of the last scan
    /// when it was of the same mode, radio and band, else none (and the scope they belong to, to say so).
    pub fn results(&mut self, mode: &str, source: &str) -> Result<&[Found], &Scope> {
        let band = self.picked_title(mode);
        let s = &self.scope;
        if self.found.is_empty() || (s.mode == mode && s.source == source && s.band == band) {
            Ok(&self.found)
        } else {
            Err(&self.scope)
        }
    }

    /// Start on the picked band of `mode` with the radio `source`; the radio is at `center` + `offset` now (it goes
    /// back there when the scan is stopped or finds nothing).
    pub fn start(
        &mut self,
        mode: &str,
        source: &str,
        (center, offset): (f64, f64),
        now: f64,
    ) -> Option<Action> {
        self.bands(mode);
        let band = self.bands.get(self.band)?.clone();
        let first = band.channels.first()?.1;
        self.scope = Scope {
            mode: mode.to_owned(),
            source: source.to_owned(),
            band: band.title(),
        };
        self.scan_channels = band.channels;
        self.return_to = (center, offset);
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

    /// Stop now (the user's Stop, or the radio stopped): the radio goes back to where it was, centre and offset.
    pub fn stop(&mut self, why: &str) -> Option<Action> {
        self.visit.take()?;
        self.note = why.to_owned();
        let (center, offset) = self.return_to;
        Some(Action::Restore { center, offset })
    }

    /// Stop without touching the tuning: the user took over (picked another mode or radio, or tuned).
    pub fn cancel(&mut self, why: &str) -> Option<Action> {
        self.visit.take()?;
        self.note = why.to_owned();
        None
    }

    /// The band is done: the radio goes to the first multiplex found, else back to where it was.
    fn finish(&mut self, why: &str) -> Option<Action> {
        let first = self.found.first().map(|f| f.hz);
        let back = self.stop(why);
        first.map(Action::Done).or(back)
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
        if inp.mode != self.scope.mode {
            return self.cancel("Stopped: the mode changed.");
        }
        if inp.source != self.scope.source {
            return self.cancel("Stopped: another radio was picked.");
        }
        let (label, hz) = self.scan_channels[v.idx].clone();
        let on = (inp.center + inp.offset - hz).abs() < 25e3;
        if (inp.want_center + inp.want_offset - hz).abs() > TOOK_OVER_HZ
            || (v.t_on.is_some() && !on)
        {
            // the user (or anything else) tuned the radio during the visit: what comes now is not of this channel
            return self.cancel("Stopped: the radio was tuned away from the band scan.");
        }
        let t_on = match v.t_on {
            Some(t) => t,
            None if on => {
                // the decodes of this frame may be from before the retune: from the next frame on, all count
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
        let f = &mut v.found;
        for d in inp.decodes.iter().filter(|d| d.mode.0 == self.scope.mode) {
            if take_decode(f, d) {
                v.last_new = inp.now;
            }
        }
        if inp.now - t_on < SETTLE_S {
            return None;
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
        let d = dwell(&self.scope.mode);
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
                self.finish(&why)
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
        // compared as stored (trimmed): a padded label repeated is nothing new
        let name = name.trim();
        let new = f.name != name;
        f.name = name.to_owned();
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
