// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A tune over the network. The protocol has no answer to it and the samples do not say their frequency: what was on
//! the way when the command went out is of the old one, but had the label of the new one, so each carrier had a bend
//! in the waterfall. Certain is only this:
//! * what came before the command could be at the server and back (a round trip) is of the old frequency;
//! * after [`HOLD`] more the server gives the new one: the tuner takes 10 to 40 ms, and a server sends the samples in
//!   blocks of up to 55 ms (the 256 kB of librtlsdr at 2.4 MS/s).
//!
//! So `read` goes on with the old samples, then gives none, and starts again with the new ones.

use super::*;

/// From the round trip to the first sample that is surely of the new frequency.
const HOLD: Duration = Duration::from_millis(100);
/// On a busy computer old samples can still wait in the socket after that: the reader must have had all that had come
/// after the first part of [`HOLD`]. Not longer than this: a link that is always full never comes to that.
const BUSY_MAX: Duration = Duration::from_secs(1);
/// A round trip that was measured longer than this was a server that was slow to accept.
pub(super) const RTT_MAX: Duration = Duration::from_millis(400);

/// The tune that runs.
pub(super) struct Tune {
    /// The frequency of before.
    pub old: u32,
    sent: Instant,
    rtt: Duration,
    /// Queued samples that are of the old frequency.
    left: usize,
}

pub(super) fn freq_u32(f: Hz) -> u32 {
    if f.is_finite() {
        f.round().clamp(0.0, f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

impl RtlTcpSource {
    /// The protocol takes the frequency as u32 Hz: it is cut to 0 .. 4.29 GHz.
    pub(super) fn send_freq(&mut self, f: Hz) -> Result<u32> {
        let hz = freq_u32(f);
        self.tune = None;
        self.update(|s| s.freq = hz, &command_bytes(cmd::FREQ, hz))?;
        Ok(hz)
    }

    pub(super) fn begin_tune(&mut self, f: Hz) -> Result<Option<Hz>> {
        let old = lock(&self.shared.settings).freq;
        if freq_u32(f) == old && self.tune.is_none() {
            return Ok(Some(f64::from(old)));
        }
        let left = self.shared.queue.len();
        if let Err(e) = self.send_freq(f) {
            // the samples are still of before, and so is a connection that comes back
            lock(&self.shared.settings).freq = old;
            return Err(e);
        }
        self.tune = Some(Tune { old, sent: Instant::now(), rtt: *lock(&self.shared.rtt), left });
        Ok(None)
    }

    pub(super) fn tune_done(&mut self) -> Option<Hz> {
        let empty_at = *lock(&self.shared.empty_at);
        self.tune.take_if(|t| {
            let waited = t.sent.elapsed();
            waited >= t.rtt + HOLD && (empty_at >= t.sent + t.rtt + HOLD.mul_f64(0.4) || waited >= BUSY_MAX)
        })?;
        self.shared.queue.clear();
        Some(f64::from(lock(&self.shared.settings).freq))
    }

    /// The queued samples that `read` can give now, at most `n`.
    pub(super) fn readable(&mut self, n: usize) -> usize {
        let Some(t) = &mut self.tune else { return n };
        if t.sent.elapsed() < t.rtt {
            t.left = self.shared.queue.len();
        }
        let n = n.min(t.left);
        t.left -= n;
        n
    }
}
