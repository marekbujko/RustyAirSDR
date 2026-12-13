// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The samples between a library's thread and `Source::read`: a
//! drop-oldest queue and a "stopped because ..." text. `read` never waits.

use rusty_air_sdr_core::{Complex32, Error, Result};
use rusty_air_sdr_source::SampleQueue;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Feed {
    pub name: String,
    queue: SampleQueue,
    down: Mutex<Option<String>>,
    /// Set before the stream is stopped: a late callback drops its samples.
    pub stopping: AtomicBool,
}

impl Feed {
    pub fn new(name: impl Into<String>) -> Feed {
        Feed {
            name: name.into(),
            queue: SampleQueue::new(1 << 22),
            down: Mutex::new(None),
            stopping: AtomicBool::new(false),
        }
    }

    pub fn push(&self, s: &[Complex32]) {
        if !s.is_empty() && !self.stopping.load(Ordering::Relaxed) {
            self.queue.push(s);
        }
    }

    pub fn fail(&self, why: impl Into<String>) {
        let mut d = self.down.lock().unwrap_or_else(|e| e.into_inner());
        if d.is_none() {
            let why = why.into();
            log::warn!("{}: {why}", self.name);
            *d = Some(why);
        }
    }

    pub fn down(&self) -> Option<String> {
        self.down.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn read(&self, out: &mut [Complex32]) -> Result<usize> {
        let n = self.queue.pop_into(out);
        if n == 0
            && let Some(why) = self.down()
        {
            return Err(Error::Device(format!("{}: {why}", self.name)));
        }
        Ok(n)
    }

    pub fn describe(&self, detail: &str) -> String {
        match self.down() {
            None => format!("{} ({detail})", self.name),
            Some(w) => format!("{} ({detail}), stopped: {w}", self.name),
        }
    }
}
