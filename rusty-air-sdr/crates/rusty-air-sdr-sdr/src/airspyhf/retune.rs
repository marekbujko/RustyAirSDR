// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A tune by hand while the samples go on. The radio takes the frequency at once (about 5 ms), but what waits in the
//! queue then is of the old one (13 to 20 ms, measured with an HF+ at 768 kS/s), and so is the first part of the block
//! that comes next. With the label of the new frequency each strong signal was in the waterfall twice.
//!
//! So `read` gives the queue with the old centre, leaves out the block with the change in it, and then the tune ends.

use crate::feed::Feed;
use rusty_air_sdr_core::{Complex32, Hz, Result};
use std::time::{Duration, Instant};

/// Nobody reads (the engine waits for the end of the tune): the old samples are thrown away after this time.
const UNREAD: Duration = Duration::from_millis(60);
/// The radio gives no samples: the tune ends without them.
const SILENT: Duration = Duration::from_secs(1);

/// The tune that runs.
pub(super) struct Tune {
    /// The centre of before.
    pub old: Hz,
    began: Instant,
    /// Samples of the queue that are of the old centre.
    left: usize,
    /// Samples after them with the change in them.
    mixed: usize,
}

impl Tune {
    /// The radio has just taken the new frequency. `block`: samples of one USB transfer.
    pub fn new(old: Hz, feed: &Feed, block: usize) -> Tune {
        Tune { old, began: Instant::now(), left: feed.queue.len(), mixed: block }
    }

    pub fn read(&mut self, feed: &Feed, out: &mut [Complex32]) -> Result<usize> {
        if self.left > 0 {
            let n = self.left.min(out.len());
            let n = feed.read(&mut out[..n])?;
            self.left -= n;
            return Ok(n);
        }
        while self.mixed > 0 {
            let n = self.mixed.min(out.len());
            let n = feed.read(&mut out[..n])?;
            if n == 0 {
                break;
            }
            self.mixed -= n;
        }
        Ok(0)
    }

    /// True when all that comes now is of the new centre.
    pub fn done(&mut self, feed: &Feed) -> bool {
        let t = self.began.elapsed();
        if t >= UNREAD {
            let mut waste = [Complex32::default(); 1024];
            while self.left + self.mixed > 0 {
                let part = if self.left > 0 { &mut self.left } else { &mut self.mixed };
                let n = feed.queue.pop_into(&mut waste[..(*part).min(1024)]);
                if n == 0 {
                    break;
                }
                *part -= n;
            }
        }
        self.left + self.mixed == 0 || t >= SILENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(v: f32, n: usize) -> Vec<Complex32> {
        vec![Complex32::new(v, 0.0); n]
    }

    #[test]
    fn the_queue_is_of_the_old_centre_and_the_block_with_the_change_is_left_out() {
        let feed = Feed::new("fake", 10_000);
        feed.push(&samples(1.0, 700));
        let mut t = Tune::new(1e6, &feed, 500);
        feed.push(&samples(2.0, 500));
        feed.push(&samples(3.0, 300));
        let (mut out, mut got) = (samples(0.0, 256), Vec::new());
        while t.left > 0 {
            assert!(!t.done(&feed));
            let n = t.read(&feed, &mut out).unwrap();
            got.extend_from_slice(&out[..n]);
        }
        assert_eq!(got, samples(1.0, 700));
        assert_eq!(t.read(&feed, &mut out).unwrap(), 0);
        assert!(t.done(&feed));
        assert_eq!(feed.read(&mut out).unwrap(), 256);
        assert_eq!(out, samples(3.0, 256));
    }

    #[test]
    fn it_also_ends_when_nobody_reads_and_when_the_radio_is_silent() {
        let feed = Feed::new("fake", 10_000);
        feed.push(&samples(1.0, 3000));
        let mut t = Tune::new(1e6, &feed, 500);
        t.began -= UNREAD;
        // the block with the change has not come yet
        assert!(!t.done(&feed) && feed.queue.is_empty());
        feed.push(&samples(2.0, 500));
        feed.push(&samples(3.0, 10));
        assert!(t.done(&feed));
        assert_eq!(feed.queue.len(), 10);
        let feed = Feed::new("fake", 10_000);
        let mut t = Tune::new(1e6, &feed, 500);
        assert!(!t.done(&feed));
        t.began -= SILENT;
        assert!(t.done(&feed));
    }
}
