// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The automatic levels of the spectrum and the waterfall: a scale that
//! stands still while the noise and the signals do.
//!
//! The scale is made from a noise floor and a peak that are held. They
//! move only when the measured ones leave a dead band: a gain step and a
//! stronger signal in their second frame, a slow change of the noise in
//! small moves, a peak that is gone after some seconds (a pause of speech
//! is not one). One odd frame (a click) moves nothing: the engine averages
//! its frames, so a click fades over some of them, and a level that is on
//! its way back is not followed.
//!
//! While the user drags the radio through the band (`dragged`) each frame is
//! the first one after a tune: it is an average of less, so the floor reads
//! some dB lower, and the gain of the radio may still settle. The floor then
//! follows only a large step, and goes to the new noise when the drag ends.

use super::waterfall_look::WfLook;

/// A move of the floor that is a step (gain), not the noise, dB.
pub const FLOOR_STEP_DB: f32 = 3.0;
/// The same while the radio is dragged, dB.
const DRAG_STEP_DB: f32 = 6.0;
/// Engine frames without a retune that end a drag, and those after it in
/// which the noise is averaged again.
const DRAG_FRAMES: u32 = 15;
const REST_FRAMES: u32 = 15;
/// The floor in its average over the frames may be this far from the held one, dB.
const FLOOR_BAND_DB: f32 = 1.0;
/// Room over the peak, dB.
const HEADROOM_DB: f32 = 10.0;
/// The scale goes up when a peak leaves less room than this, dB.
const LEAST_ROOM_DB: f32 = 3.0;
/// The scale goes down when the highest peak of the last seconds leaves
/// this much more room than needed, dB.
const PEAK_FALL_DB: f32 = 6.0;
/// A peak is remembered for two to three times this, engine frames (30 a second).
const PEAK_FRAMES: u32 = 30;
/// A floor that moves back by less than this from frame to frame is not a
/// click that fades, dB (a click over the noise by a step fades faster) ...
const FLOOR_BACK_DB: f32 = 0.5;
/// ... and a peak (it moves more from frame to frame).
const PEAK_BACK_DB: f32 = 1.5;
/// Engine frames that a floor a step away is taken for a click.
const CLICK_FRAMES: u32 = 10;
/// A second high peak within this many engine frames moves the scale.
const HIGH_FRAMES: u32 = 30;
/// Engine frames after a retune or a new source that are followed at once.
const NEW_BAND_FRAMES: u32 = 10;

/// Display ranges for a noise floor and a peak: the spectrum from 10 dB
/// under the floor to 10 dB over the peak (at least 40 dB), the waterfall
/// as `look` says (by default from 3 dB under the floor to 37 dB over it:
/// the noise is a dark grain, not black, so a signal a dB or two over it
/// shows). The "Noise floor" control (`WfLook::floor_lift`) moves the
/// bottom of both: lifted, the noise sits higher in the spectrum; lowered,
/// under its bottom.
pub fn auto_ranges(floor: f32, peak: f32, look: &WfLook) -> ((f32, f32), (f32, f32)) {
    let lo = floor - 10.0 - look.floor_lift();
    let hi = (peak + HEADROOM_DB).max(lo + 40.0);
    ((lo, hi), look.range(floor))
}

/// The held floor and peak.
#[derive(Debug, Clone, Default)]
pub struct AutoLevels {
    /// What the scale is going to, and what it shows (it eases there).
    held: Option<(f32, f32)>,
    shown: (f32, f32),
    /// The measured floor, averaged.
    noise: f32,
    /// The floor and the peak of the frame before.
    last: (f32, f32),
    /// Frames drawn and engine frames that the floor is a step away.
    away: (u32, u32),
    /// Engine frames since a peak was too high, and that peak.
    high: Option<(u32, f32)>,
    /// The highest peak of this part of the time and of the one before.
    peaks: (f32, f32),
    peak_age: u32,
    /// Engine frames left that are followed at once.
    follow: u32,
    /// Engine frames left of the drag and of the rest after it.
    drag: u32,
}

impl AutoLevels {
    /// Another band or source: its levels are taken at once.
    pub fn new_band(&mut self) {
        (self.follow, self.drag) = (NEW_BAND_FRAMES, 0);
        self.away = (0, 0);
        self.high = None;
        self.peaks = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        self.peak_age = 0;
    }

    /// The next frame is of a radio that moved a little: most of the picture is the same.
    pub fn dragged(&mut self) {
        self.drag = DRAG_FRAMES + REST_FRAMES;
        self.follow = 0;
    }

    /// The floor and the peak to make the scale from.
    pub fn shown(&self) -> Option<(f32, f32)> {
        self.held.map(|_| self.shown)
    }

    /// The noise floor itself, averaged over about a third of a second.
    pub fn noise(&self) -> Option<f32> {
        self.held.map(|_| self.noise)
    }

    /// Take the floor and the peak of a frame, `steps` engine frames after
    /// the last one.
    pub fn update(&mut self, floor: f32, peak: f32, steps: u32) {
        let steps = steps.max(1);
        let Some((mut f, mut p)) = self.held else {
            self.new_band();
            (self.held, self.shown, self.noise, self.last) = (Some((floor, peak)), (floor, peak), floor, (floor, peak));
            return;
        };
        let last = std::mem::replace(&mut self.last, (floor, peak));
        let at_once = self.follow > 0;
        self.follow = self.follow.saturating_sub(steps);
        let k = |weight: f32| 1.0 - (1.0 - weight).powi(steps.min(1000) as i32);

        let (moves, rests) = (self.drag > REST_FRAMES, (1..=REST_FRAMES).contains(&self.drag));
        self.drag = self.drag.saturating_sub(steps);

        // the floor: a step that lasts, or a slow change of the average
        let off = floor - f;
        let far = if moves || rests { DRAG_STEP_DB } else { FLOOR_STEP_DB };
        self.away = if off.abs() >= far { (self.away.0 + 1, self.away.1.saturating_add(steps)) } else { (0, 0) };
        let step = self.away.0 >= 2 && (floor - last.0) * off.signum() > -FLOOR_BACK_DB;
        if step || (at_once && off.abs() > FLOOR_BAND_DB) {
            // the gain moves the signals with the noise
            (f, p, self.noise, self.shown) = (floor, peak, floor, (floor, peak));
            if step && !moves {
                // it takes some frames to settle in the engine's average
                self.new_band();
            }
        } else if !(1..CLICK_FRAMES).contains(&self.away.1) {
            self.noise += if at_once || rests { 0.3 } else { k(0.1).min(0.2) } * (floor.clamp(f - far, f + far) - self.noise);
            // the first frames of a band are noisier: its level is held when they are over
            let settled = at_once && self.follow == 0;
            if !moves && (!rests || self.drag == 0) && (self.noise - f).abs() > if settled { FLOOR_BAND_DB / 4.0 } else { FLOOR_BAND_DB } {
                f = self.noise;
            }
        }

        // the peak: up in the second frame that comes too near to the top
        self.peaks.0 = self.peaks.0.max(peak);
        self.peak_age += steps;
        self.high = self.high.map(|(age, v)| (age.saturating_add(steps), v)).filter(|h| h.0 <= HIGH_FRAMES.max(steps));
        if peak > p + HEADROOM_DB - LEAST_ROOM_DB {
            if at_once || (self.high.is_some() && peak > last.1 - PEAK_BACK_DB) {
                p = self.high.take().map_or(peak, |h| h.1.min(peak).max(p));
                self.shown.1 = p;
            } else if self.high.is_none() {
                self.high = Some((0, peak));
            }
        }
        // ... and down when it was lower for the whole time
        let gone = |top: f32| top < p - PEAK_FALL_DB;
        if at_once && self.follow == 0 {
            // the first frames are over: the highest peak of them, when it is another one
            let top = self.peaks.0;
            if gone(top) || top > p + LEAST_ROOM_DB {
                p = top;
            }
            self.peaks.1 = top;
        } else if at_once && gone(peak) {
            (p, self.shown.1) = (peak, peak);
        } else if self.peak_age >= PEAK_FRAMES {
            let top = self.peaks.0.max(self.peaks.1);
            if self.peaks.1.is_finite() && gone(top) {
                p = top;
            }
            self.peaks = (f32::NEG_INFINITY, self.peaks.0);
            self.peak_age = 0;
        }

        self.held = Some((f, p));
        for (v, to) in [(&mut self.shown.0, f), (&mut self.shown.1, p)] {
            *v += k(0.2) * (to - *v);
            if (*v - to).abs() < 0.05 {
                *v = to;
            }
        }
    }
}

#[cfg(test)]
#[path = "auto_levels_tests.rs"]
mod tests;
