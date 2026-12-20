// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Helpers of the scan tap: the random shift of a step (continuous
//! partitioning) and the events it sends.

use super::*;

impl FastScanTap {
    /// A random shift of the step now inside its [`FastScanner::tune_slack`]
    /// (0 when it has none), in whole bins.
    pub(super) fn jitter_hz(&mut self) -> f64 {
        let Some(sc) = self.sc.as_ref() else { return 0.0 };
        let p = sc.plan();
        let Some((lo, hi)) = sc.tune_slack(p.order[self.pos]) else { return 0.0 };
        // xorshift64*
        let x = &mut self.jitter;
        *x ^= *x >> 12;
        *x ^= *x << 25;
        *x ^= *x >> 27;
        let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
        let d = lo + (r % (hi - lo + 1) as u64) as i64;
        d as f64 * p.bin_hz
    }

    pub(super) fn send_captures(&self, caps: Vec<Capture>) {
        for c in caps {
            let _ = self.ev_tx.try_send(FastScanEvent::Capture(Box::new(c)));
        }
    }

    pub(super) fn send_hits(&self, ev: Vec<HitEvent>) {
        for e in ev {
            let _ = self.ev_tx.try_send(match e {
                HitEvent::Start(h) => FastScanEvent::HitStart(h),
                HitEvent::End(h) => FastScanEvent::HitEnd(h),
            });
        }
    }
}
