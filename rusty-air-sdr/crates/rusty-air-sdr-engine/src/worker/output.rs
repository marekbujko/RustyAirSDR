// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Which sound output is open: it opens when the receiver plays, and again when it is gone (a headset or a USB output
//! pulled out; Android closes the stream of the default output when the sound moves to another device).

use super::*;

/// Least time between two opens of an output that is gone, or that does not come back.
const REOPEN_EVERY: Duration = Duration::from_secs(2);

impl Worker {
    pub(super) fn ensure_audio(&mut self) {
        let audio = self.mode_info().is_some_and(|i| i.audio);
        if !self.cfg.audio || !audio {
            return;
        }
        if self.audio_tried && !self.audio_again() {
            return;
        }
        // what the user asked for again (a start, another mode) does not wait and is not a retry
        let retry = self.audio_tried;
        self.audio_tried = true;
        self.audio_at = Some(Instant::now());
        self.audio_gone = false;
        match (self.f.open_audio)(&self.audio_device, self.audio_ctl.clone()) {
            Ok(a) => {
                let rs = AudioResampler::new(a.rate());
                self.make_cleanup(a.rate());
                // the sound that waits, and the channels' resamplers, are at the rate of the output of before
                self.clear_mix();
                self.audio = Some((a, rs));
                self.audio_error = None;
            }
            Err(e) => {
                let e = format!("audio: {e}");
                if self.audio_error.as_ref() != Some(&e) {
                    log::warn!("{e}");
                }
                self.audio_error = Some(e);
                self.audio_gone = retry;
            }
        }
        self.dirty = true;
    }

    /// Closes an output that is gone; true when it is time to open it again.
    fn audio_again(&mut self) -> bool {
        if self.audio.as_ref().is_some_and(|(a, _)| a.lost.load(Ordering::Relaxed)) {
            self.audio = None;
            self.clear_mix();
            self.audio_gone = true;
        }
        self.audio_gone && self.audio_at.is_none_or(|t| t.elapsed() >= REOPEN_EVERY)
    }

    /// Another sound output: it opens when the receiver next plays.
    pub(super) fn set_audio_device(&mut self, d: String) {
        if d != self.audio_device {
            self.audio_device = d;
            // close the old output first: some drivers open one stream at a time
            self.audio = None;
            self.clear_mix();
            self.audio_tried = false;
            self.audio_error = None;
            self.dirty = true;
        }
    }
}
