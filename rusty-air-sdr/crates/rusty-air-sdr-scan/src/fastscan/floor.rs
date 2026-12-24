// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The noise floor of the scan (C++ `fastscan/floor.cpp`).
//!
//! [`DynamicFloor`]: one floor value per bin of the joined trace. It goes
//! down fast when a look is below it and up slowly when a look is above it,
//! so it settles on a low percentile of the noise. A look far above it (a
//! signal) does not raise it. When most bins of a step move together (a
//! gain change) the whole step moves at once.
//!
//! [`HopCalibration`]: the shape that all steps have (edge roll-off, the DC
//! spot), as a running median per position in the step. It is removed
//! before the floor and the detector see the step.

/// Rates and limits of the floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloorParams {
    pub attack_db_per_s: f64,
    pub release_db_per_s: f64,
    pub fast_fall_db: f64,
    pub outlier_db: f64,
    pub max_step_db: f64,
    pub jump_db: f32,
    pub max_dt_s: f64,
}

impl Default for FloorParams {
    fn default() -> Self {
        FloorParams {
            attack_db_per_s: 0.1,
            release_db_per_s: 0.3,
            fast_fall_db: 3.0,
            outlier_db: 6.0,
            max_step_db: 3.0,
            jump_db: 3.0,
            max_dt_s: 5.0,
        }
    }
}

/// See the module text.
#[derive(Debug, Clone, Default)]
pub struct DynamicFloor {
    p: FloorParams,
    floor: Vec<f32>,
    last: Vec<f64>,
    seen: Vec<bool>,
    tmp: Vec<f32>,
    under: Vec<usize>,
}

impl DynamicFloor {
    pub fn configure(&mut self, bins: usize, p: FloorParams) {
        self.p = p;
        self.floor = vec![-150.0; bins];
        self.last = vec![0.0; bins];
        self.seen = vec![false; bins];
    }

    pub fn floors(&self) -> &[f32] {
        &self.floor
    }

    /// The floor of bin `b`, or `or` when it was never seen.
    pub fn floor_or(&self, b: usize, or: f32) -> f32 {
        if self.seen.get(b).copied().unwrap_or(false) {
            self.floor[b]
        } else {
            or
        }
    }

    /// `x`: dB of the bins from `first`. A bin seen for the first time
    /// starts at min(x - 1, `seed_max`): give the median of the step, so a
    /// signal that is there from the first look is not its own floor.
    pub fn update(&mut self, first: usize, x: &[f32], now: f64, seed_max: f32) {
        if first >= self.floor.len() {
            return;
        }
        let n = x.len().min(self.floor.len() - first);
        self.tmp.clear();
        for (i, &v) in x.iter().enumerate().take(n) {
            if self.seen[first + i] {
                self.tmp.push(v - self.floor[first + i]);
            }
        }
        let mut shift = 0.0;
        if self.tmp.len() >= 16 && self.tmp.len() * 2 >= n {
            let k = self.tmp.len() / 2;
            let (_, m, _) = self.tmp.select_nth_unstable_by(k, f32::total_cmp);
            if m.abs() > self.p.jump_db {
                shift = *m;
            }
        }
        // the bins under a signal (left alone below), and how the others moved
        let (mut moved, mut free) = (0.0f64, 0u32);
        self.under.clear();
        for (i, &v) in x.iter().enumerate().take(n) {
            let b = first + i;
            if !self.seen[b] {
                self.floor[b] = (v - 1.0).min(seed_max);
                self.seen[b] = true;
                self.last[b] = now;
                continue;
            }
            let dt = (now - self.last[b]).clamp(0.0, self.p.max_dt_s);
            self.last[b] = now;
            // a bin that is at its floor already (the noise beside a wide
            // signal that ended) does not go away from it with the others
            let d0 = f64::from(v - self.floor[b]);
            let leaves = d0.abs() <= self.p.outlier_db && (d0 - f64::from(shift)).abs() > d0.abs();
            let mut f = self.floor[b] + if leaves { 0.0 } else { shift };
            let d = f64::from(v - f);
            if d < -self.p.fast_fall_db {
                f += (d * 0.5) as f32;
            } else if d < 0.0 {
                f += d.max(-self.p.release_db_per_s * dt) as f32;
            } else if d <= self.p.outlier_db {
                f += d.min(self.p.max_step_db).min(self.p.attack_db_per_s * dt) as f32;
            } else {
                self.under.push(b);
                continue;
            }
            moved += f64::from(f - self.floor[b]);
            free += 1;
            self.floor[b] = f;
        }
        // Under a signal the floor goes with that of the other bins. A shift
        // of the whole step taken from the noise of a short look is undone in
        // the bins that see the noise; the others kept every one of them, up
        // to the top of a steady signal, which was then no signal any more.
        let by = if free > 0 { (moved / f64::from(free)) as f32 } else { shift };
        for &b in &self.under {
            self.floor[b] += by;
        }
    }
}

/// See the module text.
#[derive(Debug, Clone, Default)]
pub struct HopCalibration {
    prof: Vec<f32>,
    tmp: Vec<f32>,
    n: u32,
}

impl HopCalibration {
    pub fn configure(&mut self, bins_per_hop: usize) {
        self.prof = vec![0.0; bins_per_hop];
        self.tmp = vec![0.0; bins_per_hop];
        self.n = 0;
    }

    /// `x` (one step) minus the common shape, in place. The shape is
    /// updated with this step.
    #[allow(clippy::needless_range_loop)]
    pub fn apply(&mut self, x: &mut [f32]) {
        let n = self.prof.len().min(x.len());
        if n == 0 {
            return;
        }
        for i in 0..n {
            self.tmp[i] = x[i] - self.prof[i];
        }
        let (_, level, _) = self.tmp[..n].select_nth_unstable_by(n / 2, f32::total_cmp);
        let level = *level;
        let step = (3.0 / (self.n + 1) as f32).max(0.05);
        for i in 0..n {
            let r = x[i] - level;
            if r > self.prof[i] {
                self.prof[i] += step;
            } else if r < self.prof[i] {
                self.prof[i] -= step;
            }
        }
        self.n += 1;
        for i in 0..n {
            x[i] -= self.prof[i];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wide signal is on, then off: the shift down of the whole step took the bins beside it, which were at the noise
    /// already, far under it, and they stayed a false signal.
    #[test]
    fn the_floor_beside_a_wide_signal_stays_when_it_ends() {
        let mut f = DynamicFloor::default();
        f.configure(64, FloorParams::default());
        for k in 0..300 {
            let wide = (100..200).contains(&k);
            let look: Vec<f32> = (0..64).map(|i| if wide && i < 40 { -40.0 } else { -80.0 }).collect();
            f.update(0, &look, f64::from(k) * 0.02, -80.0);
        }
        assert!(f.floors().iter().all(|v| (-84.0..-76.0).contains(v)), "{:?}", f.floors());
    }

    /// Short looks: the median of the noise jumps by more than `jump_db` now and then, and the whole step with it.
    /// Under a steady signal those jumps added up until the floor stood at its top.
    #[test]
    fn the_floor_under_a_steady_signal_stays_with_the_noise() {
        let mut f = DynamicFloor::default();
        f.configure(64, FloorParams::default());
        let mut seed = 1u64;
        let mut look = [0.0f32; 64];
        for k in 0..4000 {
            let up = if k % 10 == 9 { 4.5 } else { 0.0 };
            for (i, v) in look.iter_mut().enumerate() {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let r = (seed >> 40) as f32 / (1u64 << 24) as f32;
                *v = if (20..26).contains(&i) { -20.0 } else { -80.0 + 4.0 * r + up };
            }
            f.update(0, &look, f64::from(k) * 0.004, -80.0);
        }
        assert!(f.floors().iter().all(|v| (-86.0..-72.0).contains(v)), "{:?}", f.floors());
    }
}
