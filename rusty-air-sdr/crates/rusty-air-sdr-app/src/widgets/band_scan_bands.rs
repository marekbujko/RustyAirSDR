// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The bands a Band scan can step through: the channels of the DAB and DVB-T bands of the built-in band plans.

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
