// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! From the radio's bytes to samples, on the reader thread.

use super::iqbalancer::IqBalancer;
use crate::feed;
use rusty_air_sdr_core::Complex32;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// What the tuning tells the reader thread.
#[derive(Debug)]
pub struct Mix {
    /// Where the wanted centre is in the stream (f64 bits, Hz).
    offset: AtomicU64,
    /// The LO moved: the balancer must measure again.
    lo_moved: AtomicBool,
}

impl Mix {
    /// For an LO just set.
    pub fn new(offset: f64) -> Arc<Mix> {
        Arc::new(Mix {
            offset: AtomicU64::new(offset.to_bits()),
            lo_moved: AtomicBool::new(true),
        })
    }

    pub fn set(&self, offset: f64, lo_moved: bool) {
        self.offset.store(offset.to_bits(), Ordering::Relaxed);
        if lo_moved {
            self.lo_moved.store(true, Ordering::Relaxed);
        }
    }

    pub fn offset(&self) -> f64 {
        f64::from_bits(self.offset.load(Ordering::Relaxed))
    }

    /// True once after each move of the LO.
    pub fn take_lo_moved(&self) -> bool {
        self.lo_moved.swap(false, Ordering::Relaxed)
    }
}

/// Signed 16-bit samples, Q before I, times `gain`; with `zero_if` through the
/// IQ balancer (which also removes the DC); then a mixer by the offset.
/// `block`: the samples of one USB transfer, which the balancer gets in one
/// go; it gets less when a transfer came back short.
pub fn converter(
    rate: f64,
    gain: f32,
    zero_if: bool,
    block: usize,
    mix: Arc<Mix>,
) -> feed::Converter {
    let mut raw = feed::cs16_converter(32768.0 / gain);
    // blocks since the LO moved: the first one has the move in it, the second one tells the DC at the new frequency
    let mut moved = 0u8;
    let mut balancer = zero_if.then(IqBalancer::new);
    let mut phase = 0f64;
    let mut tmp = Vec::new();
    Box::new(move |b: &[u8], out: &mut Vec<Complex32>| {
        tmp.clear();
        raw(b, &mut tmp);
        for s in &mut tmp {
            *s = Complex32::new(s.im, s.re);
        }
        if let Some(iq) = &mut balancer {
            if mix.take_lo_moved() {
                iq.reset();
                moved = 2;
            }
            if moved == 1 {
                // else the DC of before runs out over some 13 ms, a line at the centre after each tune
                iq.start_dc(&tmp);
            }
            moved = moved.saturating_sub(1);
            for part in tmp.chunks_mut(block.max(1)) {
                iq.process(part);
            }
        }
        // the signal at the wanted centre is at the offset: move it to 0
        let step = -2.0 * std::f64::consts::PI * mix.offset() / rate;
        out.extend(tmp.iter().map(|&s| {
            let r = s * Complex32::new(phase.cos() as f32, phase.sin() as f32);
            phase = (phase + step) % (2.0 * std::f64::consts::PI);
            r
        }));
    })
}
