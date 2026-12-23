// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The DC spot of one capture of a sweep: the bins that the spike of the
//! radio covers are drawn over from the bins next to them. Only those: the
//! engine removes the mean of the samples, so on most captures nothing but
//! noise and signals is left there, and a fixed wide patch is a flat, dark
//! stripe in the middle of every step.

/// A bin this far over the bins beside the spot is part of the spike (dB).
const OVER_DB: f32 = 4.0;
/// Bins on each side of the spot that give the level around it.
const FLANK: usize = 16;

fn median(v: &mut [f32]) -> f32 {
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

/// Fill the spot at bin `d` of `pw` (dB) with a line between its
/// neighbours: always `core` bins on each side of `d`, and as far as
/// `most` bins while the power stays over the level beside the spot.
/// Nothing is done when the spot is not whole in `pw`.
pub(super) fn fill(pw: &mut [f32], d: i64, core: usize, most: usize) {
    let most = most.max(core);
    let n = pw.len();
    let Ok(d) = usize::try_from(d) else { return };
    if d <= most + 1 || d + most + 2 >= n {
        return;
    }
    let (a, b) = (d - most, d + most);
    let mut side: Vec<f32> = pw[a.saturating_sub(FLANK)..a].to_vec();
    side.extend_from_slice(&pw[b + 1..(b + 1 + FLANK).min(n)]);
    let limit = median(&mut side) + OVER_DB;
    // five bins together: a noisy bin neither ends the spike nor makes it wider
    let over = |k: usize| median(&mut [pw[k - 2], pw[k - 1], pw[k], pw[k + 1], pw[k + 2]]) > limit;
    let grow = |at: &dyn Fn(usize) -> usize| (core + 1..=most).find(|&k| !over(at(k))).map_or(most, |k| k - 1);
    let lo = d - grow(&|k| d - k);
    let hi = d + grow(&|k| d + k);
    let (from, to) = (pw[lo - 1], pw[hi + 1]);
    let len = (hi - lo + 2) as f32;
    for (k, v) in pw[lo..=hi].iter_mut().enumerate() {
        *v = from + (to - from) * (k + 1) as f32 / len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise of ±2 dB around -90 dB.
    fn noise(n: usize) -> Vec<f32> {
        let mut s = 7u32;
        (0..n)
            .map(|_| {
                s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
                -92.0 + (s >> 16) as f32 / 65536.0 * 4.0
            })
            .collect()
    }

    fn changed(a: &[f32], b: &[f32]) -> Vec<usize> {
        (0..a.len()).filter(|&i| a[i] != b[i]).collect()
    }

    #[test]
    fn noise_around_the_spot_is_left_as_it_is() {
        let x = noise(4096);
        let mut y = x.clone();
        fill(&mut y, 2048, 2, 41);
        let c = changed(&x, &y);
        assert!(c.iter().all(|&i| (2046..=2050).contains(&i)), "{c:?}");
    }

    #[test]
    fn a_wide_spike_is_filled_whole_and_a_signal_beside_it_stays() {
        let mut x = noise(4096);
        for k in -20i32..=20 {
            x[(2048 + k) as usize] += 40.0 - 1.5 * k.abs() as f32;
        }
        for v in &mut x[2075..2080] {
            *v += 30.0;
        }
        let mut y = x.clone();
        fill(&mut y, 2048, 2, 41);
        assert!(y[2026..=2070].iter().all(|&v| v < -85.0), "{:?}", &y[2026..=2070]);
        assert_eq!(x[2075..2080], y[2075..2080]);
    }

    #[test]
    fn a_spot_at_the_edge_is_left() {
        let x = noise(64);
        for d in [-5, 0, 3, 62, 80] {
            let mut y = x.clone();
            fill(&mut y, d, 2, 5);
            assert_eq!(x, y);
        }
    }
}
