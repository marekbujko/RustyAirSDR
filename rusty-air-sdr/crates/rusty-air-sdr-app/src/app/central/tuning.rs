// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Where the radio and the channel are, and where they go.

use super::super::RustyAirSdrApp;
use crate::format::snap_offset;
use crate::settings::SourceType;
use crate::widgets::spectrum::{Band, INSIDE_FRAC, TunePlan, tune_plan};
use rusty_air_sdr_core::Hz;

/// After a centre went to the radio, the screen shows that centre until the radio is there or refuses it, at most this
/// long (a radio that does not answer); then it shows the centre of the samples.
const TUNE_WAIT: std::time::Duration = std::time::Duration::from_secs(15);

/// The offset of the channel after a drag moved the radio's centre by `moved`: the channel stays on its frequency, and
/// what the user listens to goes on. At the edge of the band it can stay no longer: the edge takes it along.
/// (The other rule, `offset`, leaves the channel at its place on the screen: it then tunes through the band.)
fn kept_offset(offset: Hz, moved: Hz, rate: f64) -> Hz {
    let edge = (INSIDE_FRAC * rate).max(offset.abs());
    (offset - moved).clamp(-edge, edge)
}

/// The tuning steps are counted from the radio's centre. After a drag of the radio they are still counted from the
/// centre before it: the channels of a band plan stay on the steps.
#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct Grid {
    /// The centre that this is for: another way to tune the radio starts at a new one.
    center: Hz,
    from: Hz,
}

impl RustyAirSdrApp {
    /// How far the radio's centre is above the frequency that the tuning steps are counted from.
    pub(in crate::app) fn grid_shift(&self) -> Hz {
        self.grid.filter(|g| g.center == self.s.center).map_or(0.0, |g| g.center - g.from)
    }

    /// The offset of the tuning step next to `offset`.
    pub(in crate::app) fn on_step(&self, offset: Hz, step: Hz) -> Hz {
        let g = self.grid_shift();
        snap_offset(offset + g, step) - g
    }

    /// True when the source is a radio (its centre frequency can move).
    pub(in crate::app) fn can_retune(&self) -> bool {
        !matches!(self.s.source.kind, SourceType::File | SourceType::TestSignal)
    }

    /// Move the channel by `steps` tuning steps. At the edge of the band a
    /// radio moves its centre, so the wheel can tune on without an end.
    pub(in crate::app) fn tune_steps(&mut self, steps: i32) {
        if steps == 0 {
            return;
        }
        let step = self.s.step().max(1.0);
        let half = self.band().rate / 2.0;
        let want = self.on_step(self.s.offset + f64::from(steps) * step, step);
        let kept = want.clamp(-half, half);
        if want != kept && self.can_retune() {
            self.s.center = (self.s.center + want - kept).max(0.0).round();
        }
        self.s.offset = kept;
    }

    /// Tune to `target` (Hz, absolute), as the frequency readout of the C++
    /// app: inside the band only the channel moves, else the radio centre
    /// goes there. `snap`: round to the tuning step.
    pub(in crate::app) fn tune_to(&mut self, target: Hz, snap: bool) {
        if !target.is_finite() {
            return;
        }
        let band = self.band();
        let center = if self.can_retune() && self.s.center.is_finite() && self.s.center > 0.0 { self.s.center } else { band.center };
        let step = if snap { self.s.step() } else { 0.0 };
        match tune_plan(target, center, band.rate, self.can_retune()) {
            TunePlan::Offset(o) => {
                let half = band.rate / 2.0;
                self.s.offset = self.on_step(o, step).clamp(-half, half);
            }
            TunePlan::Center(c) => {
                self.s.center = snap_offset(c, step).max(1.0);
                self.s.offset = 0.0;
            }
        }
    }

    /// The centre that the screen shows: the centre the user asked for while
    /// the radio goes there, else the centre of the samples.
    pub(in crate::app) fn display_center(&self, data: Band) -> Hz {
        let want = self.s.center;
        let waits = self.snap.center_done != Some(want) && self.last_center_send.is_some_and(|t| t.elapsed() < TUNE_WAIT);
        let going = self.sent.center != Some(want) || waits;
        if self.can_retune() && self.snap.running && going && want.is_finite() && want > 0.0 { want } else { data.center }
    }

    /// The band on the screen: the band of the samples, where the radio is going to.
    pub(in crate::app) fn display_band(&self) -> Band {
        let data = self.band();
        Band { center: self.display_center(data), rate: data.rate }
    }

    /// A drag moves the radio's centre by `by`.
    pub(in crate::app) fn move_radio(&mut self, by: Hz) {
        if by == 0.0 || !self.can_retune() {
            return;
        }
        let from = self.s.center - self.grid_shift();
        let to = (self.s.center + by).max(0.0).round();
        let (own, rate) = (self.s.center + self.s.offset, self.band().rate);
        let kept = kept_offset(self.s.offset, to - self.s.center, rate);
        self.s.center = to;
        self.grid = Some(Grid { center: to, from });
        self.s.offset = if (to + kept - own).abs() < 0.01 {
            kept
        } else {
            // it goes with the edge, from step to step
            let step = self.s.step();
            [0.0, -step, step].map(|d| self.on_step(kept + d, step)).into_iter().find(|o| o.abs() <= kept.abs()).unwrap_or(kept)
        };
        // the view stays where the drag put it, also when the channel leaves it
        self.followed_offset = Some(self.s.offset);
    }

    /// The tuned frequency as the screen shows it, also while the radio still goes to its centre.
    pub(in crate::app) fn shown_channel(&self) -> Hz {
        self.display_band().center + self.s.offset
    }

    /// The band that the spectrum on the screen was made in, and its DC shift: the band of before, between a retune
    /// and the first frame after it.
    pub(in crate::app) fn picture(&self) -> (Band, Hz) {
        let (band, at) = (self.band(), self.snap.picture());
        let center = if band.center == self.snap.center { at.center } else { band.center };
        (Band { center, rate: band.rate }, at.dc_shift)
    }
}

#[cfg(test)]
mod tests {
    use super::kept_offset;

    #[test]
    fn the_channel_keeps_its_frequency_until_the_edge_of_the_band() {
        let rate = 2.4e6;
        assert_eq!(kept_offset(200e3, 50e3, rate), 150e3);
        assert_eq!(kept_offset(200e3, -500e3, rate), 700e3);
        // the edge takes it along, on both sides
        assert_eq!(kept_offset(200e3, 1.5e6, rate), -1.08e6);
        assert_eq!(kept_offset(-1.08e6, 10e3, rate), -1.08e6);
        assert_eq!(kept_offset(1.08e6, -10e3, rate), 1.08e6);
        // a channel nearer to the end of the band is not pushed in, and can come in
        assert_eq!(kept_offset(1.15e6, -10e3, rate), 1.15e6);
        assert_eq!(kept_offset(1.15e6, 10e3, rate), 1.14e6);
    }
}
