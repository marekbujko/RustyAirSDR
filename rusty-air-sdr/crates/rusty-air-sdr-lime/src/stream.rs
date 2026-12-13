// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The sample stream: a thread that calls `LMS_RecvStream` and puts the
//! samples into a drop-oldest queue that `Source::read` empties without
//! waiting, and a "stopped because ..." text.

use crate::api::Api;
use crate::ffi;
use rusty_air_sdr_core::{Complex32, Error, Result};
use rusty_air_sdr_source::SampleQueue;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the reader thread and the source share.
pub struct Feed {
    pub name: String,
    queue: SampleQueue,
    down: Mutex<Option<String>>,
    stop: AtomicBool,
}

impl Feed {
    pub fn new(name: String, capacity: usize) -> Arc<Feed> {
        Arc::new(Feed { name, queue: SampleQueue::new(capacity), down: Mutex::new(None), stop: AtomicBool::new(false) })
    }

    pub fn fail(&self, why: &str) {
        let mut d = lock(&self.down);
        if d.is_none() {
            log::warn!("{}: {why}", self.name);
            *d = Some(why.to_owned());
        }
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

/// Seconds without a sample before the stream counts as lost: LMS_RecvStream
/// returns 0, never an error, when the radio is unplugged.
pub const STALL_S: u32 = 5;

/// The running reader thread.
pub struct Reader {
    thread: Option<JoinHandle<()>>,
}

/// A stream pointer that may cross to the reader thread: LimeSuite's
/// receive call is made from one thread at a time, the reader's, while the
/// source tunes and sets gains from its own (as LimeSuite allows).
struct StreamPtr(*mut ffi::Stream);
// SAFETY: see above; the source joins the reader before it stops or frees the stream
unsafe impl Send for StreamPtr {}

impl Reader {
    pub fn start(api: &'static Api, stream: *mut ffi::Stream, feed: Arc<Feed>, rate: f64) -> Result<Reader> {
        feed.stop.store(false, Ordering::Relaxed);
        let ptr = StreamPtr(stream);
        let n = if rate > 20e6 { 65536 } else { 16384 };
        let thread = std::thread::Builder::new()
            .name("rusty-air-sdr-lime".into())
            .spawn(move || {
                let ptr = ptr;
                let mut buf = vec![Complex32::default(); n];
                let (mut failures, mut empty) = (0u32, 0u32);
                let mut meta = ffi::Meta::default();
                while !feed.stop.load(Ordering::Relaxed) {
                    // SAFETY: the stream is set up and started; buf holds n
                    // complex floats, the F32 format's layout (I, Q pairs)
                    let got = unsafe { (api.recv_stream)(ptr.0, buf.as_mut_ptr().cast(), n, &mut meta, 1000) };
                    if got > 0 {
                        feed.queue.push(&buf[..(got as usize).min(n)]);
                        (failures, empty) = (0, 0);
                    } else if got < 0 {
                        failures += 1;
                        if failures > 20 {
                            feed.fail(&format!("the sample stream failed{}", api.text()));
                            break;
                        }
                    } else {
                        empty += 1;
                        if empty >= STALL_S && !feed.stop.load(Ordering::Relaxed) {
                            feed.fail("no samples for 5 s (unplugged?)");
                            break;
                        }
                    }
                }
            })
            .map_err(|e| Error::Device(format!("LimeSDR: cannot start the reader thread: {e}")))?;
        Ok(Reader { thread: Some(thread) })
    }

    /// Stops the thread and waits for it (at most one receive timeout).
    pub fn stop(&mut self, feed: &Feed) {
        feed.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
