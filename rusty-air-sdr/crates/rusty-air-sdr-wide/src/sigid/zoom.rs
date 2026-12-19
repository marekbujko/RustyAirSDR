// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A narrow channel looked at on its own ([`super::identify_at`]): an SSB
//! or CW receiver's passband, a click on an HF signal.

use super::signal::explain_carrier;
use super::*;

/// A channel at most this wide is looked at on its own ([`identify_at`]).
pub(super) const ZOOM_MAX_WIDTH: f64 = 40e3;
/// The lowest rate it is brought to: room beside an SSB channel for the
/// noise floor, and for the decoders of the HF modes (12 and 48 kS/s).
pub(super) const ZOOM_MIN_RATE: f64 = 24e3;

/// [`identify_at`] of a narrow channel: `x` brought to `zr` around `hz`,
/// the strongest signal that reaches into the channel named.
pub(super) fn zoom_at(
    x: &[Complex32],
    fs: f64,
    rf_hz: f64,
    hz: f64,
    width_hz: f64,
    zr: f64,
) -> (Region, IdResult) {
    let z = baseband(x, fs, hz, zr);
    let half = 0.5 * width_hz;
    let inside = |r: &&Region| r.hi_hz > -half && r.lo_hz < half;
    let regs = find_regions(&z, zr, 64, 6.0);
    let fine = regs
        .iter()
        .filter(inside)
        .max_by(|a, b| a.power_db.total_cmp(&b.power_db))
        .copied()
        .unwrap_or(Region {
            lo_hz: -half,
            hi_hz: half,
            bw_hz: width_hz,
            ..Region::default()
        });
    // the other tone of an FSK pair with a wide shift (RTTY 450 / 850 Hz)
    // stands apart in fine bins: the two are one signal
    let partner = fsk_partner(&z, zr, &fine, &regs);
    let reg = match partner {
        Some(b) => join(&fine, &b),
        None => fine,
    };
    if partner.is_none() {
        // in fine bins speech falls apart into its harmonics and AM into
        // its carrier and sidebands: in bins of 40 Hz they are one signal
        // again, where its pieces come and go together (a row of FT8 or
        // CW signals side by side is keyed each on its own)
        let spans = psd(&z, zr, COARSE_BIN).span_regions(6.0);
        let coarse = joined(spans.clone(), COARSE_GAP)
            .into_iter()
            .filter(|r| r.hi_hz > -half && r.lo_hz < half)
            .filter(|r| r.lo_hz <= reg.centre_hz && r.hi_hz >= reg.centre_hz)
            .max_by(|a, b| a.power_db.total_cmp(&b.power_db));
        if std::env::var("SIGID_ZOOM").is_ok() {
            eprintln!("zoom: half {half:.0} fine {:.0}..{:.0} coarse {:?} one {:?}", reg.lo_hz, reg.hi_hz, coarse.map(|c| (c.lo_hz as i64, c.hi_hz as i64)), coarse.map(|c| one_signal(&z, zr, &c, &reg, &regs)));
        }
        if let Some(c) = coarse
            && c.bw_hz >= (2.0 * reg.bw_hz).max(WIDE_ONE)
            && one_signal(&z, zr, &c, &reg, &regs)
        {
            let rc = name_in(&z, zr, rf_hz, hz, &c, true, fs);
            return (moved(&c, hz), rc);
        }
        // a voice channel (SSB, AM) tuned by the user: all of it that is
        // over the noise, where its pieces come and go together
        if let Some(u) = channel_union(&spans, half)
            && width_hz >= VOICE_CHANNEL
            && u.bw_hz >= (3.0 * reg.bw_hz).max(WIDE_ONE)
            && one_signal(&z, zr, &u, &reg, &regs)
        {
            let ru = name_in(&z, zr, rf_hz, hz, &u, true, fs);
            return (moved(&u, hz), ru);
        }
    }
    let r = name_in(&z, zr, rf_hz, hz, &reg, partner.is_some(), fs);
    (moved(&reg, hz), r)
}

/// Regions closer than `gap` Hz as one (the formants of a voice are
/// hundreds of Hz apart, with little between them in a weak signal).
fn joined(mut v: Vec<Region>, gap: f64) -> Vec<Region> {
    v.sort_by(|a, b| a.lo_hz.total_cmp(&b.lo_hz));
    let mut out: Vec<Region> = Vec::new();
    for r in v {
        match out.last_mut() {
            Some(l) if r.lo_hz - l.hi_hz <= gap => *l = join(l, &r),
            _ => out.push(r),
        }
    }
    out
}

/// The regions in the channel `-half..half` as one, cut to the channel.
fn channel_union(spans: &[Region], half: f64) -> Option<Region> {
    let mut v = spans.iter().filter(|r| r.hi_hz > -half && r.lo_hz < half);
    let first = *v.next()?;
    let mut u = v.fold(first, |a, r| join(&a, r));
    u.lo_hz = u.lo_hz.max(-half);
    u.hi_hz = u.hi_hz.min(half);
    u.bw_hz = u.hi_hz - u.lo_hz;
    u.centre_hz = 0.5 * (u.lo_hz + u.hi_hz);
    Some(u)
}

/// A channel at least this wide is a voice channel (SSB 2.4 to 3 kHz,
/// AM), Hz.
const VOICE_CHANNEL: f64 = 1800.0;

/// See [`joined`], Hz.
const COARSE_GAP: f64 = 250.0;

/// The narrowest wide signal looked for, Hz (AM with speech, SSB voice).
const WIDE_ONE: f64 = 500.0;

/// True when the fine regions inside `c` are pieces of one signal: AM (a
/// carrier in the middle with sound on both sides) or pieces whose levels
/// come and go together (the harmonics of a voice).
fn one_signal(z: &[Complex32], zr: f64, c: &Region, top: &Region, regs: &[Region]) -> bool {
    let mid = 0.5 * (c.lo_hz + c.hi_hz);
    if top.bw_hz < 120.0
        && (top.centre_hz - mid).abs() < 0.15 * c.bw_hz
        && top.centre_hz - c.lo_hz > 200.0
        && c.hi_hz - top.centre_hz > 200.0
    {
        return true;
    }
    let mut pieces: Vec<&Region> = regs
        .iter()
        .filter(|r| r.centre_hz >= c.lo_hz && r.centre_hz <= c.hi_hz)
        .collect();
    if pieces.len() < 2 {
        // one fine region holds little of it: the rest is under the
        // fine threshold, spread like speech
        return top.bw_hz < 0.3 * c.bw_hz;
    }
    pieces.sort_by(|a, b| b.power_db.total_cmp(&a.power_db));
    pieces.truncate(5);
    // syllables, not the 20 ms frames: speech harmonics move with the pitch
    let lv: Vec<Vec<f64>> = pieces.iter().map(|r| smooth(&levels(z, zr, r), 5)).collect();
    let (mut sum, mut n) = (0.0, 0);
    for i in 0..lv.len() {
        for j in i + 1..lv.len() {
            sum += corr(&lv[i], &lv[j]);
            n += 1;
        }
    }
    if std::env::var("SIGID_ZOOM").is_ok() {
        eprintln!("  pieces {} corr {:.2} {:?}", pieces.len(), sum / n.max(1) as f64, pieces.iter().map(|r| (r.centre_hz as i64, r.bw_hz as i64)).collect::<Vec<_>>());
    }
    n > 0 && sum / n as f64 >= 0.25
}

/// The moving mean of `x` over `n` values.
fn smooth(x: &[f64], n: usize) -> Vec<f64> {
    x.windows(n.min(x.len()).max(1))
        .map(|w| w.iter().sum::<f64>() / w.len() as f64)
        .collect()
}

/// Bins in which a wide HF signal (SSB voice, AM) is one region, Hz.
const COARSE_BIN: f64 = 40.0;

/// Name the signal of `reg` (Hz from `hz`) in `z` (at `zr`, `hz` at 0).
fn name_in(
    z: &[Complex32],
    zr: f64,
    rf_hz: f64,
    hz: f64,
    reg: &Region,
    whole: bool,
    fs: f64,
) -> IdResult {
    let pad = (reg.bw_hz * 0.15).max(zr / 4096.0 * 2.0);
    let o = Options {
        rf_hz: rf_hz + hz,
        lo_hz: reg.lo_hz - pad,
        hi_hz: reg.hi_hz + pad,
        whole,
    };
    let mut r = identify_verified(z, zr, &o, MAX_TRIES);
    r.f.centre_hz += hz;
    explain_carrier(&mut r, fs);
    r
}

/// Two regions as one.
fn join(a: &Region, b: &Region) -> Region {
    let (lo, hi) = (a.lo_hz.min(b.lo_hz), a.hi_hz.max(b.hi_hz));
    Region {
        lo_hz: lo,
        hi_hz: hi,
        centre_hz: 0.5 * (lo + hi),
        bw_hz: hi - lo,
        power_db: 10.0 * (10f64.powf(a.power_db / 10.0) + 10f64.powf(b.power_db / 10.0)).log10(),
        ..*a
    }
}

/// `reg` from `hz` again.
fn moved(reg: &Region, hz: f64) -> Region {
    Region {
        lo_hz: reg.lo_hz + hz,
        hi_hz: reg.hi_hz + hz,
        centre_hz: reg.centre_hz + hz,
        ..*reg
    }
}

/// `x` (at `fs`) with `hz` moved to 0 and brought to `rate`.
fn baseband(x: &[Complex32], fs: f64, hz: f64, rate: f64) -> Vec<Complex32> {
    let mut m = Vec::new();
    rusty_air_sdr_dsp::Mixer::new(fs, -hz).process(x, &mut m);
    let mut y = Vec::new();
    rusty_air_sdr_dsp::Resampler::new(fs, rate).process(&m, &mut y);
    y
}

