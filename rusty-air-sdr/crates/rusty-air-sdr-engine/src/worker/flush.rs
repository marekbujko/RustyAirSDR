// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The end of the input: every receiver gives what it still holds back.

use super::*;

impl Worker {
    /// The input ended: take what every receiver still holds back (the
    /// decodes, and the sound of a call that was on the air at the end).
    /// The taps get all of it; a paced file waits until the sound card has it.
    pub(super) fn flush_receivers(&mut self) -> Flow {
        let steps: [fn(&mut Worker) -> Flow; 4] = [
            Worker::flush_receiver,
            Worker::second_flush,
            Worker::listen_flush,
            Worker::mix_flush,
        ];
        for f in steps {
            if let Flow::Quit = f(self) {
                return Flow::Quit;
            }
            if !self.running || self.source.is_none() {
                return Flow::Go;
            }
        }
        if self.audio_waits() {
            return self.drain_audio();
        }
        Flow::Go
    }
    /// The user stops the receiver, or its signal goes away: the decodes, the text and the pictures it holds back come out (a picture half
    /// received stayed "receiving" and was lost). No sound: the user wants it quiet.
    /// `reset`: the receiver also forgets what it knows of the signal (Start may go on with it).
    pub(super) fn finish_receiver(&mut self, reset: bool) {
        if !self.running || self.source.is_none() {
            return;
        }
        let Some(p) = self.pipeline.as_mut() else {
            return;
        };
        let rx = &mut p.rx;
        if reset {
            p.channel.reset();
        }
        let got = catch_unwind(AssertUnwindSafe(|| {
            let out = rx.flush();
            if reset {
                rx.reset();
            }
            out
        }));
        match got {
            Ok(mut out) => {
                out.audio = None;
                out.streams.clear();
                out.retune = None;
                self.deliver(&mut out);
            }
            Err(e) => log::error!(
                "receiver {} failed at stop ({})",
                registry::name(self.mode),
                panic_text(e.as_ref())
            ),
        }
    }
    /// The signal goes away (a retune, a lost or another source): the calls on the air end, while their receiver and their
    /// frequency are still known. Only for the modes with calls (and the plugins, which are not measured): others hold
    /// long pictures and messages, and a drag of the dial comes here many times a second. The receiver keeps what it knows
    /// of the network (a P25 channel plan): a radio that comes back, or that refuses the new frequency, goes on with it.
    pub(super) fn end_calls(&mut self) {
        if rusty_air_sdr_modes::outputs::measured(self.mode).is_none_or(|o| o.calls) {
            self.finish_receiver(false);
        }
    }
    fn flush_receiver(&mut self) -> Flow {
        let Some(p) = self.pipeline.as_mut() else {
            return Flow::Go;
        };
        let rx = &mut p.rx;
        match catch_unwind(AssertUnwindSafe(|| (rx.flush(), rx.status()))) {
            Ok((mut out, status)) => {
                self.status = status;
                self.status_stale = false;
                // as in `step`: a second mode or a channel plays in its place
                let replaced = self.take_replaced_audio(&mut out);
                let audio = out.audio.take();
                self.deliver(&mut out); // decodes, then each call's own sound
                if let Some(a) = replaced {
                    self.audio_taps(&a);
                }
                if let Some(a) = audio {
                    return self.play_tail(&a);
                }
            }
            Err(e) => {
                self.error = Some(format!(
                    "receiver {} failed in flush ({})",
                    registry::name(self.mode),
                    panic_text(e.as_ref())
                ));
            }
        }
        Flow::Go
    }
}
