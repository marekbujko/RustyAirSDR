// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The channel under the user's hand. A drag of the marker gives a new offset for each frame of the screen; a receiver
//! that starts again at each one gives no sound until the drag ends. So:
//!
//! * a move to another channel (over half the rate of the channel) starts the filters and the receiver again, as a
//!   retune by a tap does (`Worker::restart_at`);
//! * a smaller move keeps both, and the phase goes on;
//! * when the small moves add up to another signal, the receiver forgets the one of before (`Receiver::moved`): at once
//!   for a single step, at rest for a drag. A digital receiver then does not join two half messages;
//! * a new centre with an offset that takes back its move leaves the channel where it is: nothing starts again.

use super::*;

/// The channel rests when it did not move for this long.
pub(super) const REST: Duration = Duration::from_millis(250);
/// A smaller move is a rounding of the radio's frequency.
const SAME_HZ: f64 = 1.5;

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
    /// The user's offset `o`, from the centre that is in use.
    pub(super) fn hand_offset(&mut self, o: Hz) {
        self.end_calls_before(self.tuned_center() + o);
        self.place_offset(o);
    }

    /// The width in which the channel is on the same signal, to each side.
    fn same_signal(&self) -> Hz {
        self.mode_info().map_or(0.0, |i| i.bandwidth) / 2.0
    }

    /// The channel goes to the frequency `to`. When that is another signal the calls on the air end, while the engine
    /// still knows their frequency. A channel that keeps its frequency while the radio moves keeps its calls.
    pub(super) fn end_calls_before(&mut self, to: Hz) {
        let m = &self.moves;
        if !m.due && m.state_of.or(m.told).is_none_or(|f| (to - f).abs() > self.same_signal()) {
            self.end_calls();
        }
    }

    /// The channel at `o` from the centre, which can be a new one too.
    pub(super) fn place_offset(&mut self, o: Hz) {
        let was_moving = self.moves.moving();
        self.moves.at = Some(Instant::now());
        let now = self.tuned_center() + o;
        let (Some(told), Some(p)) = (self.moves.told, self.pipeline.as_mut()) else { return self.restart_at(o) };
        let step = (now - told).abs();
        if step > p.channel.out_rate() / 2.0 {
            return self.restart_at(o);
        }
        self.offset = o;
        p.channel.set_shift(-o);
        self.retuned_by_hand();
        if step < SAME_HZ {
            return;
        }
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
        self.moves.fresh(self.tuned_center() + self.offset);
        if let Some(p) = self.pipeline.as_mut() {
            let rx = &mut p.rx;
            let _ = catch_unwind(AssertUnwindSafe(|| rx.moved()));
            self.status_stale = true;
        }
    }
}
