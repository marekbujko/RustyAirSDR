// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The channel under the user's hand. A drag of the marker gives a new offset for each frame of the screen; a receiver
//! that starts again at each one gives no sound until the drag ends. So:
//!
//! * a move to another channel (over half the rate of the channel) starts the filters and the receiver again, as a
//!   retune by a tap does (`Worker::restart_at`);
//! * a smaller move keeps both, and the phase goes on;
//! * when the small moves add up to another signal, the receiver forgets the one of before (`Receiver::moved`): at once
//!   for a single step and for the start of a drag, and at rest for the rest of it. A digital receiver then does not
//!   join two half messages. How far the same signal reaches is much less than the width where the filters go on: the
//!   next FM station is 100 kHz away, half the width of a channel ([`same_signal`]);
//! * a new centre with an offset that takes back its move leaves the channel where it is: nothing starts again.

use super::*;

/// The channel rests when it did not move for this long.
pub(super) const REST: Duration = Duration::from_millis(250);
/// A smaller move is a rounding of the radio's frequency.
const SAME_HZ: f64 = 1.5;
/// Part of the channel's width in which the channel is on the same signal, to each side: under half of the smallest
/// distance of two stations (50 kHz of 200 for FM broadcast, 5 of 10 for AM, 6.25 of 12.5 for voice radio).
const SAME_FRAC: f64 = 0.2;

/// How far the channel can move, Hz, while the state of the receiver is still of the same signal. Voice only: a name, a
/// call. All others start again with each real move, as after any retune: they collect a slot, a picture or a mean over
/// a time, and many tell the frequency of a signal from the tuning at the end of it.
pub fn same_signal(info: &rusty_air_sdr_core::ModeInfo) -> Hz {
    let voice = matches!(info.id.0, "fm" | "nfm" | "am" | "usb" | "lsb") || rusty_air_sdr_modes::outputs::of(info.id).calls;
    if voice { info.bandwidth * SAME_FRAC } else { SAME_HZ }
}

/// Where the receiver listens, and since when.
#[derive(Default)]
pub(crate) struct Moves {
    /// The frequency (centre + offset) that the receiver was told last.
    pub told: Option<Hz>,
    /// The frequency of the signal that the state of the receiver is of.
    state_of: Option<Hz>,
    /// When the user last moved the channel.
    pub at: Option<Instant>,
    /// The receiver must forget the signal of before when the channel rests.
    due: bool,
}

impl Moves {
    /// True while the user moves the channel.
    pub fn moving(&self) -> bool {
        self.at.is_some_and(|t| t.elapsed() < REST)
    }

    /// The receiver starts again at `f`.
    pub fn fresh(&mut self, f: Hz) {
        (self.state_of, self.due) = (Some(f), false);
    }
}

impl Worker {
    /// The offset of a pair (`Command::SetTuning`) from the centre in use, which can be another than the asked `center`:
    /// a radio refuses one, or takes the nearest that it has. None: that frequency is not in the band.
    pub(super) fn pair_offset(&self, center: Hz, offset: Hz) -> Option<Hz> {
        let off = center - self.tuned_center();
        if off.abs() <= 0.5 {
            return Some(offset);
        }
        Some(offset + off).filter(|o| band::in_band(*o, self.rate))
    }

    /// The user's offset `o`, from the centre that is in use.
    pub(super) fn hand_offset(&mut self, o: Hz) {
        self.end_calls_before(self.tuned_center() + o);
        self.place_offset(o);
    }

    /// The width in which the channel is on the same signal, to each side.
    fn same_signal(&self) -> Hz {
        self.mode_info().map_or(SAME_HZ, same_signal)
    }

    /// The channel goes to the frequency `to`. When that is another signal the calls on the air end, while the engine
    /// still knows their frequency. A channel that keeps its frequency while the radio moves keeps its calls.
    /// During a drag that left the signal the calls end at rest ([`Self::forget_signal`]), or before a jump.
    pub(super) fn end_calls_before(&mut self, to: Hz) {
        let (m, far) = (&self.moves, |f: Hz, most: Hz| (to - f).abs() > most);
        let jump = self.jump_hz().zip(m.told).is_some_and(|(most, f)| far(f, most));
        if jump || !m.due && m.state_of.or(m.told).is_none_or(|f| far(f, self.same_signal())) {
            self.end_calls();
        }
    }

    /// A move over this is to another channel: the filters start again.
    fn jump_hz(&self) -> Option<Hz> {
        self.pipeline.as_ref().map(|p| p.channel.out_rate() / 2.0)
    }

    /// The channel at `o` from the centre, which can be a new one too.
    pub(super) fn place_offset(&mut self, o: Hz) {
        let was_moving = self.moves.moving();
        self.moves.at = Some(Instant::now());
        let now = self.tuned_center() + o;
        let jump = self.jump_hz().unwrap_or(0.0);
        let (Some(told), Some(p)) = (self.moves.told, self.pipeline.as_mut()) else { return self.restart_at(o) };
        let step = (now - told).abs();
        if step > jump {
            return self.restart_at(o);
        }
        self.offset = o;
        p.channel.set_shift(-o);
        self.retuned_by_hand();
        // Even sub-threshold steps can add up to a different signal.
        let other = self.same_signal();
        if (now - *self.moves.state_of.get_or_insert(told)).abs() > other {
            self.moves.due = true;
            if !was_moving {
                self.forget_signal();
            }
        }
    }

    /// Each turn of the loop: the end of a drag.
    pub(super) fn rest_channel(&mut self) {
        if self.moves.due && !self.moves.moving() {
            self.forget_signal();
        }
    }

    fn forget_signal(&mut self) {
        // a call that began on the way
        self.end_calls();
        self.moves.fresh(self.tuned_center() + self.offset);
        if let Some(p) = self.pipeline.as_mut() {
            let rx = &mut p.rx;
            let _ = catch_unwind(AssertUnwindSafe(|| rx.moved()));
            self.status_stale = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_station_is_another_signal() {
        let same = |id| same_signal(registry::info(ModeId(id)).unwrap());
        for (id, raster) in [("fm", 50e3), ("nfm", 6_250.0), ("am", 5e3), ("dmr", 6_250.0)] {
            assert!((1e3..0.9 * raster).contains(&same(id)), "{id}: {}", same(id));
        }
        // a slot, a mean over a time: any real move is another signal
        for id in ["ft8", "wspr", "js8", "ndb"] {
            if let Some(i) = registry::info(ModeId(id)) {
                assert!(same_signal(i) < 2.0, "{id}");
            }
        }
    }
}
