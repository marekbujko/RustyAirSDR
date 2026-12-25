// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The fine tuning (AFC) of the FM broadcast receiver.
//!
//! The mean of the discriminator is the tuning error only while one carrier
//! holds the channel. When a second signal is as strong for a moment (the
//! skirts of a strong neighbour in its loud parts, another station on the
//! same or the next channel), the mean lies between the two and moves with
//! their programmes and their fading. The envelope tells the two cases
//! apart: one FM carrier has a constant envelope, two signals of about the
//! same strength beat.
//!
//! So the error is measured in windows of 0.25 s, and a window counts only
//! when its envelope is steady. The rule:
//!
//! * **Find:** after the user tunes, a second of steady windows that agree
//!   gives the error. Below 3 kHz the station is in tune. Above it the
//!   channel moves onto the carrier, at most 45 kHz from the frequency the
//!   user chose: farther away is another station (the raster is 100 kHz, in
//!   some countries 50 kHz).
//! * **Check:** the next second must show that the error went away. If it is
//!   smaller but not gone, one more step follows. If it is not, the channel
//!   goes back to the user's frequency and stays there. Windows that do not
//!   count (a fade) say nothing about the move: the channel stays where it is
//!   and waits. The longer it waits, the more windows must agree that the
//!   move was wrong, for the signal after a long fade may be another one.
//! * **Hold:** a station in tune is left alone. Only an error of more than
//!   5 kHz that lasts 5 s (twice as long after each such move) moves the
//!   channel again: a radio that drifts, a new frequency correction.
//!
//! A frequency from the user (`tuned` with another channel, `restart`)
//! starts from the beginning. A drag of the picture moves the radio's centre
//! and leaves the channel on its station: the measurement goes on. The
//! engine makes no move of ours meanwhile, and says so with the tuning of
//! before.

use rusty_air_sdr_core::Hz;
use std::collections::VecDeque;

/// A smaller error is in tune (Hz).
const IN_TUNE: f32 = 3_000.0;
/// The most the channel moves away from the frequency the user chose (Hz).
const PULL_MAX: f64 = 45_000.0;
/// A move of the radio's centre leaves the channel this near to where it was
/// (Hz): the steps of its tuner.
const CENTER_STEP: Hz = 50.0;
/// The errors a station that was in tune can get (Hz): more is another station.
const DRIFT: std::ops::RangeInclusive<f32> = 5_000.0..=15_000.0;
/// Samples (240 kHz) of a slice, in which the envelope is judged: 10 ms.
const SLICE: u32 = 2_400;
/// Slices of a window: 0.25 s.
const SLICES: u32 = 25;
/// Samples left out after a move, while the channel filter still holds the
/// tuning of before: 20 ms.
const SKIP: u32 = 4_800;
/// Windows that must agree: to find a station and to check a move (1 s), to
/// move a station that was in tune (5 s, and at most 80 s).
const FIND: usize = 4;
const HOLD: usize = 20;
const HOLD_MAX: usize = 320;
/// After each so many windows without a result of a move (5 s), twice as many
/// must agree that it did not help, at most [`HOLD`].
const CHECK: usize = 20;
/// The envelope (standard deviation over mean) of a slice with one carrier.
/// Noise alone gives 0.52, two equal carriers 0.46, a carrier 8 dB over the
/// noise about 0.27.
const STEADY_CV: f32 = 0.3;
/// The same while the stereo pilot is locked: that is a carrier for sure,
/// only a weaker one or one with an echo.
const STEADY_CV_PILOT: f32 = 0.4;
/// Slices of a window that may be less steady (a click, a short fade).
const UNSTEADY_MAX: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Find,
    /// A move was made or asked for: the error before it, the windows since.
    Check {
        before: f32,
        windows: usize,
    },
    Hold,
    /// The moves did not help: no more until the user tunes.
    Stopped,
}

/// The state of the fine tuning.
#[derive(Debug, Clone)]
pub(super) struct Afc {
    pub on: bool,
    /// The stereo pilot of the signal is locked.
    pub pilot: bool,
    center: Hz,
    offset: Hz,
    /// The channel the user chose (Hz, absolute); None: the next tuning is it.
    chosen: Option<Hz>,
    /// The offset asked for, and the same until `take_request`.
    asked: Option<Hz>,
    request: Option<Hz>,
    state: State,
    /// Windows that must agree to move a station in tune.
    hold: usize,
    skip: u32,
    // the slice and the window that are being measured
    env: f64,
    pow: f64,
    slice_n: u32,
    sum: f64,
    slices: u32,
    unsteady: u32,
    /// Envelope of the last slice.
    cv: f32,
    /// The last windows: the mean error (Hz), None for one that does not count.
    windows: VecDeque<Option<f32>>,
}

impl Default for Afc {
    fn default() -> Self {
        Afc {
            on: true,
            pilot: false,
            center: 0.0,
            offset: 0.0,
            chosen: None,
            asked: None,
            request: None,
            state: State::Find,
            hold: HOLD,
            skip: SKIP,
            env: 0.0,
            pow: 0.0,
            slice_n: 0,
            sum: 0.0,
            slices: 0,
            unsteady: 0,
            cv: 1.0,
            windows: VecDeque::new(),
        }
    }
}

impl Afc {
    /// The receiver starts again: the next tuning is the user's (until then
    /// the present one is).
    pub fn restart(&mut self) {
        *self = Afc {
            on: self.on,
            center: self.center,
            offset: self.offset,
            ..Afc::default()
        };
    }

    /// Switch it on or off. On starts from the beginning.
    pub fn set_on(&mut self, on: bool) {
        if on && !self.on {
            let chosen = self.chosen;
            self.restart();
            self.chosen = chosen;
        }
        self.on = on;
    }

    /// The channel is at `center + offset` now. Returns how far it moved
    /// (Hz) when the move is the one asked for.
    pub fn tuned(&mut self, center: Hz, offset: Hz) -> Option<Hz> {
        let same = |a: Hz, b: Hz| (a - b).abs() < 1.0;
        let (now, was) = (center + offset, self.center + self.offset);
        let asked = self.asked.take().map(|o| self.center + o);
        self.request = None;
        let kept = same(now, was) || (center != self.center && (now - was).abs() <= CENTER_STEP);
        self.center = center;
        self.offset = offset;
        let Some(chosen) = self.chosen.filter(|_| kept || asked.is_some_and(|a| same(a, now))) else {
            self.restart();
            self.chosen = Some(now);
            return None;
        };
        if asked.is_some_and(|a| same(a, now)) {
            self.clear();
            return Some(now - was);
        }
        // the same channel after a move of the radio's centre is no news
        self.chosen = Some(chosen + now - was);
        if asked.is_some() {
            // the move that was asked for was not made: ask again when it is still wanted
            self.state = State::Find;
            self.clear();
        }
        None
    }

    /// The offset the channel must move to, once for each move.
    pub fn take_request(&mut self) -> Option<Hz> {
        self.request.take()
    }

    /// Forget the measurement.
    fn clear(&mut self) {
        self.windows.clear();
        self.skip = SKIP;
        (self.env, self.pow, self.slice_n) = (0.0, 0.0, 0);
        (self.sum, self.slices, self.unsteady) = (0.0, 0, 0);
    }

    /// The envelope of the last 10 ms (standard deviation over mean).
    pub fn envelope_cv(&self) -> f32 {
        self.cv
    }

    /// One sample: the envelope and the discriminator (Hz).
    #[inline]
    pub fn sample(&mut self, env: f32, hz: f32) {
        if self.skip > 0 {
            self.skip -= 1;
            return;
        }
        if env.is_finite() && hz.is_finite() {
            self.env += f64::from(env);
            self.pow += f64::from(env) * f64::from(env);
            self.sum += f64::from(hz);
        }
        self.slice_n += 1;
        if self.slice_n == SLICE {
            self.end_slice();
        }
    }

    fn end_slice(&mut self) {
        let n = f64::from(SLICE);
        self.cv = if self.env > 0.0 {
            (self.pow * n / (self.env * self.env) - 1.0).max(0.0).sqrt() as f32
        } else {
            1.0
        };
        (self.env, self.pow, self.slice_n) = (0.0, 0.0, 0);
        self.unsteady += u32::from(self.cv >= if self.pilot { STEADY_CV_PILOT } else { STEADY_CV });
        self.slices += 1;
        if self.slices == SLICES {
            let mean = (self.sum / (n * f64::from(SLICES))) as f32;
            let counts = self.unsteady <= UNSTEADY_MAX;
            (self.sum, self.slices, self.unsteady) = (0.0, 0, 0);
            if self.windows.len() == HOLD_MAX {
                self.windows.pop_front();
            }
            self.windows.push_back(counts.then_some(mean));
            if self.on {
                self.decide();
            }
        }
    }

    /// The error (Hz) when the last `n` windows all count and agree.
    fn error(&self, n: usize) -> Option<f32> {
        let skip = self.windows.len().checked_sub(n)?;
        let (mut lo, mut hi, mut sum) = (f32::INFINITY, f32::NEG_INFINITY, 0.0);
        for w in self.windows.iter().skip(skip) {
            let e = (*w)?;
            (lo, hi, sum) = (lo.min(e), hi.max(e), sum + e);
        }
        let mean = sum / n as f32;
        (hi - lo <= (0.25 * mean.abs()).max(1_500.0)).then_some(mean)
    }

    /// After each window.
    fn decide(&mut self) {
        match self.state {
            State::Stopped => {}
            State::Find => match self.error(FIND) {
                Some(e) if e.abs() < IN_TUNE => self.settle(),
                Some(e) => self.pull(e),
                None => {}
            },
            State::Hold => {
                if let Some(e) = self.error(self.hold)
                    && DRIFT.contains(&e.abs())
                {
                    self.hold = (2 * self.hold).min(HOLD_MAX);
                    self.pull(e);
                }
            }
            State::Check { before, windows } => match self.error(FIND) {
                Some(e) if e.abs() < IN_TUNE => self.settle(),
                Some(e) if e.abs() <= 0.5 * before.abs() => self.pull(e),
                _ => {
                    let need = (FIND << (windows / CHECK).min(3)).min(HOLD);
                    if self.error(need).is_some() {
                        return self.give_up();
                    }
                    self.state = State::Check {
                        before,
                        windows: windows + 1,
                    }
                }
            },
        }
    }

    fn settle(&mut self) {
        self.state = State::Hold;
        self.windows.clear();
    }

    /// Move the channel by `e`, unless that is too far from the user's.
    fn pull(&mut self, e: f32) {
        let to = self.offset + f64::from(e);
        let chosen = self.chosen.unwrap_or(self.center + self.offset);
        if (self.center + to - chosen).abs() > PULL_MAX {
            // another station, and no move to take back: the user's may still come
            if matches!(self.state, State::Find) {
                return self.windows.clear();
            }
            return self.give_up();
        }
        self.chosen = Some(chosen);
        self.asked = Some(to);
        self.request = Some(to);
        self.state = State::Check {
            before: e,
            windows: 0,
        };
        self.windows.clear();
    }

    /// Back to the user's frequency, and no more moves.
    fn give_up(&mut self) {
        self.state = State::Stopped;
        let back = self.chosen.unwrap_or(self.center + self.offset) - self.center;
        self.asked = ((back - self.offset).abs() >= 1.0).then_some(back);
        self.request = self.asked;
    }
}
