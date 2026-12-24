// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The engine side of the audio recorder.

use super::*;

/// The engine side: copies audio blocks into the queue while recording.
pub struct AudioRecTap {
    tx: Sender<Block>,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
}

impl Tap for AudioRecTap {
    fn name(&self) -> &str {
        "audio recorder"
    }
    fn wants(&self) -> TapMask {
        TapMask::AUDIO
    }
    fn event(&mut self, ev: &TapEvent<'_>, _ctx: &mut TapCtx) {
        let TapEvent::Audio(a) = ev else { return };
        if !self.shared.active.load(Ordering::Relaxed) || a.rate == 0 {
            return;
        }
        let st = to_stereo(a);
        let frames = (st.len() / 2) as u64;
        if let Err(TrySendError::Full(_)) = self.tx.try_send(Block { rate: a.rate, st }) {
            self.shared.dropped.fetch_add(frames, Ordering::Relaxed);
        }
    }
}

impl AudioRecTap {
    pub(super) fn new(r: &AudioRecorder) -> AudioRecTap {
        r.shared.taps.fetch_add(1, Ordering::AcqRel);
        AudioRecTap { tx: r.tx.clone(), shared: r.shared.clone(), stop: r.stop.clone() }
    }
}

impl Drop for AudioRecTap {
    /// The engine ended: the writer closes the file by itself. So all recorders of the app can end at the same time.
    fn drop(&mut self) {
        if self.shared.taps.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}
