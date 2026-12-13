// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The receive stream's reader thread, and closing calls that may hang.

use crate::api::Api;
use crate::feed::Feed;
use crate::ffi::{self, Device, Stream};
use rusty_air_sdr_core::Complex32;
use std::ffi::c_void;
use std::time::Duration;

/// The device and stream pointers, handed to the reader thread.
#[derive(Clone, Copy)]
pub(crate) struct Handles {
    pub dev: *mut Device,
    pub stream: *mut Stream,
}
// SAFETY: SoapySDR devices take control calls from one thread while
// another reads the stream (the reader thread only reads)
unsafe impl Send for Handles {}

/// The reader thread: blocks of samples into the feed until stopped, or
/// until the radio stays silent or keeps failing.
pub(crate) fn read_loop(api: &'static Api, h: Handles, feed: &Feed) {
    let mut buf = vec![Complex32::default(); 16384];
    let (mut quiet, mut errors, mut overflows) = (0u32, 0u32, 0u64);
    while !feed.stopping() {
        let ptrs = [buf.as_mut_ptr().cast::<c_void>()];
        let (mut flags, mut time) = (0, 0);
        // SAFETY: one buffer of buf.len() CF32 samples (Complex32 is two f32)
        let n = unsafe {
            (api.read_stream)(
                h.dev,
                h.stream,
                ptrs.as_ptr(),
                buf.len(),
                &mut flags,
                &mut time,
                100_000,
            )
        };
        if n > 0 {
            feed.push(&buf[..(n as usize).min(buf.len())]);
            (quiet, errors) = (0, 0);
            continue;
        }
        match n {
            0 | ffi::TIMEOUT => {
                quiet += 1;
                if quiet >= 50 {
                    feed.fail("the radio sent no samples for 5 s");
                    return;
                }
            }
            ffi::OVERFLOW => {
                overflows += 1;
                if overflows <= 5 || overflows.is_multiple_of(100) {
                    log::warn!(
                        "{}: {overflows} overflow(s): samples lost (computer too slow?)",
                        feed.name
                    );
                }
            }
            e => {
                errors += 1;
                if errors >= 20 {
                    feed.fail(&format!("the radio's stream failed: {}", api.err(e)));
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// Runs `f` on a helper thread and waits up to `secs`: a driver that hangs
/// on close does not hang the program.
pub(crate) fn bounded(secs: u64, f: impl FnOnce() + Send + 'static) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let ok = std::thread::Builder::new()
        .name("rusty-air-sdr-soapy-close".into())
        .spawn(move || {
            f();
            let _ = tx.send(());
        })
        .is_ok();
    ok && rx.recv_timeout(Duration::from_secs(secs)).is_ok()
}
