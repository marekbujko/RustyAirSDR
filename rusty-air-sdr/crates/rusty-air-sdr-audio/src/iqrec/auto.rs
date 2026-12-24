// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The format "Auto", which keeps weak signals, and the look at what a recording kept of its signal.

use super::*;

/// Up to this rate Auto writes floats: they keep every signal, and the files are still small.
const FLOAT_RATE: f64 = 1e6;
/// A file this empty (of 100 samples that are not zero) is told.
const LOST_PERCENT: u64 = 99;

/// The format that "Auto" takes. `bits`: [`rusty_air_sdr_core::SourceControls::bits`] of the radio;
/// `rate`: the rate of the recorded samples (0: not known).
pub fn auto_format(bits: u8, rate: f64, point: IqTapPoint) -> IqFormat {
    match (bits, point) {
        (8, IqTapPoint::Radio) => IqFormat::Cs8,
        // the filter of the channel makes steps finer than 8 bits; 16 bits hold them
        (8, IqTapPoint::Channel) => IqFormat::CI16,
        _ if rate > 0.0 && rate <= FLOAT_RATE => IqFormat::CF32,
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
            Empty::Zeros(IqTapPoint::Radio) => f.write_str("The radio gave only zeros."),
            Empty::Zeros(IqTapPoint::Channel) => f.write_str("The channel gave only zeros."),
            Empty::TooWeak { format, auto } => {
                let what = if *auto { "Use Auto." } else { "Raise the gain." };
                write!(f, "This signal is too weak for {}, so the file is almost empty. {what}", extension(*format))
            }
        }
    }
}

/// Counts the samples of a recording that are not zero, and those of them that the format makes zero.
#[derive(Default)]
pub(super) struct Kept {
    alive: u64,
    lost: u64,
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
            (self.lost * 100 >= self.alive * LOST_PERCENT).then_some(Empty::TooWeak { format, auto })
        }
    }
}
