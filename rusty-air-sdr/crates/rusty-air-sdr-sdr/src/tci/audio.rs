// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Receiver audio from a TCI server that gives no IQ, turned into IQ.

use super::{HEADER, RX_AUDIO_STREAM, block_head, values};
use rusty_air_sdr_core::Complex32;

/// The receiver audio of a stream block for receiver `rx` (the left
/// channel of stereo, or mono when the block says one channel); None when
/// it is not one. wfview leaves the channel field unset, so anything but 1
/// is taken as stereo, which is what every TCI server sends by default.
pub fn audio_block(m: &[u8], rx: u32, out: &mut Vec<f32>) -> Option<u32> {
    let h = block_head(m)?;
    if h.kind != RX_AUDIO_STREAM || h.receiver != rx {
        return None;
    }
    let step = if h.channels == 1 { 1 } else { 2 };
    out.extend(values(&m[HEADER..], h.format).step_by(step));
    Some(h.rate)
}

/// Receiver audio as IQ: the analytic signal of the audio (a Hilbert FIR
/// beside a matching delay), so a tone `f` Hz above the dial sits at `+f`
/// in the spectrum, as in IQ centred on the dial. In a lower sideband mode
/// the spectrum is mirrored so a tone sits at `-f`.
pub struct AudioIq {
    taps: Vec<f32>,
    hist: Vec<f32>,
    pos: usize,
    pub lower: bool,
}

impl AudioIq {
    const LEN: usize = 127;

    pub fn new() -> AudioIq {
        let n = Self::LEN;
        let mid = (n / 2) as isize;
        let taps = (0..n)
            .map(|k| {
                let t = k as isize - mid;
                if t % 2 == 0 {
                    0.0
                } else {
                    let w = 0.54
                        - 0.46 * (2.0 * std::f64::consts::PI * k as f64 / (n - 1) as f64).cos();
                    (2.0 / (std::f64::consts::PI * t as f64) * w) as f32
                }
            })
            .collect();
        AudioIq {
            taps,
            hist: vec![0.0; n],
            pos: 0,
            lower: false,
        }
    }

    pub fn push(&mut self, audio: &[f32], out: &mut Vec<Complex32>) {
        let n = Self::LEN;
        for &x in audio {
            self.hist[self.pos] = x;
            self.pos = (self.pos + 1) % n;
            // hist[pos] is now the oldest sample
            let mut q = 0.0f32;
            for (k, t) in self.taps.iter().enumerate() {
                if *t != 0.0 {
                    q += t * self.hist[(self.pos + n - 1 - k) % n];
                }
            }
            let i = self.hist[(self.pos + n - 1 - n / 2) % n];
            out.push(Complex32::new(i, if self.lower { -q } else { q }));
        }
    }
}

impl Default for AudioIq {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether a TCI modulation name is a lower sideband one.
pub fn lower_sideband(m: &str) -> bool {
    matches!(m.to_ascii_lowercase().as_str(), "lsb" | "digl" | "cwl")
}
