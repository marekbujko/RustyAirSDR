// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The parts of the SoapySDR driver that need no library: rate choice, the
//! gain split, which gain elements are amplifiers, which modules are left
//! out, list names and the argument text. Port of
//! `legacy/core/src/source/soapy_logic.h`.

use crate::ffi::Range;

/// A value forced into a range and onto its step grid.
pub fn clamp_to(v: f64, r: &Range) -> f64 {
    let mut c = v.clamp(r.minimum, r.maximum.max(r.minimum));
    if r.step > 0.0 && c > r.minimum {
        c = r.minimum + ((c - r.minimum) / r.step).round() * r.step;
        if c > r.maximum {
            c = r.minimum + ((r.maximum - r.minimum) / r.step + 1e-9).floor() * r.step;
        }
    }
    c
}

/// The rate to ask for: `want` when the radio offers it (within 1 Hz), else
/// the slowest offered rate above it (a slower one cuts the channel), else
/// the fastest. An empty table gives `want`.
pub fn choose_rate(table: &[Range], want: f64) -> f64 {
    if table.is_empty() {
        return want;
    }
    let (mut above, mut fastest) = (0.0f64, 0.0f64);
    for s in table {
        if (s.minimum - 1.0..=s.maximum + 1.0).contains(&want)
            && (clamp_to(want, s) - want).abs() <= 1.0
        {
            return want;
        }
        let mut c = want.clamp(s.minimum, s.maximum.max(s.minimum));
        if s.step > 0.0 && c > s.minimum {
            c = s.minimum + ((c - s.minimum) / s.step - 1e-9).ceil() * s.step;
            if c > s.maximum {
                c = s.minimum + ((s.maximum - s.minimum) / s.step + 1e-9).floor() * s.step;
            }
        }
        fastest = fastest.max(c);
        if c >= want - 1.0 && (above == 0.0 || c < above) {
            above = c;
        }
    }
    if above > 0.0 { above } else { fastest }
}

/// The offered analogue bandwidth nearest `want`; None when none is offered.
pub fn choose_bandwidth(table: &[Range], want: f64) -> Option<f64> {
    table
        .iter()
        .map(|s| clamp_to(want, s))
        .filter(|c| *c > 0.0)
        .min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()))
}

/// A gain element that is an RF amplifier (HackRF "AMP", a "PREAMP"): only
/// the user's own switch, or `amp=on` in the arguments, turns it on. The
/// overall gain, the stage sliders and the automatic gain leave it alone.
pub fn is_amp(element: &str) -> bool {
    let u = element.to_ascii_uppercase().replace([' ', '_', '-'], "");
    u == "AMP" || u == "RFAMP" || u == "AMPRF" || u.contains("PREAMP")
}

/// A gain element that is a gain reduction ("IFGR", "RFGR" of SoapySDRPlay):
/// more is less.
pub fn is_reduction(element: &str) -> bool {
    let u = element.to_ascii_uppercase();
    u.len() >= 3 && u.ends_with("GR")
}

/// One gain element of the radio.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub name: String,
    pub range: Range,
}

/// The overall gain range of the elements the overall gain drives: 0 to
/// the sum of their spans (amplifiers left out).
pub fn overall_span(elements: &[Element]) -> f64 {
    elements
        .iter()
        .filter(|e| !is_amp(&e.name))
        .map(|e| (e.range.maximum - e.range.minimum).max(0.0))
        .sum()
}

/// The overall gain `db` (0..[`overall_span`]) spread over the elements in
/// the same proportion, so no stage is left at its top while another is at
/// its bottom (Soapy's own setGain fills them in order, which leaves the
/// first at full gain and overloads radios). Reductions are turned around.
/// Amplifiers are not in the result.
pub fn split(elements: &[Element], db: f64) -> Vec<(String, f64)> {
    let span = overall_span(elements);
    let t = if span > 0.0 {
        (db / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    elements
        .iter()
        .filter(|e| !is_amp(&e.name))
        .map(|e| {
            let r = &e.range;
            let v = if is_reduction(&e.name) {
                r.maximum - t * (r.maximum - r.minimum)
            } else {
                r.minimum + t * (r.maximum - r.minimum)
            };
            (e.name.clone(), clamp_to(v, r))
        })
        .collect()
}

/// The Soapy driver keys of radios this program also drives itself: listed
/// as an alternative ("via SoapySDR"), after the program's own entry.
pub fn native_alternative(driver: &str) -> bool {
    matches!(
        driver,
        "hackrf"
            | "rtlsdr"
            | "airspy"
            | "airspyhf"
            | "sdrplay"
            | "rtltcp"
            | "spyserver"
            | "hermes"
            | "hpsdr"
    )
}

/// Drivers whose entries are not listed: "miri" lists an SDRplay radio as a
/// bare Mirics chip (opening it detaches the kernel driver and can hang the
/// radio), "audio" lists sound cards. Both have their own drivers here.
pub fn hidden(driver: &str) -> bool {
    matches!(driver, "miri" | "audio")
}

/// Why a module file is unloaded, or None to keep it. SoapySDRPlay calls
/// SDRplay's API through a pointer that is null when that library is
/// missing, which crashed programs while listing radios (OnAir issue 646);
/// the miri and audio modules are never used (see [`hidden`]).
pub fn module_unwanted(path: &str, sdrplay_api: bool) -> Option<&'static str> {
    let base = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    if base.contains("sdrplaysupport") && !sdrplay_api {
        return Some("the SDRplay API is not installed (this module crashes without it)");
    }
    if base.contains("mirisupport") {
        return Some("SDRplay / Mirics radios have their own driver here");
    }
    if base.contains("audiosupport") {
        return Some("sound cards have their own driver here");
    }
    None
}

/// True when SDRplay's API library can be loaded.
pub fn sdrplay_api_present() -> bool {
    let names: &[&str] = if cfg!(windows) {
        &[
            "C:\\Program Files\\SDRplay\\API\\x64\\sdrplay_api.dll",
            "sdrplay_api.dll",
        ]
    } else {
        &[
            "libsdrplay_api.so.3",
            "/usr/local/lib/libsdrplay_api.so.3",
            "/usr/local/lib/libsdrplay_api.so",
            "/opt/homebrew/lib/libsdrplay_api.so.3",
        ]
    };
    names.iter().any(|n| {
        // SAFETY: loads and at once unloads SDRplay's library, as SoapySDRPlay would
        unsafe { libloading::Library::new(*n) }.is_ok()
    })
}

/// The keys of the argument text that are this driver's own options; all
/// the others go to SoapySDR as device arguments.
pub const OWN_KEYS: [&str; 9] = [
    "rate", "gain", "freq", "ppm", "antenna", "bias", "amp", "channel", "bw",
];

/// Splits the argument text into SoapySDR's device arguments (keys keep
/// their case) and this driver's options (keys in lower case).
pub fn split_args(text: &str) -> (String, Vec<(String, String)>) {
    let mut dev = Vec::new();
    let mut own = Vec::new();
    for part in text.split([',', ';']) {
        let part = part.trim();
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        if OWN_KEYS.contains(&k.to_ascii_lowercase().as_str()) {
            own.push((k.to_ascii_lowercase(), v.to_owned()));
        } else if !k.is_empty() {
            dev.push(format!("{k}={v}"));
        }
    }
    (dev.join(","), own)
}

/// The argument text that opens a found radio: its keys and values but the
/// label (a name only), and none that the text cannot carry.
pub fn args_of(found: &[(String, String)]) -> String {
    found
        .iter()
        .filter(|(k, v)| {
            k != "label" && !k.is_empty() && !k.contains([',', ';', '=']) && !v.contains([',', ';'])
        })
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// The name in the list: the module's label, else the driver and serial.
pub fn name_of(found: &[(String, String)]) -> String {
    let get = |k: &str| found.iter().find(|p| p.0 == k).map_or("", |p| p.1.as_str());
    let (label, driver, serial) = (get("label"), get("driver"), get("serial"));
    let base = if !label.is_empty() {
        label.to_owned()
    } else if serial.is_empty() {
        driver.to_owned()
    } else {
        format!("{driver} {serial}")
    };
    if native_alternative(driver) {
        format!("{base} via SoapySDR")
    } else {
        format!("{base} (SoapySDR)")
    }
}

/// Later radios with the same name get " (2)", " (3)".
pub fn unique_names(names: &mut [String]) {
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for n in names.iter_mut() {
        let c = seen.entry(n.clone()).or_default();
        *c += 1;
        if *c > 1 {
            *n = format!("{n} ({c})");
        }
    }
}

/// How a gain element is named on its slider: the driver's own name kept
/// in brackets, so it can be matched to the driver's documentation.
pub fn stage_label(element: &str) -> String {
    let known = match element.to_ascii_uppercase().as_str() {
        "LNA" => "Low-noise amplifier",
        "VGA" => "Variable-gain amplifier",
        "TIA" => "Transimpedance amplifier",
        "PGA" => "Programmable-gain amplifier",
        "RF" => "RF gain",
        "IF" => "IF gain",
        "BB" => "Baseband gain",
        "MIX" | "MIXER" => "Mixer gain",
        "ATT" => "Attenuator",
        "IFGR" => "IF gain reduction (more = less gain)",
        "RFGR" => "RF gain reduction, LNA state (more = less gain)",
        "LNAG" => "LNA gain",
        "TUNER" => "Tuner gain",
        _ => return format!("Gain stage {element}"),
    };
    format!("{known} ({element})")
}

/// A plain explanation for a driver's "busy" errors.
pub fn busy_hint(what: &str) -> Option<&'static str> {
    let l = what.to_ascii_lowercase();
    [
        "busy",
        "in use",
        "claim",
        "resource temporarily",
        "already open",
        "access denied",
    ]
    .iter()
    .any(|k| l.contains(k))
    .then_some("the radio is in use by another program: close it and start again")
}

#[cfg(test)]
mod tests;
