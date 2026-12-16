// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The receiver's channel and the band the source captures.
//!
//! Digital mixing is periodic: at 2.4 MS/s an offset of +2.5 MHz cuts the
//! same channel as +100 kHz. A channel outside the captured band would show
//! a signal that is not on the frequency the engine reports, so the
//! receiver gets silence there and the error says why.
//!
//! A jump of the channel (a retune by hand, a new centre, a move to another
//! channel) also clears the channel filters, so that no samples of the
//! channel of before reach the receiver. A small move (a receiver's own
//! tracking correction) keeps them and the phase stays continuous.

use super::*;

/// The start of the error text while the channel is outside the captured band.
pub const OUT_OF_BAND: &str = "channel outside the captured band";

/// True when a channel `offset` Hz from the centre is inside the band of a
/// source of `rate` samples a second (an unknown rate fits: nothing to check yet).
/// The band is half-open, `-rate/2 ..< +rate/2`: the two Nyquist edges are the
/// same samples, so only one of them (the lower, as in an FFT) is in it.
pub(super) fn in_band(offset: Hz, rate: f64) -> bool {
    rate.is_nan() || rate <= 0.0 || (-rate / 2.0..rate / 2.0).contains(&offset)
}

/// True when a move of the channel from `old` to `new` is a jump to another
/// channel (more than half the channel's own band), not a tracking correction.
pub(super) fn is_jump(old: Hz, new: Hz, channel: &Channelizer) -> bool {
    (new - old).abs() > channel.out_rate() / 2.0
}

impl Worker {
    /// Each block, before the channel: the error set or cleared when the
    /// channel leaves or enters the band, and clean filters when it comes
    /// back. True when the receiver must get silence for this block.
    pub(super) fn guard_band(&mut self) -> bool {
        let inside = in_band(self.offset, self.rate);
        if !inside {
            let text = format!(
                "{OUT_OF_BAND}: the channel is {:.1} kHz from the centre, the source captures ±{:.1} kHz",
                self.offset / 1e3,
                self.rate / 2e3
            );
            if self.error.as_deref() != Some(text.as_str()) {
                self.error = Some(text);
                self.dirty = true;
            }
        } else if self.outside {
            if let Some(p) = self.pipeline.as_mut() {
                p.channel.reset();
            }
            if self
                .error
                .as_deref()
                .is_some_and(|e| e.starts_with(OUT_OF_BAND))
            {
                self.error = None;
                self.dirty = true;
            }
        }
        self.outside = !inside;
        !inside
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_band_is_half_the_rate_each_side() {
        assert!(in_band(1.19e6, 2.4e6) && in_band(-1.2e6, 2.4e6));
        assert!(!in_band(2.5e6, 2.4e6) && !in_band(-1.3e6, 2.4e6));
        // +rate/2 is the same channel as -rate/2: only the lower edge is in the band
        assert!(!in_band(1.2e6, 2.4e6));
        assert!(!in_band(f64::NAN, 2.4e6));
        // no rate yet: nothing to check
        assert!(in_band(5e6, 0.0));
    }

    #[test]
    fn a_tracking_step_is_not_a_jump() {
        let ch = Channelizer::new(2.4e6, 48_000.0, 0.0);
        assert!(!is_jump(100_000.0, 100_250.0, &ch));
        assert!(is_jump(100_000.0, -200_000.0, &ch));
    }
}
