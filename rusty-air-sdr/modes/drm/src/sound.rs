// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The sound of the selected audio service: DRM AAC frames through [`DrmAacDecoder`], bad and lost frames concealed, out at 48 kHz stereo.
//!
//! Concealment: the frame after the last good one is that frame again, faded out; then silence of the right length, so the sound keeps
//! its timing. The decoder starts again from silence after a bad frame (as FAAD2 does), so the first good frame fades in by itself.

use crate::aacdec::{DrmAacDecoder, FRAME, Pcm, SbrState};
use rusty_air_sdr_dsp::AudioResampler;

/// The output rate.
pub const OUT_RATE: u32 = 48_000;

/// What the decoder did so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundStats {
    pub frames_ok: u64,
    /// Frames with a bad CRC or that could not be read.
    pub frames_bad: u64,
    /// Frames of super frames that were lost whole.
    pub frames_lost: u64,
    /// The stream, e.g. "AAC 24 kHz + SBR, mono".
    pub codec: String,
    /// The SBR data of the last good frame.
    pub sbr: SbrState,
}

impl SoundStats {
    /// What plays (the codec, and that parametric stereo plays in mono), with the frame counts when `counts`.
    pub fn text(&self, counts: bool) -> String {
        if self.codec.is_empty() {
            return String::new();
        }
        let mut t = self.codec.clone();
        if self.sbr.drm_ps && !t.contains("parametric") {
            t.push_str(", stereo (PS) played as mono");
        }
        if counts {
            t.push_str(&format!(
                "; decoded {}, bad {}, lost {}",
                self.frames_ok, self.frames_bad, self.frames_lost
            ));
        }
        t
    }
}

/// The sound decoder of one service.
pub struct DrmSound {
    /// (core rate, sbr, mode) and its decoder; `None` inside when the stream cannot be decoded.
    dec: Option<((u32, bool, i32), Option<DrmAacDecoder>)>,
    /// The last good frame (interleaved stereo at `rate`), for the fade out.
    last: Vec<f32>,
    /// Frames concealed since the last good one.
    bad_run: u32,
    rate: u32,
    rs_rate: u32,
    rs: Vec<AudioResampler>,
    planes: [Vec<f32>; 2],
    res: [Vec<f32>; 2],
    /// 48 kHz stereo, interleaved, not yet taken.
    out: Vec<f32>,
    pub stats: SoundStats,
}

impl Default for DrmSound {
    fn default() -> Self {
        Self::new()
    }
}

impl DrmSound {
    pub fn new() -> Self {
        DrmSound {
            dec: None,
            last: Vec::new(),
            bad_run: 0,
            rate: 0,
            rs_rate: 0,
            rs: Vec::new(),
            planes: [Vec::new(), Vec::new()],
            res: [Vec::new(), Vec::new()],
            out: Vec::new(),
            stats: SoundStats::default(),
        }
    }

    /// Forget the stream (another service, a gap in the signal).
    pub fn reset(&mut self) {
        self.dec = None;
        self.last.clear();
        self.bad_run = 0;
    }

    /// One AAC frame of the stream (`frame` without its CRC byte). `rate_hz` is the core rate from the SDC, `sbr` its SBR flag and
    /// `mode` its audio mode (0 mono, 1 parametric stereo, 2 stereo).
    pub fn frame(&mut self, rate_hz: u32, sbr: bool, mode: i32, frame: &[u8], crc: u8) {
        let key = (rate_hz, sbr, mode);
        if self.dec.as_ref().map(|d| d.0) != Some(key) {
            let d = DrmAacDecoder::new(rate_hz, sbr, mode);
            self.stats.codec = describe(rate_hz, sbr, mode, d.is_some());
            self.dec = Some((key, d));
            self.last.clear();
            self.bad_run = 0;
        }
        let Some((_, Some(dec))) = self.dec.as_mut() else {
            self.stats.frames_bad += 1;
            return;
        };
        match dec.decode(frame, crc) {
            Ok(pcm) if pcm.channels > 0 && !pcm.samples.is_empty() => {
                self.stats.frames_ok += 1;
                self.stats.sbr = dec.last_sbr;
                self.good(&pcm);
            }
            _ => {
                self.stats.frames_bad += 1;
                self.conceal(1);
            }
        }
    }

    /// `n` frames lost (a broken super frame).
    pub fn lost(&mut self, n: usize) {
        self.stats.frames_lost += n as u64;
        if let Some((_, Some(dec))) = self.dec.as_mut() {
            dec.reset();
        }
        self.conceal(n);
    }

    /// The sound made since the last call (48 kHz, stereo interleaved).
    pub fn take(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.out)
    }

    fn good(&mut self, pcm: &Pcm) {
        let ch = pcm.channels as usize;
        self.last.clear();
        for f in pcm.samples.chunks_exact(ch) {
            let l = clean(f[0]);
            let r = if ch > 1 { clean(f[1]) } else { l };
            self.last.push(l);
            self.last.push(r);
        }
        self.rate = pcm.rate;
        self.bad_run = 0;
        let last = std::mem::take(&mut self.last);
        self.emit(&last);
        self.last = last;
    }

    fn conceal(&mut self, n: usize) {
        if self.rate == 0 {
            return; // nothing heard yet: nothing to keep in time with
        }
        let per = if self.last.is_empty() {
            2 * FRAME
        } else {
            self.last.len()
        };
        let mut buf = vec![0f32; per * n];
        if self.bad_run == 0 && !self.last.is_empty() {
            let len = self.last.len() / 2;
            for (i, (o, s)) in buf
                .chunks_exact_mut(2)
                .zip(self.last.chunks_exact(2))
                .enumerate()
            {
                let g = 1.0 - i as f32 / len as f32;
                o[0] = s[0] * g;
                o[1] = s[1] * g;
            }
        }
        self.bad_run = self.bad_run.saturating_add(n as u32);
        self.emit(&buf);
    }

    /// Interleaved stereo at `self.rate` to 48 kHz.
    fn emit(&mut self, st: &[f32]) {
        if !(8_000..=96_000).contains(&self.rate) {
            return;
        }
        if self.rate == OUT_RATE {
            self.out.extend_from_slice(st);
            return;
        }
        if self.rs_rate != self.rate {
            self.rs_rate = self.rate;
            self.rs = (0..2)
                .map(|_| AudioResampler::new(self.rate as f64, OUT_RATE as f64))
                .collect();
        }
        for p in self.planes.iter_mut() {
            p.clear();
        }
        for f in st.chunks_exact(2) {
            self.planes[0].push(f[0]);
            self.planes[1].push(f[1]);
        }
        for c in 0..2 {
            self.rs[c].process(&self.planes[c], &mut self.res[c]);
        }
        let n = self.res[0].len().min(self.res[1].len());
        for i in 0..n {
            self.out.push(self.res[0][i]);
            self.out.push(self.res[1][i]);
        }
    }
}

fn clean(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

fn describe(rate_hz: u32, sbr: bool, mode: i32, ok: bool) -> String {
    let mut s = format!("AAC {} kHz", rate_hz / 1000);
    if sbr {
        s.push_str(" + SBR");
    }
    s.push_str(match mode {
        0 => ", mono",
        1 => ", parametric stereo (played in mono)",
        2 => ", stereo",
        _ => ", unknown audio mode",
    });
    if !ok {
        s.push_str(" (not supported)");
    }
    s
}
