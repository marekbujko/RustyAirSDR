// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What the driver knows about each LimeSDR board, from the text
//! `LMS_GetDeviceList` gives ("LimeSDR Mini, media=USB 3.0, module=FT601,
//! addr=24607:1027, serial=1D40CA8B2ED29A"), and the plans that need no
//! library call. Port of `legacy/core/src/source/lime_board.h` and
//! `lime_recal.h`.

/// One board.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Board {
    /// LimeSDR Mini (1.x or 2.x), not the LimeSDR-USB or a LimeNET board.
    pub mini: bool,
    /// Mini 2.x.
    pub v2: bool,
    /// "media=USB 3.0" (a Mini on a USB 2 port says USB 2.0).
    pub usb3: bool,
    /// "LimeSDR Mini", "LimeSDR Mini 2.0", or the library's own name ("LimeSDR-USB").
    pub model: String,
    /// The "serial=" value; may be empty.
    pub serial: String,
}

/// Reads a device list entry.
pub fn board(info: &str) -> Board {
    let head = info.split(',').next().unwrap_or("").trim();
    let low = head.to_lowercase();
    let mini = low.contains("mini");
    // LimeSuite names a Mini 2 "LimeSDR Mini v2.x" (older: "LimeSDR-Mini_v2")
    let v2 = mini && (low.contains("v2") || low.contains("mini 2") || low.contains("mini2"));
    let model = if mini {
        if v2 { "LimeSDR Mini 2.0" } else { "LimeSDR Mini" }.to_owned()
    } else if head.is_empty() {
        "LimeSDR".to_owned()
    } else {
        head.to_owned()
    };
    Board { mini, v2, usb3: !info.to_lowercase().contains("media=usb 2"), model, serial: field(info, "serial").unwrap_or_default() }
}

/// The value of `key=` in a device list entry.
pub fn field(info: &str, key: &str) -> Option<String> {
    info.split(',').find_map(|p| {
        let (k, v) = p.split_once('=')?;
        (k.trim().eq_ignore_ascii_case(key)).then(|| v.trim().to_owned())
    })
}

/// Boards with a reference clock input (CLK IN). The Mini has none.
pub fn has_ext_ref(b: &Board) -> bool {
    !b.mini
}

/// The rates a Mini offers (ADC at 30.72 Msps at most; the lower ones by
/// decimation). Other boards take any rate in the library's range.
pub const MINI_RATES: [f64; 9] = [1e6, 2e6, 4e6, 5e6, 8e6, 10e6, 15e6, 20e6, 30.72e6];

/// What a Mini carries without loss on a USB 2 port (packed 12-bit link).
pub const MINI_USB2_RATE: f64 = 15e6;

/// Top rate of a board.
pub fn max_rate(b: &Board) -> f64 {
    if b.mini { 30.72e6 } else { 61.44e6 }
}

/// Lowest rate of a board.
pub fn min_rate(b: &Board) -> f64 {
    if b.mini { 1e6 } else { 0.1e6 }
}

/// The rate to ask the library for: what the mode wants, within the board's
/// and the library's range (`lib` = 0 when it did not say).
pub fn rate_for(b: &Board, want: f64, lib: (f64, f64)) -> f64 {
    let want = if want > 0.0 { want } else { 10e6 };
    let lo = if lib.0 > 0.0 { lib.0.max(min_rate(b)) } else { min_rate(b) };
    let hi = if lib.1 > lib.0 { lib.1.min(max_rate(b)) } else { max_rate(b) };
    want.clamp(lo, hi.max(lo))
}

/// Where the receive input changes: the Mini's LNAW below 1.7 GHz and LNAH
/// above (its LNAL is not wired); the LimeSDR-USB: LNAL below 1.5 GHz.
pub fn crossover(b: &Board) -> f64 {
    if b.mini { 1.7e9 } else { 1.5e9 }
}

/// The index to pick in the antenna list for a frequency, None = none usable.
/// Names match exactly, so "LNAL_NC" is never taken; LNAW is the fallback.
pub fn auto_antenna(b: &Board, hz: f64, names: &[String]) -> Option<usize> {
    let x = crossover(b);
    let mut pick = None;
    let mut wide = None;
    for (i, n) in names.iter().enumerate() {
        if hz < x && n == "LNAL" {
            pick = Some(i);
        }
        if hz >= x && n == "LNAH" {
            pick = Some(i);
        }
        if n == "LNAW" {
            wide = Some(i);
        }
    }
    pick.or(wide)
}

/// The inputs a user may pick, one radio list entry each.
pub fn ports(b: &Board) -> &'static [&'static str] {
    if b.mini { &["LNAW", "LNAH"] } else { &["LNAL", "LNAH", "LNAW"] }
}

/// HF below the LO's range (the Mini's LMS7002M tunes from about 10 MHz):
/// the LO goes up to where it reaches, at least a quarter of the rate above
/// the wanted frequency, and the chip's NCO moves the wanted one to baseband.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NcoPlan {
    pub nco: bool,
    pub lo_hz: f64,
    pub nco_hz: f64,
}

pub fn hf_plan(f: f64, min_lo: f64, rate: f64) -> NcoPlan {
    let none = NcoPlan { nco: false, lo_hz: f, nco_hz: 0.0 };
    if min_lo <= 0.0 || f >= min_lo || rate <= 0.0 {
        return none;
    }
    let lo = min_lo.max(f + 0.25 * rate).min(f + 1.9 * rate);
    if lo < min_lo {
        return none;
    }
    NcoPlan { nco: true, lo_hz: lo, nco_hz: lo - f }
}

/// After a retune, is a new DC / IQ calibration due? The one from the start
/// holds near that frequency only, and differs between inputs. A scanner's
/// hops recalibrate only across the input crossover.
pub fn recal_needed(f: f64, cal_lo: f64, crossover: f64, scan: bool) -> bool {
    if cal_lo <= 0.0 {
        return false;
    }
    let across = (f >= crossover) != (cal_lo >= crossover);
    if scan {
        return across;
    }
    (f - cal_lo).abs() > 0.1 * cal_lo || across
}

/// The library's FIFO between its USB thread and ours: about 0.1 s, a power
/// of two, 1 to 8 Msamples.
pub fn fifo_size(rate: f64) -> u32 {
    let mut f: u32 = 1 << 20;
    while f < 8 << 20 && f64::from(f) < rate * 0.1 {
        f *= 2;
    }
    f
}

/// The frequency to ask for so that the radio, whose clock is `ppm` off,
/// lands on `hz`.
pub fn ppm_corrected(hz: f64, ppm: f64) -> f64 {
    if ppm == 0.0 { hz } else { hz / (1.0 + ppm * 1e-6) }
}

/// What to add when the radio is found but does not open: gateware or
/// firmware that does not match the library, or the wrong Windows driver.
pub fn open_hint(b: &Board, windows: bool) -> String {
    let mut s = String::from(
        ". If it is plugged in, its gateware or firmware may not match this LimeSuite library: \
         run \"LimeUtil --update\" (limeDevice --update with LimeSuiteNG) to load the matching images",
    );
    if b.mini && windows {
        s.push_str(
            ". On Windows the LimeSDR Mini needs FTDI's FT60x USB 3 driver (Windows Update or ftdichip.com), \
             not a WinUSB driver from Zadig",
        );
    } else if windows {
        s.push_str(". On Windows the LimeSuite USB driver must be installed");
    }
    s
}
