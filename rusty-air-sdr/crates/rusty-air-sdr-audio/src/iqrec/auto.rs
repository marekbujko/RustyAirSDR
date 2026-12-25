// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The format "Auto", which keeps weak signals, and the look at what a recording kept of its signal.

use super::*;

/// Up to this rate Auto writes floats: they keep every signal, and the files are still small. The storage of a phone
/// can be too slow for more than 2 MB/s of them, and the samples that wait for it get lost.
pub const FLOAT_RATE: f64 = if cfg!(target_os = "android") { PHONE_FLOAT_RATE } else { 1e6 };
const PHONE_FLOAT_RATE: f64 = 250e3;
/// A file this empty (of 100 samples that are not zero) is told: noise of 0.2 steps, of which 2.5 % is left, is.
const LOST_PERCENT: u64 = 95;
/// It is not when so many (of 1000) are two steps or more: the file has short bursts, and noise that weak has none.
const STRONG_PER_MILLE: u64 = 1;

/// The format that "Auto" takes. `bits`: [`rusty_air_sdr_core::SourceControls::bits`] of the radio;
/// `rate`: the rate of the recorded samples (0: not known).
pub fn auto_format(bits: u8, rate: f64, point: IqTapPoint) -> IqFormat {
    auto_up_to(FLOAT_RATE, bits, rate, point)
}

fn auto_up_to(float_rate: f64, bits: u8, rate: f64, point: IqTapPoint) -> IqFormat {
    match (bits, point) {
        (8, IqTapPoint::Radio) => IqFormat::Cs8,
        // the filter of the channel makes steps finer than 8 bits; 16 bits hold them
        (8, IqTapPoint::Channel) => IqFormat::CI16,
        _ if rate > 0.0 && rate <= float_rate => IqFormat::CF32,
        _ => IqFormat::CI16,
    }
}

/// Why a file holds (almost) nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Empty {
    /// Each sample was zero before it was written.
    Zeros(IqTapPoint),
    /// The signal is weaker than the smallest step of the format. `auto`: "Auto" would keep it.
    TooWeak { format: IqFormat, auto: bool },
}

impl std::fmt::Display for Empty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Empty::Zeros(IqTapPoint::Radio) => f.write_str("The source gave only zeros."),
            Empty::Zeros(IqTapPoint::Channel) => f.write_str("The channel gave only zeros."),
            Empty::TooWeak { format, auto } => {
                let what = if *auto { "Use Auto." } else { "Raise the gain." };
                // it has no zero: a weak signal goes to the two values in the middle
                let file = if *format == IqFormat::Cu8 { "has only a rough copy of it" } else { "is almost empty" };
                write!(f, "This signal is too weak for {}, so the file {file}. {what}", extension(*format))
            }
        }
    }
}

/// Counts the samples of a recording that are not zero, and what the format makes of them.
#[derive(Default)]
pub(crate) struct Kept {
    pub alive: u64,
    /// Written as zero.
    pub lost: u64,
    /// Two steps of the format or more.
    pub strong: u64,
}

#[cfg(test)]
pub(super) fn auto_on_a_phone(bits: u8, rate: f64, point: IqTapPoint) -> IqFormat {
    auto_up_to(PHONE_FLOAT_RATE, bits, rate, point)
}

impl Kept {
    pub fn add(&mut self, samples: &[Complex32], format: IqFormat) {
        // half of the smallest step: what is under it is written as zero
        let half = match format {
            IqFormat::Cu8 | IqFormat::Cs8 => 0.5 / 128.0,
            IqFormat::Ci16 { .. } | IqFormat::Cu16 { .. } => 0.5 / 32768.0,
            IqFormat::Cf32 { .. } => 0.0,
        };
        for s in samples {
            let v = s.re.abs().max(s.im.abs());
            self.alive += u64::from(v > 0.0);
            self.lost += u64::from(v > 0.0 && v < half);
            self.strong += u64::from(v >= 3.0 * half);
        }
    }

    /// What is wrong with a file of `written` samples; `auto`: the format that Auto takes for them.
    pub fn empty(&self, written: u64, format: IqFormat, auto: IqFormat, point: IqTapPoint) -> Option<Empty> {
        if written == 0 {
            None
        } else if self.alive == 0 {
            Some(Empty::Zeros(point))
        } else {
            let auto = auto.bytes_per_sample() > format.bytes_per_sample();
            let weak = self.lost * 100 >= self.alive * LOST_PERCENT && self.strong * 1000 < self.alive * STRONG_PER_MILLE;
            weak.then_some(Empty::TooWeak { format, auto })
        }
    }
}
