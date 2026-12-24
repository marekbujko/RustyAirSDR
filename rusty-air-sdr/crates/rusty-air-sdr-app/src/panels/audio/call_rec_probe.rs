// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What the tests of the call recorder do with its worker.

use super::*;

impl CallRecorder {
    /// Hands a block of sound to the worker as the tap does.
    pub(in crate::panels::audio) fn feed(&self, stream: &str, a: &AudioBlock) {
        let _ = self.tx.send(Msg::Audio(stream.to_owned(), a.clone()));
    }

    /// Waits until the worker did what it got.
    pub(in crate::panels::audio) fn flush(&mut self) {
        for m in self.pending.drain(..) {
            let _ = self.tx.send(m);
        }
        let (t, r) = sync_channel(1);
        let _ = self.tx.send(Msg::Sync(t));
        let _ = r.recv_timeout(Duration::from_secs(5));
    }

    /// Runs `f` while the worker is held and its queue is full, then gives the worker time to empty the queue.
    pub(in crate::panels::audio) fn with_full_queue(&mut self, f: impl FnOnce(&mut Self)) {
        let shared = self.shared.clone();
        let hold = lock(&shared.held);
        // the worker stops at the end of this batch
        let _ = self.tx.send(Msg::Drop(u64::MAX));
        std::thread::sleep(Duration::from_millis(100));
        while self.tx.try_send(Msg::Drop(u64::MAX)).is_ok() {}
        f(self);
        assert!(!self.pending.is_empty(), "the queue was not full");
        drop(hold);
        std::thread::sleep(Duration::from_millis(200));
    }
}
