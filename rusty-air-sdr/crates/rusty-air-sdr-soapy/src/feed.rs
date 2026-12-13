// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The samples between the reader thread and `Source::read`: a drop-oldest
//! queue, a stop flag and a "stopped because ..." text.

use rusty_air_sdr_core::{Complex32, Error, Result};
use rusty_air_sdr_source::SampleQueue;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Feed {
    pub name: String,
    queue: SampleQueue,
    down: Mutex<Option<String>>,
    stop: AtomicBool,
}

impl Feed {
    pub fn new(name: String, capacity: usize) -> Feed {
        Feed {
            name,
            queue: SampleQueue::new(capacity),
            down: Mutex::new(None),
            stop: AtomicBool::new(false),
        }
    }

    pub fn push(&self, s: &[Complex32]) {
        if !s.is_empty() {
            self.queue.push(s);
        }
    }

    pub fn fail(&self, why: &str) {
        let mut d = lock(&self.down);
        if d.is_none() {
            log::warn!("{}: {why}", self.name);
            *d = Some(why.to_owned());
        }
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn read(&self, out: &mut [Complex32]) -> Result<usize> {
        let n = self.queue.pop_into(out);
        if n == 0
            && let Some(why) = lock(&self.down).clone()
        {
            return Err(Error::Device(format!("{}: {why}", self.name)));
        }
        Ok(n)
    }

    pub fn describe(&self, detail: &str) -> String {
        match lock(&self.down).clone() {
            None => format!("{} ({detail})", self.name),
            Some(w) => format!("{} ({detail}), stopped: {w}", self.name),
        }
    }
}
