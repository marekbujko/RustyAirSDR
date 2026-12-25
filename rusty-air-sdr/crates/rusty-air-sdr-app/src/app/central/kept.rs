// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What the user listens to while a drag of the picture moves the radio: the channel stays on its frequency. At the
//! edge of the band it can stay no longer: there it rests, the edge takes it along, and a line on the picture says so.
//! All of the rule is in this file.

use super::super::RustyAirSdrApp;
use crate::widgets::spectrum::INSIDE_FRAC;
use egui::{Align2, Color32, FontId, Painter, Rect, pos2};
use rusty_air_sdr_core::Hz;

/// False: the other rule. The channel stays at its place on the screen, and tunes through the band.
const KEEP: bool = true;

/// At the edge the channel moves in steps of at most this many points: it rests there for the eye.
const REST_X: f64 = 2.0;
const HINT: [&str; 2] = ["Edge of the band:", "the channel moves along"];

/// The offset of the channel after a drag moved the radio's centre by `moved`: on its frequency, inside `lo..hi`. A
/// channel that was already farther out is not pushed in, and can come in.
fn kept_offset(offset: Hz, moved: Hz, (lo, hi): (Hz, Hz)) -> Hz {
    (offset - moved).clamp(lo.min(offset), hi.max(offset))
}

impl RustyAirSdrApp {
    /// The part of the band where a channel can stay, Hz from the centre: where a click still moves only the channel,
    /// and between the filter edges of the radio when it tells them.
    fn room(&self) -> (Hz, Hz) {
        let half = INSIDE_FRAC * self.band().rate;
        let (lo, hi) = self.snap.usable.unwrap_or((-half, half));
        (lo.clamp(-half, 0.0), hi.clamp(0.0, half))
    }

    /// The offset for a drag that moved the radio's centre by `moved`.
    pub(super) fn keep_channel(&mut self, moved: Hz, hz_per_px: f64) {
        if !KEEP {
            return;
        }
        let (want, room) = (self.s.offset - moved, self.room());
        let kept = kept_offset(self.s.offset, moved, room);
        self.at_edge = (kept - want).abs() >= 0.01;
        self.s.offset = if self.at_edge {
            // it goes with the edge, from step to step
            let step = crate::format::drag_step(self.s.step(), REST_X * hz_per_px);
            let inside = |o: &Hz| o.abs() <= kept.abs();
            [0.0, -step, step].map(|d| self.on_step(kept + d, step)).into_iter().find(inside).unwrap_or(kept)
        } else {
            kept
        };
    }

    /// While the finger or the button is down and the edge has the channel (at screen `x`): why it moves.
    pub(super) fn edge_hint(&mut self, painter: &Painter, rect: Rect, x: f32) {
        self.at_edge &= painter.ctx().input(|i| i.any_touches() || i.pointer.any_down());
        if !self.at_edge || rect.height() < 60.0 {
            return;
        }
        // beside the line of the channel, on the side of the band
        let left = x < rect.center().x;
        let (at, align) = if left { (x.max(rect.left()) + 8.0, Align2::LEFT_CENTER) } else { (x.min(rect.right()) - 8.0, Align2::RIGHT_CENTER) };
        let text = painter.layout_no_wrap(HINT.join("\n"), FontId::proportional(13.0), Color32::WHITE);
        let place = align.anchor_size(pos2(at, rect.center().y), text.size());
        painter.rect_filled(place.expand(4.0), 3.0, Color32::from_black_alpha(190));
        painter.galley(place.min, text, Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::kept_offset;

    #[test]
    fn the_channel_keeps_its_frequency_until_the_edge_of_the_band() {
        let room = (-1.08e6, 1.08e6);
        assert_eq!(kept_offset(200e3, 50e3, room), 150e3);
        assert_eq!(kept_offset(200e3, -500e3, room), 700e3);
        // the edge takes it along, on both sides
        assert_eq!(kept_offset(200e3, 1.5e6, room), -1.08e6);
        assert_eq!(kept_offset(-1.08e6, 10e3, room), -1.08e6);
        assert_eq!(kept_offset(1.08e6, -10e3, room), 1.08e6);
        // a channel nearer to the end of the band is not pushed in, and can come in
        assert_eq!(kept_offset(1.15e6, -10e3, room), 1.15e6);
        assert_eq!(kept_offset(1.15e6, 10e3, room), 1.14e6);
        // the filter of the radio is not even
        assert_eq!(kept_offset(200e3, 500e3, (-100e3, 300e3)), -100e3);
    }
}
