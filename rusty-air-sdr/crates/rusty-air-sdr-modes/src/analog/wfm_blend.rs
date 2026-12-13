// SPDX-License-Identifier: GPL-3.0-or-later
//! Stereo blend of the FM broadcast receiver, driven by the noise.
//!
//! The pilot level says how much pilot the station sends, not how noisy the
//! stereo difference (L-R, 23-53 kHz in the multiplex) is: a strong station
//! with a modest carrier-to-noise ratio locks the pilot at full level and
//! still gives about 20 dB more hiss in stereo than in mono. So the blend
//! follows the pilot SNR, in two parts:
//!
//! - the whole difference signal, mono below `LO_MONO` and full stereo above
//!   `LO_FULL` (the old pilot-level ramp still caps it);
//! - a high blend: the difference above about 3 kHz, where de-emphasised
//!   hiss is most audible, is let in only from `HI_MONO` to `HI_FULL`, so a
//!   station of middling quality keeps its low-frequency stereo image.
//!
//! The blend falls in about 20 ms (a fade or multipath burst) and rises in
//! about 0.3 s, so a noise estimate near a threshold does not pump.
//!
//! The pilot SNR is the pilot power over the noise within about 300 Hz of
//! 19 kHz, measured on the quadrature output of the pilot loop (the pilot
//! itself is all in phase). Program audio and the L-R sidebands are kept
//! out of the 15-23 kHz guard band by every stereo encoder, and the narrow
//! low-pass keeps out what leaks through the pilot band-pass, so music does
//! not read as noise. (The receiver's lock gate uses two noise bands at
//! 16.8 and 21.2 kHz instead; their skirts let in the pilot and loud treble,
//! which caps that SNR near 28 dB on any strong station.)

use rusty_air_sdr_core::Complex32;
use rusty_air_sdr_dsp::RealFir;
use rusty_air_sdr_dsp::fir::lowpass_taps;
use rusty_air_sdr_dsp::util::power_to_db;
use std::collections::VecDeque;

/// Pilot SNR (dB) for mono and for full stereo of the whole difference.
/// The pilot SNR is the channel SNR (240 kHz band) plus about 19.5 dB for a
/// standard 9 % pilot; full stereo costs about 20 dB of audio SNR against
/// mono, so these are channel SNRs of 14 and 24 dB (stereo audio SNR 30 and
/// 40 dB unweighted, 50 us de-emphasis).
const LO_MONO: f32 = 34.0;
const LO_FULL: f32 = 44.0;
/// Pilot SNR (dB) for none and for all of the difference above `SPLIT_HZ`:
/// channel SNRs of 24 and 40 dB (stereo audio SNR 40 and 55 dB).
const HI_MONO: f32 = 44.0;
const HI_FULL: f32 = 60.0;
/// Pilot amplitude (MPX units, 1.0 = 75 kHz) for full stereo, and the least one for any.
const PILOT_FULL: f32 = 0.06;
const PILOT_MIN: f32 = 0.02;
/// Corner of the two low-passes on the quadrature output, Hz.
const Q_LP_HZ: f32 = 300.0;
/// Crossover of the high blend, Hz at the audio rate.
const SPLIT_HZ: f32 = 3_000.0;

fn ramp(x: f32, lo: f32, hi: f32) -> f32 {
    if x.is_finite() {
        ((x - lo) / (hi - lo)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The stereo blend state (multiplex rate `fs`, audio rate `audio_fs`).
pub(super) struct StereoBlend {
    /// Quadrature output of the pilot loop through two one-pole low-passes,
    /// its slow mean (a static phase error of the loop), and the noise and
    /// pilot power, about 0.1 s averages.
    q1: f32,
    q2: f32,
    q_mean: f32,
    k_q: f32,
    k_mean: f32,
    sig: f32,
    noise: f32,
    k_avg: f32,
    k_down: f32,
    k_up: f32,
    /// Whole difference, 0..=1, per multiplex sample.
    lo: f32,
    /// High part of the difference, 0..=1, per multiplex sample and as
    /// followed at the audio rate.
    hi: f32,
    hi_audio: f32,
    k_audio: f32,
    /// Linear-phase low-pass of the difference and the matching delay of
    /// (mono, difference), so the two parts add back without phase error.
    lp: RealFir,
    line: VecDeque<Complex32>,
    delay: usize,
}

impl StereoBlend {
    pub(super) fn new(fs: f32, audio_fs: f32) -> Self {
        let lp = RealFir::new(lowpass_taps(SPLIT_HZ / audio_fs, 2_000.0 / audio_fs));
        let delay = lp.delay() as usize;
        StereoBlend {
            q1: 0.0,
            q2: 0.0,
            q_mean: 0.0,
            k_q: 1.0 - (-std::f32::consts::TAU * Q_LP_HZ / fs).exp(),
            k_mean: 1.0 / (0.5 * fs),
            sig: 0.0,
            noise: 0.0,
            k_avg: 1.0 / (0.1 * fs),
            k_down: 1.0 / (0.02 * fs),
            k_up: 1.0 / (0.3 * fs),
            lo: 0.0,
            hi: 0.0,
            hi_audio: 0.0,
            k_audio: 1.0 / (0.01 * audio_fs),
            lp,
            line: VecDeque::from(vec![Complex32::default(); delay]),
            delay,
        }
    }

    /// Blend of the whole difference, 0 (mono) ..= 1 (full stereo).
    pub(super) fn lo(&self) -> f32 {
        self.lo
    }

    /// Share of the difference above the crossover, 0 ..= 1.
    pub(super) fn hi(&self) -> f32 {
        self.hi
    }

    /// Pilot SNR (dB) the blend follows.
    pub(super) fn snr_db(&self) -> f32 {
        power_to_db(self.sig) - power_to_db(self.noise)
    }

    /// One multiplex sample: `pilot_i` is the in-phase pilot average (half
    /// the amplitude), `q` this sample's pilot band times the quadrature of
    /// the loop. Returns the gain of the whole difference signal.
    pub(super) fn update(&mut self, locked: bool, pilot_i: f32, q: f32) -> f32 {
        self.q1 += (q - self.q1) * self.k_q;
        self.q2 += (self.q1 - self.q2) * self.k_q;
        self.q_mean += (self.q2 - self.q_mean) * self.k_mean;
        let n = self.q2 - self.q_mean;
        self.sig += (pilot_i * pilot_i - self.sig) * self.k_avg;
        self.noise += (n * n - self.noise) * self.k_avg;
        if ![self.q1, self.q2, self.q_mean, self.sig, self.noise]
            .iter()
            .all(|v| v.is_finite())
        {
            (self.q1, self.q2, self.q_mean, self.sig, self.noise) = (0.0, 0.0, 0.0, 0.0, 0.0);
        }
        let amp = 2.0 * pilot_i;
        let snr = self.snr_db();
        let (lo, hi) = if locked {
            let level = ramp(amp, PILOT_MIN, PILOT_FULL);
            (
                level.min(ramp(snr, LO_MONO, LO_FULL)),
                ramp(snr, HI_MONO, HI_FULL),
            )
        } else {
            (0.0, 0.0)
        };
        let follow = |v: &mut f32, t: f32, (down, up): (f32, f32)| {
            *v += (t - *v) * if t < *v { down } else { up };
        };
        let k = (self.k_down, self.k_up);
        follow(&mut self.lo, lo, k);
        follow(&mut self.hi, hi, k);
        self.lo
    }

    /// One audio sample (mono, difference already scaled by `lo`): the high
    /// blend. Returns (mono, difference), delayed by the crossover filter.
    pub(super) fn audio(&mut self, m: f32, d: f32) -> (f32, f32) {
        self.hi_audio += (self.hi - self.hi_audio) * self.k_audio;
        let low = self.lp.process_sample(d);
        let (m0, d0) = if self.delay == 0 {
            (m, d)
        } else {
            self.line.push_back(Complex32::new(m, d));
            let v = self.line.pop_front().unwrap_or_default();
            (v.re, v.im)
        };
        (m0, low + self.hi_audio * (d0 - low))
    }
}
