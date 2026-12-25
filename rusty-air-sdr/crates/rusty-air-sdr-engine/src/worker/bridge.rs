// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The sound over a tune by hand. The radio gives no samples while its tuner moves (40 ms of the 95 ms of an RTL-SDR
//! Blog V4; all of them when the driver waits), and the filters then join two signals of another phase: a click.
//! The sound that is missing also came out of the reserve of the sound card (100 ms, `audio/feed.rs`). Nobody put it
//! back, so after two or three tunes the card ran dry, and the feed then added its whole reserve again as silence.
//!
//! So at the end of each tune the last sound fades out (played backwards: it goes on without a step), silence takes
//! the place of what is missing, and the new sound fades in. The reserve is as before the tune, and no sound is later
//! than it was.

use crate::audio::Frame;

/// The fade out, the time after the tune that is not played, and the fade in, seconds.
const FALL_S: f64 = 0.02;
const DEAD_S: f64 = 0.002;
const RISE_S: f64 = 0.005;

/// The sound card's frames around the tunes.
#[derive(Default)]
pub(crate) struct Bridge {
    /// The end of what was played.
    last: Vec<Frame>,
    /// The fade out that is still to be added, the next frame last.
    fall: Vec<Frame>,
    /// Frames of the new sound so far (None: no tune is near).
    rise: Option<usize>,
    /// Not played after the tune, seconds, besides `DEAD_S`.
    unsettled: f64,
    due: bool,
    out: Vec<Frame>,
}

impl Bridge {
    /// The radio was tuned. `unsettled`: seconds of samples that can still be of the time before.
    pub fn tuned(&mut self, unsettled: f64) {
        (self.due, self.unsettled) = (true, unsettled);
    }

    /// The frames to play for `frames` at `rate`. `missing`: frames that the reserve of the card is short of (None: it
    /// ran dry, so the last sound is over since a while).
    pub fn play<'a>(&'a mut self, frames: &'a [Frame], rate: f64, missing: impl FnOnce() -> Option<usize>) -> &'a [Frame] {
        if frames.is_empty() {
            return frames;
        }
        let n = |s: f64| (s * rate) as usize;
        self.out.clear();
        if std::mem::take(&mut self.due) {
            let gap = missing();
            self.fall.clear();
            if gap.is_some() {
                let len = self.last.len().min(n(FALL_S));
                let first = self.last.len() - len;
                let fade = |(i, f): (usize, &Frame)| f.map(|v| v * (i as f32 + 0.5) / len as f32);
                self.fall.extend(self.last[first..].iter().enumerate().map(fade));
            }
            self.out.resize(gap.unwrap_or(0), [0.0; 2]);
            self.rise = Some(0);
        }
        if self.rise.is_none() && self.fall.is_empty() {
            self.keep(frames, n(FALL_S));
            return frames;
        }
        let (dead, len) = (n(DEAD_S + self.unsettled), n(RISE_S).max(1));
        let from = self.rise.unwrap_or(dead + len);
        self.out.extend(frames.iter().enumerate().map(|(i, f)| {
            let k = ((from + i) as f32 - dead as f32) / len as f32;
            f.map(|v| v * k.clamp(0.0, 1.0))
        }));
        for o in &mut self.out {
            let Some(f) = self.fall.pop() else { break };
            (o[0], o[1]) = (o[0] + f[0], o[1] + f[1]);
        }
        self.rise = Some(from + frames.len()).filter(|r| *r < dead + len);
        let out = std::mem::take(&mut self.out);
        self.keep(&out, n(FALL_S));
        self.out = out;
        &self.out
    }

    fn keep(&mut self, frames: &[Frame], n: usize) {
        self.last.extend_from_slice(&frames[frames.len().saturating_sub(n)..]);
        self.last.drain(..self.last.len().saturating_sub(n));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    fn tone(from: usize, n: usize) -> Vec<Frame> {
        (from..from + n).map(|i| [(i as f32 * std::f32::consts::TAU / 48.0).sin(); 2]).collect()
    }

    fn largest_step(x: &[Frame]) -> f32 {
        x.windows(2).map(|w| (w[1][0] - w[0][0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn without_a_tune_the_sound_is_as_it_is() {
        let mut b = Bridge::default();
        let x = tone(0, 500);
        assert_eq!(b.play(&x, RATE, || panic!("not asked")), x);
        assert_eq!(b.last.len(), 500);
        assert!(b.play(&[], RATE, || None).is_empty());
    }

    #[test]
    fn a_gap_has_no_click_and_keeps_its_time() {
        for (gap, block) in [(2000, 480), (0, 480), (2000, 100), (300, 2000)] {
            let mut b = Bridge::default();
            let mut all = b.play(&tone(0, 4800), RATE, || None).to_vec();
            b.tuned(0.0);
            // the tone goes on at another phase
            for k in 0..10 {
                all.extend_from_slice(b.play(&tone(4800 + 17 + k * block, block), RATE, || Some(gap)));
            }
            assert_eq!(all.len(), 4800 + gap + 10 * block, "the time of the gap, once");
            let normal = largest_step(&tone(0, 480));
            assert!(largest_step(&all) < 1.6 * normal, "gap {gap}: {} of {normal}", largest_step(&all));
            assert!(b.rise.is_none() && b.fall.is_empty());
            assert_eq!(all[all.len() - 100..], tone(4800 + 17 + 10 * block - 100, 100)[..], "as it is again");
        }
    }

    #[test]
    fn after_a_dry_card_the_sound_only_fades_in() {
        let mut b = Bridge::default();
        b.play(&tone(12, 960), RATE, || None);
        b.tuned(0.01);
        let y = b.play(&tone(12, 960), RATE, || None).to_vec();
        assert_eq!(y.len(), 960);
        assert!(y[..575].iter().all(|f| f[0].abs() < 0.01) && y[800..].iter().any(|f| f[0] > 0.9), "{:?}", &y[570..580]);
    }
}
