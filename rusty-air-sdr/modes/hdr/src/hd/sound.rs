// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The digital sound of the chosen program: its HDC packets, as layer 2 takes them out of the elastic buffer, through [`HdcDecoder`],
//! out at 48 kHz stereo.
//!
//! A missing packet, or one that failed its CRC, is concealed: the packet after the last good one is that packet again, faded out; then
//! silence of the right length, so the sound keeps its timing. The decoder starts again from silence after such a gap (nrsc5 closes and
//! opens FAAD2 there), so the next good packet fades in by itself. A packet the decoder refuses is concealed the same way, and so is one
//! that decodes far over full scale (a damaged packet that passed the CRC, see [`super::hdc::MAX_PEAK`]).

use super::hdc::{FRAME_OUT, HdcDecoder, RATE_OUT};
use super::l2::AudioPacket;
use rusty_air_sdr_dsp::resample::AudioResampler;

/// The output rate.
pub const OUT_RATE: u32 = 48_000;

/// What the decoder did so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundStats {
    pub packets_ok: u64,
    /// Packets the decoder refused.
    pub packets_bad: u64,
    /// Packets missing, cut or with a bad CRC.
    pub packets_lost: u64,
    /// Block type of the last good packet (2 and 7 stereo).
    pub block_type: Option<u32>,
    pub sbr: bool,
    /// The last good packet carried parametric stereo (played in mono).
    pub ps: bool,
}

impl SoundStats {
    pub fn text(&self) -> String {
        let Some(bt) = self.block_type else {
            return String::new();
        };
        format!(
            "HDC {}{}{}; decoded {}, bad {}, lost {}",
            if matches!(bt, 2 | 7) {
                "stereo"
            } else {
                "mono"
            },
            if self.sbr {
                " + SBR, 44.1 kHz"
            } else {
                ", 22.05 kHz"
            },
            if self.ps {
                ", parametric stereo (played in mono)"
            } else {
                ""
            },
            self.packets_ok,
            self.packets_bad,
            self.packets_lost
        )
    }
}

/// The sound decoder of the chosen program.
pub struct HdSound {
    /// HD1 is 0.
    pub program: i32,
    dec: HdcDecoder,
    /// The last good packet (interleaved stereo at 44.1 kHz), for the fade out.
    last: Vec<f32>,
    bad_run: u32,
    started: bool,
    rs: [AudioResampler; 2],
    planes: [Vec<f32>; 2],
    res: [Vec<f32>; 2],
    /// 48 kHz stereo, interleaved, not yet taken.
    out: Vec<f32>,
    pub stats: SoundStats,
}

impl Default for HdSound {
    fn default() -> Self {
        Self::new(0)
    }
}

fn clean(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

impl HdSound {
    pub fn new(program: i32) -> Self {
        let rs = || AudioResampler::new(RATE_OUT as f64, OUT_RATE as f64);
        HdSound {
            program,
            dec: HdcDecoder::new(),
            last: Vec::new(),
            bad_run: 0,
            started: false,
            rs: [rs(), rs()],
            planes: [Vec::new(), Vec::new()],
            res: [Vec::new(), Vec::new()],
            out: Vec::new(),
            stats: SoundStats::default(),
        }
    }

    /// One packet slot of any program (others are ignored).
    pub fn packet(&mut self, p: &AudioPacket) {
        if p.program != self.program {
            return;
        }
        let Some(data) = &p.data else {
            self.stats.packets_lost += 1;
            self.dec.reset();
            self.conceal();
            return;
        };
        match self.dec.decode(data) {
            Ok(s) if !s.is_empty() => {
                self.last.clear();
                self.last.extend(s.iter().map(|&v| clean(v)));
                self.stats.packets_ok += 1;
                self.stats.block_type = Some(self.dec.block_type);
                self.stats.sbr = self.dec.sbr;
                self.stats.ps = self.dec.ps_seen;
                self.bad_run = 0;
                self.started = true;
                let last = std::mem::take(&mut self.last);
                self.emit(&last);
                self.last = last;
            }
            _ => {
                self.stats.packets_bad += 1;
                self.conceal();
            }
        }
    }

    fn conceal(&mut self) {
        if !self.started {
            return; // nothing heard yet: nothing to keep in time with
        }
        let mut buf = vec![0f32; 2 * FRAME_OUT];
        if self.bad_run == 0 && self.last.len() == buf.len() {
            let len = FRAME_OUT as f32;
            for (i, (o, s)) in buf
                .chunks_exact_mut(2)
                .zip(self.last.chunks_exact(2))
                .enumerate()
            {
                let g = 1.0 - i as f32 / len;
                o[0] = s[0] * g;
                o[1] = s[1] * g;
            }
        }
        self.bad_run = self.bad_run.saturating_add(1);
        self.emit(&buf);
    }

    fn emit(&mut self, st: &[f32]) {
        for p in self.planes.iter_mut() {
            p.clear();
        }
        for f in st.chunks_exact(2) {
            self.planes[0].push(f[0]);
            self.planes[1].push(f[1]);
        }
        for c in 0..2 {
            self.res[c].clear();
            self.rs[c].process(&self.planes[c], &mut self.res[c]);
        }
        let n = self.res[0].len().min(self.res[1].len());
        self.out.reserve(2 * n);
        for i in 0..n {
            self.out.push(self.res[0][i]);
            self.out.push(self.res[1][i]);
        }
    }

    /// The sound made since the last call (48 kHz, stereo interleaved).
    pub fn take(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.out)
    }

    /// Frames concealed in a row since the last good packet (0 while it plays).
    pub fn bad_run(&self) -> u32 {
        self.bad_run
    }

    /// A good packet was decoded since the start or the last [`Self::restart`].
    pub fn started(&self) -> bool {
        self.started
    }

    /// Forget the stream (another program, a new station).
    pub fn restart(&mut self, program: i32) {
        let stats = SoundStats::default();
        *self = HdSound::new(program);
        self.stats = stats;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kut() -> Vec<Vec<u8>> {
        let d = include_bytes!("../../tests/data/kut_hd1.hdc");
        let mut v = Vec::new();
        let mut i = 0;
        while i + 7 <= d.len() {
            let len = ((d[i + 3] & 3) as usize) << 11 | (d[i + 4] as usize) << 3 | (d[i + 5] as usize) >> 5;
            v.push(d[i + 7..i + len].to_vec());
            i += len;
        }
        v
    }

    /// Good packets play at 48 kHz stereo; a lost packet and a bad one keep the timing (a faded copy, then silence); other programs and
    /// nothing heard yet give nothing; the sound stays in range.
    #[test]
    fn timing_and_concealment() {
        let pk = kut();
        let mut s = HdSound::new(0);
        s.packet(&AudioPacket { program: 0, data: None });
        assert!(s.take().is_empty(), "nothing to keep in time with yet");
        let mut total = 0usize;
        let mut feed = |s: &mut HdSound, p: AudioPacket| {
            s.packet(&p);
            let o = s.take();
            assert!(o.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
            total += o.len();
        };
        for p in &pk {
            feed(&mut s, AudioPacket { program: 0, data: Some(p.clone()) });
            feed(&mut s, AudioPacket { program: 1, data: Some(p.clone()) });
        }
        feed(&mut s, AudioPacket { program: 0, data: None });
        assert_eq!(s.bad_run(), 1);
        feed(&mut s, AudioPacket { program: 0, data: Some(vec![0xFF; 40]) });
        assert_eq!(s.bad_run(), 2);
        feed(&mut s, AudioPacket { program: 0, data: Some(pk[0].clone()) });
        assert_eq!(s.bad_run(), 0);
        let packets = pk.len() + 3;
        let want = packets as f64 * FRAME_OUT as f64 * 48_000.0 / 44_100.0 * 2.0;
        assert!((total as f64 - want).abs() < 200.0, "{total} samples, want about {want}");
        assert_eq!(s.stats.packets_ok, pk.len() as u64 + 1);
        assert_eq!((s.stats.packets_lost, s.stats.packets_bad), (2, 1));
        assert!(s.stats.text().starts_with("HDC stereo + SBR"));
    }
}
