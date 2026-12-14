// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What the Satellite passes window knows about satellites (port of the
//! tables of OnAir's `passes_ui.cpp`): the groups with their colours, the
//! downlinks of the weather satellites, the ISS and a few amateur ones, the
//! Orbcomm / Globalstar / Iridium constellations by name, what a pass
//! gives, the 1 to 5 rating of a pass (`wxsat_pass.h`), and the sun for the
//! day and night of the map (`ham_ops.cpp`).

use egui::Color32;

/// A group of satellites: a chip that shows or hides it, a colour, and a
/// priority in the schedule.
pub(super) const GROUPS: [&str; 7] = ["Weather", "ISS", "Orbcomm", "Amateur", "Globalstar", "CubeSat", "Iridium"];
pub(super) const WEATHER: usize = 0;
pub(super) const ISS: usize = 1;
pub(super) const ORBCOMM: usize = 2;
pub(super) const AMATEUR: usize = 3;
pub(super) const GLOBALSTAR: usize = 4;
pub(super) const CUBESAT: usize = 5;
pub(super) const IRIDIUM: usize = 6;

pub(super) fn group_colour(g: usize) -> Color32 {
    const C: [(u8, u8, u8); 7] = [(92, 173, 235), (242, 184, 82), (168, 168, 178), (115, 204, 122), (204, 128, 204), (115, 204, 204), (235, 128, 107)];
    let (r, g2, b) = C[g.min(6)];
    Color32::from_rgb(r, g2, b)
}

/// One downlink of a satellite.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Link {
    pub hz: f64,
    /// The receiver mode set at the rise ("" keeps the mode).
    pub mode: &'static str,
    /// Shown: "APT", "LRPT", "FM voice".
    pub label: &'static str,
    /// What a pass gives.
    pub yields: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct SatInfo {
    pub group: usize,
    /// Off the air for good (hidden unless asked for).
    pub retired: bool,
    pub links: Vec<Link>,
}

struct Known {
    norad: u64,
    mhz: f64,
    mode: &'static str,
    label: &'static str,
    yields: &'static str,
    group: usize,
    retired: bool,
}

const fn k(norad: u64, mhz: f64, mode: &'static str, label: &'static str, yields: &'static str, group: usize, retired: bool) -> Known {
    Known { norad, mhz, mode, label, yields, group, retired }
}

const PIC2: &str = "Picture (two channels)";
const PIC3: &str = "Picture (three channels)";
const HRPT: &str = "High-resolution picture";
const IQ: &str = "IQ recording only";

/// OnAir's list (NOAA 15, 18 and 19 were decommissioned in 2025: kept for old recordings, hidden by default).
const KNOWN: &[Known] = &[
    k(25338, 137.620, "noaa_apt", "APT", PIC2, WEATHER, true),
    k(28654, 137.9125, "noaa_apt", "APT", PIC2, WEATHER, true),
    k(33591, 137.100, "noaa_apt", "APT", PIC2, WEATHER, true),
    k(25338, 137.350, "noaa_dsb", "DSB", "Instrument data", WEATHER, true),
    k(28654, 137.350, "noaa_dsb", "DSB", "Instrument data", WEATHER, true),
    k(33591, 137.770, "noaa_dsb", "DSB", "Instrument data", WEATHER, true),
    k(25338, 1702.5, "noaa_hrpt", "HRPT", HRPT, WEATHER, true),
    k(28654, 1707.0, "noaa_hrpt", "HRPT", HRPT, WEATHER, true),
    k(33591, 1698.0, "noaa_hrpt", "HRPT", HRPT, WEATHER, true),
    k(57166, 137.900, "meteor_m_lrpt", "LRPT", PIC3, WEATHER, false),
    k(59051, 137.900, "meteor_m_lrpt", "LRPT", PIC3, WEATHER, false),
    k(57166, 1700.0, "meteor_hrpt", "HRPT", HRPT, WEATHER, false),
    k(59051, 1700.0, "meteor_hrpt", "HRPT", HRPT, WEATHER, false),
    k(47719, 1703.0, "arktika_m_rdas", "GGAK", "Space-weather telemetry", WEATHER, false),
    k(58584, 1703.0, "arktika_m_rdas", "GGAK", "Space-weather telemetry", WEATHER, false),
    k(60543, 1707.0, "", "L-band", "Microwave scans", WEATHER, false),
    k(38771, 465.9875, "argos", "Argos downlink", "Platform messages", WEATHER, false),
    k(43689, 465.9875, "argos", "Argos downlink", "Platform messages", WEATHER, false),
    k(57167, 435.870, "cubesat_telemetry", "9k6 FSK", "Telemetry frames", AMATEUR, false),
    k(61785, 436.200, "cubesat_telemetry", "9k6 FSK", "Telemetry frames", AMATEUR, false),
    k(61782, 437.730, "cubesat_telemetry", "9k6 FSK", "Telemetry frames", AMATEUR, false),
    k(61749, 436.870, "cubesat_telemetry", "9k6 FSK", "Telemetry frames", AMATEUR, false),
    k(61746, 436.835, "cubesat_telemetry", "9k6 FSK", "Telemetry frames", AMATEUR, false),
    k(61755, 435.430, "cubesat_telemetry", "9k6 FSK", "Telemetry frames", AMATEUR, false),
    k(56211, 435.200, "cubesat_telemetry", "2k4 FSK", "Telemetry frames", AMATEUR, false),
    k(25544, 145.800, "nfm", "FM voice", "Voice", ISS, false),
    k(25544, 145.825, "aprs", "APRS", "APRS packets", ISS, false),
    k(25544, 437.550, "sstv", "SSTV events (UHF)", "Pictures, during announced events", ISS, false),
    k(25544, 437.800, "nfm", "FM repeater", "Voice", ISS, false),
    k(39417, 145.935, "cubesat_telemetry", "BPSK telemetry", "Telemetry frames", AMATEUR, false),
    k(27607, 436.795, "nfm", "FM repeater", "Voice", AMATEUR, false),
    k(44909, 435.640, "usb", "Linear transponder", "Voice and CW", AMATEUR, false),
    k(7530, 145.970, "", "Zombie carrier", IQ, AMATEUR, false),
    k(965, 136.650, "", "Zombie carrier", IQ, AMATEUR, false),
    k(1002, 237.000, "", "Zombie carrier", IQ, AMATEUR, false),
    k(48274, 2224.075, "", "Carrier", IQ, ISS, false),
];

/// What the window knows about a satellite, from its NORAD number and its
/// name (the constellations go by name). None: not one of the listed.
pub(super) fn info(norad: u64, name: &str) -> Option<SatInfo> {
    let mut out: Option<SatInfo> = None;
    for x in KNOWN.iter().filter(|x| x.norad == norad) {
        let l = Link { hz: x.mhz * 1e6, mode: x.mode, label: x.label, yields: x.yields };
        match &mut out {
            Some(s) => {
                s.links.push(l);
                s.retired &= x.retired;
            }
            None => out = Some(SatInfo { group: x.group, retired: x.retired, links: vec![l] }),
        }
    }
    if out.is_some() {
        return out;
    }
    let up = name.to_ascii_uppercase();
    let one = |group, mhz: f64, mode, label, yields| Some(SatInfo { group, retired: false, links: vec![Link { hz: mhz * 1e6, mode, label, yields }] });
    if up.starts_with("ORBCOMM") {
        one(ORBCOMM, 137.25, "orbcomm", "Orbcomm", "Decoded messages")
    } else if up.starts_with("GLOBALSTAR") {
        one(GLOBALSTAR, 1618.25, "globalstar", "Globalstar", "Activity monitor")
    } else if up.starts_with("IRIDIUM") {
        one(IRIDIUM, 1622.0, "iridium", "Iridium", "Iridium bursts")
    } else {
        None
    }
}

/// The bands of an antenna (the "Only what my setup can hear" filter).
pub(super) const ANTENNAS: [&str; 5] = ["Any antenna", "VHF (137-146 MHz)", "UHF (400-470 MHz)", "VHF + UHF", "L-band dish (1.4-1.8 GHz)"];

/// True when an antenna of this choice hears the frequency.
pub(super) fn antenna_hears(choice: usize, hz: f64) -> bool {
    let vhf = (30e6..300e6).contains(&hz);
    let uhf = (300e6..1000e6).contains(&hz);
    let l = (1000e6..2000e6).contains(&hz);
    match choice {
        1 => vhf,
        2 => uhf,
        3 => vhf || uhf,
        4 => l,
        _ => true,
    }
}

/// 1 to 5 stars and why: elevation (5 from 60°, 1 under 15°), the length,
/// and the night for a visible-light picture.
pub(super) fn rate(max_el: f64, dur_sec: f64, sun_el: f64, visible: bool) -> (u8, String) {
    let mut s: u8 = match max_el {
        e if e >= 60.0 => 5,
        e if e >= 40.0 => 4,
        e if e >= 25.0 => 3,
        e if e >= 15.0 => 2,
        _ => 1,
    };
    let mut why = format!("max {max_el:.0}°, {:.0} min", dur_sec / 60.0);
    if max_el < 10.0 {
        s = 1;
        why.push_str("; barely clears your horizon");
    }
    if dur_sec < 120.0 {
        s = 1;
        why.push_str("; too short");
    } else if dur_sec < 360.0 && s > 2 {
        s -= 1;
        why.push_str("; short pass");
    }
    if visible && sun_el < -6.0 {
        s = s.saturating_sub(1).max(1);
        why.push_str("; night: only the infrared channels will show anything");
    }
    (s, why)
}

pub(super) fn stars_word(s: u8) -> &'static str {
    ["poor", "poor", "low", "fair", "good", "excellent"][usize::from(s.min(5))]
}

const D: f64 = std::f64::consts::PI / 180.0;

/// The point under the sun (latitude, longitude east), degrees.
pub(super) fn subsolar(unix: f64) -> (f64, f64) {
    let n = (unix - 946_728_000.0) / 86400.0;
    let l = (280.460 + 0.985_647_4 * n).rem_euclid(360.0);
    let g = (357.528 + 0.985_600_3 * n).rem_euclid(360.0) * D;
    let lam = (l + 1.915 * g.sin() + 0.020 * (2.0 * g).sin()) * D;
    let eps = (23.439 - 0.000_000_4 * n) * D;
    let dec = (eps.sin() * lam.sin()).asin();
    let ra = (eps.cos() * lam.sin()).atan2(lam.cos()) / D;
    let gmst = (280.460_618_37 + 360.985_647_366_29 * n).rem_euclid(360.0);
    (dec / D, (ra - gmst + 540.0).rem_euclid(360.0) - 180.0)
}

/// Elevation of the sun at a place, degrees.
pub(super) fn sun_elevation(lat: f64, lon: f64, unix: f64) -> f64 {
    let (sl, so) = subsolar(unix);
    let s = (lat * D).sin() * (sl * D).sin() + (lat * D).cos() * (sl * D).cos() * ((lon - so) * D).cos();
    s.clamp(-1.0, 1.0).asin() / D
}

/// The day and night line: for each longitude, the latitude where the sun sets.
pub(super) fn terminator(unix: f64, n: usize) -> Vec<(f64, f64)> {
    let (mut sl, so) = subsolar(unix);
    if sl.abs() < 0.01 {
        sl = 0.01f64.copysign(sl);
    }
    (0..=n)
        .map(|i| {
            let lon = -180.0 + 360.0 * i as f64 / n as f64;
            let lat = (-((lon - so) * D).cos() / (sl * D).tan()).atan() / D;
            (lat, lon)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_satellites_and_constellations() {
        let iss = info(25544, "ISS (ZARYA)").unwrap();
        assert_eq!((iss.group, iss.links[0].mode, iss.retired), (ISS, "nfm", false));
        assert!(info(33591, "NOAA 19").unwrap().retired);
        assert_eq!(info(41187, "ORBCOMM FM110").unwrap().group, ORBCOMM);
        assert!(info(1, "SOMETHING").is_none());
        assert!(antenna_hears(3, 437e6) && !antenna_hears(1, 437e6) && antenna_hears(4, 1.7e9));
    }

    #[test]
    fn rating_and_sun() {
        assert_eq!(rate(70.0, 700.0, 30.0, true).0, 5);
        assert_eq!(rate(70.0, 700.0, -20.0, true).0, 4);
        assert_eq!(rate(30.0, 200.0, 30.0, false).0, 2);
        assert_eq!(rate(8.0, 600.0, 30.0, false).0, 1);
        // 2024-06-20 12:00 UTC: the sun near 23.4 N, near the meridian 0
        let (la, lo) = subsolar(1_718_884_800.0);
        assert!((la - 23.4).abs() < 0.3 && lo.abs() < 3.0, "{la} {lo}");
        assert!(sun_elevation(23.4, 0.0, 1_718_884_800.0) > 85.0);
        assert_eq!(terminator(1_718_884_800.0, 36).len(), 37);
    }
}
