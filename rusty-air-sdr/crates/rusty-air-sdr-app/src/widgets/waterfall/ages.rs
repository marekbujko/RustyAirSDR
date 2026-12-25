// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! When the rows of the waterfall came, for the scale "seconds ago". While the radio is tuned again and again, or on a
//! slow computer, fewer rows come than the engine wants to make.

use super::Waterfall;
use std::collections::VecDeque;

/// A row this close to its time in the frame rate counts as in time (seconds): the marks of the scale stand still.
const JITTER_S: f64 = 0.1;

#[derive(Default)]
pub(super) struct Ages {
    /// The clock of the window at this frame, and the time between two rows, seconds.
    now: f64,
    period: f64,
    /// Newest first.
    rows: VecDeque<f64>,
}

impl Ages {
    pub fn push(&mut self, height: usize) {
        let due = self.rows.front().map(|t| t + self.period);
        let t = due.filter(|d| (self.now - d).abs() <= JITTER_S.max(self.period / 2.0)).unwrap_or(self.now);
        self.rows.push_front(t);
        self.rows.truncate(height);
    }

    /// The rows that came in the last `s` seconds before the newest one.
    fn rows_in(&self, s: f64) -> f64 {
        let Some(&new) = self.rows.front() else { return s / self.period.max(1e-3) };
        let n = self.rows.partition_point(|t| new - t < s - 1e-6);
        match self.rows.back() {
            // the rows that did not come yet, at the wanted speed
            Some(old) if n == self.rows.len() => (n - 1) as f64 + (s - (new - old)) / self.period.max(1e-3),
            _ => n as f64,
        }
    }
}

impl Waterfall {
    /// The clock of the window (seconds) and the rows a second that are to come: before [`Waterfall::feed`].
    pub fn set_clock(&mut self, now: f64, rows_per_sec: f32) {
        (self.ages.now, self.ages.period) = (now, 1.0 / f64::from(rows_per_sec.max(1e-3)));
    }

    /// How many rows above the picture of `s` seconds ago.
    pub fn rows_in(&self, s: f32) -> f32 {
        self.ages.rows_in(f64::from(s)) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_and_slow_rows_have_their_time() {
        let mut a = Ages { period: 0.1, ..Ages::default() };
        assert_eq!(a.rows_in(2.0), 20.0, "nothing yet: the wanted speed");
        // 1 s of rows that come a little early or late, 3 s without one, 1 s of rows
        for k in 0..11 {
            a.now = 10.0 + 0.1 * f64::from(k) + if k % 2 == 0 { 0.03 } else { -0.03 };
            a.push(100);
        }
        a.now = 14.0;
        for _ in 0..11 {
            a.push(100);
            a.now += 0.1;
        }
        assert_eq!([0.5, 1.0, 2.0, 3.9, 4.45].map(|s| a.rows_in(s)), [5.0, 10.0, 11.0, 11.0, 16.0]);
        // below the oldest row: as if they had come
        assert!((a.rows_in(6.0) - 31.0).abs() < 0.5, "{}", a.rows_in(6.0));
        a.push(5);
        assert_eq!(a.rows.len(), 5);
    }
}
