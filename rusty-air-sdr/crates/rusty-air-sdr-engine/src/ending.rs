// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The end of the process: a wait for the engine thread that has an end.

use crate::{Command, Engine};
use std::time::{Duration, Instant};

impl Engine {
    /// Stops the engine and waits for its thread until `end`. False: the thread is still busy (a radio that does not
    /// answer) and is left alone, so the drop does not wait either. Only for the end of the process.
    pub fn finish_by(&mut self, end: Instant) -> bool {
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.try_send(Command::Shutdown);
        }
        let Some(t) = self.thread.take() else { return true };
        while !t.is_finished() {
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = t.join();
        true
    }
}
