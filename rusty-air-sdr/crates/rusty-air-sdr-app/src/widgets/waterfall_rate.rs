// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! How fast the waterfall scrolls: a row for every spectrum frame, or one
//! row for a group of frames (down to one row every few seconds, for
//! watching a band for a long time). The frames of a group are not
//! dropped: their row holds the highest level of each column ("Peaks", a
//! short burst still shows) or the mean power ("Average", smoother noise).

use super::waterfall_detail::DetailRow;
use serde::{Deserialize, Serialize};

/// The rows a second that can be picked; 0 is a row for every frame.
pub const ROW_RATES: [f32; 9] = [0.0, 10.0, 5.0, 2.0, 1.0, 0.5, 0.2, 0.1, 1.0 / 30.0];

/// How the frames of one row are put together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RowCombine {
    /// The highest level of each column: nothing short is lost.
    #[default]
    Peak,
    /// The mean power of each column: the noise is smoother.
    Mean,
}

/// "Every frame", "10 / s", "1 / s", "1 per 5 s".
pub fn rate_text(rate: f32) -> String {
    if rate <= 0.0 {
        "Every frame".to_owned()
    } else if rate >= 1.0 {
        format!("{rate:.0} / s")
    } else {
        format!("1 per {:.0} s", 1.0 / rate)
    }
}

/// The frames that make one row at `rate` rows a second when the spectrum
/// comes `fps` times a second (1: every frame).
pub fn frames_per_row(rate: f32, fps: f32) -> u64 {
    if !(rate > 0.0 && fps > 0.0 && rate.is_finite() && fps.is_finite()) || rate >= fps {
        return 1;
    }
    (fps / rate).round().max(1.0) as u64
}

/// The rows a second that the waterfall gets at `rate` (0: every frame).
pub fn rows_per_sec(rate: f32, fps: f32) -> f32 {
    fps / frames_per_row(rate, fps) as f32
}

/// One running row: its columns (dB for peaks, power for the mean), how
/// many frames it holds, and what it is of (its size, part of the band and
/// FFT): a frame of something else starts it again.
#[derive(Debug, Default)]
struct Acc {
    v: Vec<f32>,
    n: u32,
    key: (usize, u64, u64, usize),
    out: Vec<f32>,
}

impl Acc {
    fn add(&mut self, row: &[f32], key: (usize, u64, u64, usize), how: RowCombine) {
        if self.key != key || self.v.len() != row.len() {
            (self.key, self.n) = (key, 0);
        }
        if self.n == 0 {
            self.v.clear();
            self.v.extend(row.iter().map(|&x| match how {
                RowCombine::Peak => x,
                RowCombine::Mean => pow(x),
            }));
        } else {
            for (a, &x) in self.v.iter_mut().zip(row) {
                match how {
                    RowCombine::Peak => *a = if x.is_nan() { *a } else { a.max(x) },
                    RowCombine::Mean => *a += pow(x),
                }
            }
        }
        self.n += 1;
    }

    /// The centre went up by `part` of the row: what is there moves to its frequencies.
    fn shift(&mut self, part: f64, how: RowCombine) {
        let (len, k) = (self.v.len(), (part * self.v.len() as f64).round());
        let empty = match how {
            RowCombine::Peak => f32::NEG_INFINITY,
            RowCombine::Mean => 0.0,
        };
        let by = k.abs().min(len as f64) as usize;
        if k > 0.0 {
            self.v.rotate_left(by);
            self.v[len - by..].fill(empty);
        } else {
            self.v.rotate_right(by);
            self.v[..by].fill(empty);
        }
    }

    /// The row of the frames added since the last one (in dB).
    fn take(&mut self, how: RowCombine) -> &[f32] {
        let n = self.n.max(1) as f32;
        self.out.clear();
        self.out.extend(self.v.iter().map(|&a| match how {
            RowCombine::Peak => a,
            // a column without data in every frame stays without data
            RowCombine::Mean if a > 0.0 => 10.0 * (a / n).log10(),
            RowCombine::Mean => f32::NEG_INFINITY,
        }));
        self.n = 0;
        &self.out
    }
}

fn pow(v: f32) -> f32 {
    if v.is_finite() { 10f32.powf(v / 10.0) } else { 0.0 }
}

fn key(len: usize, span: (f64, f64), fft: usize) -> (usize, u64, u64, usize) {
    (len, span.0.to_bits(), span.1.to_bits(), fft)
}

/// Puts the frames of the spectrum together into the rows of a slower
/// waterfall: the band's and that of the detail of the zoomed part.
#[derive(Debug, Default)]
pub struct RowGroup {
    band: Acc,
    fine: Acc,
    /// `spectrum_seq` of the first frame of the running row.
    first: Option<u64>,
    how: Option<RowCombine>,
}

impl RowGroup {
    /// The radio's centre went up by `part` of the band: the running row goes on at its frequencies.
    pub fn shift(&mut self, part: f64) {
        self.band.shift(part, self.how.unwrap_or_default());
        self.fine.n = 0;
    }

    /// Forget the running row (a new source).
    pub fn reset(&mut self) {
        self.first = None;
        self.band.n = 0;
        self.fine.n = 0;
    }

    /// Add the frame `seq`. When it ends a row of `frames` frames, gives
    /// the band's row and the detail's (`fresh` when a fresh detail went
    /// into it). The sequence numbers count the frames the engine made, so
    /// a frame the screen skipped still counts for the time of the row.
    pub fn add<'a>(&'a mut self, spectrum: &[f32], seq: u64, detail: Option<DetailRow<'a>>, frames: u64, how: RowCombine) -> Option<(&'a [f32], Option<DetailRow<'a>>)> {
        // a new engine counts from 0 again, another combining starts anew
        if self.first.is_some_and(|f| seq < f) || self.how != Some(how) {
            self.reset();
            self.how = Some(how);
        }
        let first = *self.first.get_or_insert(seq);
        self.band.add(spectrum, key(spectrum.len(), (0.0, 1.0), 0), how);
        if let Some(d) = detail.filter(|d| d.fresh && !d.db.is_empty()) {
            self.fine.add(d.db, key(d.db.len(), d.span, d.fft), how);
        }
        if seq + 1 < first + frames.max(1) {
            return None;
        }
        self.first = None;
        let row = self.band.take(how);
        let detail = detail.map(|d| {
            let k = key(d.db.len(), d.span, d.fft);
            if self.fine.n > 0 && self.fine.key == k {
                // the detail of the frames of this row
                DetailRow { db: self.fine.take(how), fresh: true, ..d }
            } else {
                // none of this part: the band's row stands for it
                self.fine.n = 0;
                DetailRow { fresh: false, ..d }
            }
        });
        Some((row, detail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_and_texts() {
        assert_eq!(frames_per_row(0.0, 30.0), 1);
        assert_eq!(frames_per_row(60.0, 30.0), 1);
        assert_eq!(frames_per_row(1.0, 30.0), 30);
        assert_eq!(frames_per_row(0.1, 30.0), 300);
        assert_eq!(frames_per_row(f32::NAN, 30.0), 1);
        assert_eq!(rows_per_sec(0.0, 30.0), 30.0);
        assert!((rows_per_sec(2.0, 25.0) - 25.0 / 13.0).abs() < 1e-6);
        assert_eq!(rate_text(0.0), "Every frame");
        assert_eq!(rate_text(10.0), "10 / s");
        assert_eq!(rate_text(0.2), "1 per 5 s");
        assert_eq!(rate_text(1.0 / 30.0), "1 per 30 s");
    }

    #[test]
    fn a_row_of_peaks_keeps_a_short_burst() {
        let mut g = RowGroup::default();
        for seq in 0..9u64 {
            let mut f = vec![-90.0; 4];
            if seq == 3 {
                f[2] = -40.0;
            }
            assert!(g.add(&f, seq, None, 10, RowCombine::Peak).is_none());
        }
        let (row, d) = g.add(&[-90.0; 4], 9, None, 10, RowCombine::Peak).unwrap();
        assert_eq!(row, &[-90.0, -90.0, -40.0, -90.0]);
        assert!(d.is_none());
        // the next row starts empty
        assert!(g.add(&[-80.0; 4], 10, None, 2, RowCombine::Peak).is_none());
        assert_eq!(g.add(&[-85.0; 4], 11, None, 2, RowCombine::Peak).unwrap().0, &[-80.0; 4]);
    }

    #[test]
    fn a_mean_row_is_the_mean_power_and_keeps_no_data() {
        let mut g = RowGroup::default();
        g.add(&[-90.0, f32::NEG_INFINITY], 0, None, 2, RowCombine::Mean);
        let (row, _) = g.add(&[-80.0, f32::NEG_INFINITY], 1, None, 2, RowCombine::Mean).unwrap();
        assert!((row[0] + 82.6).abs() < 0.1, "{}", row[0]);
        assert_eq!(row[1], f32::NEG_INFINITY);
    }

    #[test]
    fn skipped_frames_count_and_a_new_engine_starts_again() {
        let mut g = RowGroup::default();
        assert!(g.add(&[-90.0], 100, None, 30, RowCombine::Peak).is_none());
        // the screen missed frames 101..128: the row is still one second
        assert!(g.add(&[-90.0], 129, None, 30, RowCombine::Peak).is_some());
        assert!(g.add(&[-90.0], 130, None, 30, RowCombine::Peak).is_none());
        // the engine started again at 0: a new row from there
        assert!(g.add(&[-70.0], 0, None, 2, RowCombine::Peak).is_none());
        assert_eq!(g.add(&[-75.0], 1, None, 2, RowCombine::Peak).unwrap().0, &[-70.0]);
    }

    #[test]
    fn the_detail_row_is_of_the_same_frames() {
        let mut g = RowGroup::default();
        let d = |db: &'static [f32], fresh| DetailRow { db, span: (0.4, 0.6), fft: 64, fresh, moved: 0.0 };
        g.add(&[-90.0; 2], 0, Some(d(&[-90.0, -50.0, -90.0], true)), 3, RowCombine::Peak);
        g.add(&[-90.0; 2], 1, Some(d(&[-90.0, -90.0, -60.0], false)), 3, RowCombine::Peak);
        let (_, det) = g.add(&[-90.0; 2], 2, Some(d(&[-95.0, -90.0, -70.0], true)), 3, RowCombine::Peak).unwrap();
        let det = det.unwrap();
        assert!(det.fresh);
        // the frame that was not fresh is left out
        assert_eq!(det.db, &[-90.0, -50.0, -70.0]);
        // a row with no fresh detail gives the band's row for it
        g.add(&[-90.0; 2], 3, Some(d(&[-1.0; 3], false)), 1, RowCombine::Peak);
        let (_, det) = g.add(&[-90.0; 2], 4, Some(d(&[-1.0; 3], false)), 1, RowCombine::Peak).unwrap();
        assert!(!det.unwrap().fresh);
    }
}
