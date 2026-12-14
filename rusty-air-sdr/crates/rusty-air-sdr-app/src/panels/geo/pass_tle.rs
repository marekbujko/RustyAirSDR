// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Download of the elements from Celestrak (OnAir's "Download TLEs from
//! Celestrak" and "Automatic update"). Only Celestrak's public GP lists are
//! asked for; nothing is sent but the request. The automatic update runs at
//! most once a day, and only while the window is open or the schedule has
//! something to take.

use super::*;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

/// The Celestrak groups fetched: the weather satellites, the space stations,
/// the amateur satellites, the CubeSats and the Orbcomm, Globalstar and
/// Iridium constellations (the groups of the window's chips).
pub(super) const SOURCES: &[&str] = &[
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=weather&FORMAT=tle",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=stations&FORMAT=tle",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=amateur&FORMAT=tle",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=cubesat&FORMAT=tle",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=orbcomm&FORMAT=tle",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=globalstar&FORMAT=tle",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=iridium-NEXT&FORMAT=tle",
];
/// The names of those lists, as shown.
pub(super) const NAMES: &[&str] = &["weather", "space stations", "amateur", "CubeSats", "Orbcomm", "Globalstar", "Iridium NEXT"];
const MAX_LIST: u64 = 4_000_000;
const DAY: f64 = 86400.0;
/// A failed automatic download is tried again after this long.
const RETRY: f64 = 3.0 * 3600.0;

/// What a download thread gives back: the text of the lists that came, and
/// how many failed.
type DlResult = (String, usize);

#[derive(Default)]
pub(super) struct TleDownload {
    rx: Option<Receiver<DlResult>>,
}

impl TleDownload {
    pub(super) fn busy(&self) -> bool {
        self.rx.is_some()
    }
}

fn fetch_all() -> DlResult {
    let ua = format!("{}/{} (satellite passes)", rusty_air_sdr_core::FORK_NAME, env!("CARGO_PKG_VERSION"));
    let (mut text, mut failed) = (String::new(), 0);
    for url in SOURCES {
        match rusty_air_sdr_geo::tiles::http_get_limited(url, &ua, Duration::from_secs(60), MAX_LIST) {
            Ok(b) if !passes::parse_tle_text(&String::from_utf8_lossy(&b)).is_empty() => {
                text.push_str(&String::from_utf8_lossy(&b));
                text.push('\n');
            }
            _ => failed += 1,
        }
    }
    (text, failed)
}

impl PassesPanel {
    /// Start a download (the button, or the daily update).
    pub(super) fn start_download(&mut self, now: f64) {
        if self.dl.busy() || cfg!(test) {
            return;
        }
        self.s.tle_try = now;
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new().name("passes-tle".into()).spawn(move || {
            let _ = tx.send(fetch_all());
        });
        match spawned {
            Ok(_) => {
                self.dl.rx = Some(rx);
                self.message = "Downloading the elements from celestrak.org...".into();
            }
            Err(e) => self.message = e.to_string(),
        }
    }

    /// The end of a download, and the daily update. Once a frame.
    pub(super) fn tle_tick(&mut self, wanted: bool, now: f64) {
        if let Some(rx) = &self.dl.rx {
            match rx.try_recv() {
                Ok((text, failed)) => {
                    self.dl.rx = None;
                    if text.is_empty() {
                        self.message = "The download failed (no network, or Celestrak refused).".into();
                    } else {
                        self.s.tle_ok = now;
                        self.merge_text(&text);
                        if failed > 0 {
                            self.message.push_str(&format!(" {failed} of {} lists failed.", SOURCES.len()));
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => self.dl.rx = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let have = !self.sh.borrow().sats.is_empty();
        let ok = if have && self.s.tle_ok > 0.0 { Some(self.s.tle_ok) } else { None };
        let tried = (self.s.tle_try > 0.0).then_some(self.s.tle_try);
        if self.s.auto_tle && wanted && passes::tle_update_due(now, ok, tried, DAY, RETRY) {
            self.start_download(now);
        }
    }

    /// The downloaded lists replace the last download; the elements the user
    /// opened or pasted stay, and the newest epoch of each satellite wins.
    fn merge_text(&mut self, text: &str) {
        self.s.tle_dl = text.chars().take(MAX_LIST as usize).collect();
        let n = passes::parse_tle_text(text).len();
        self.reload();
        self.message = format!("Downloaded the elements of {n} satellites.");
    }
}
