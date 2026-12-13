// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The receive stream: a streamer read by a thread of ours into the feed.

use super::api::{Api, cstr};
use super::feed::Feed;
use super::ffi;
use super::source::{Raw, UsrpSource};
use rusty_air_sdr_core::{Complex32, Error, Result};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

impl UsrpSource {
    pub(crate) fn start(&mut self, wire: &str) -> Result<()> {
        let api = self.api;
        let mut st: ffi::RxStreamer = std::ptr::null_mut();
        let mut md: ffi::RxMetadata = std::ptr::null_mut();
        let mut chan = self.ch;
        let (cpu, otw) = (cstr("fc32"), cstr(wire));
        let mut sa = ffi::StreamArgs {
            cpu_format: cpu.as_ptr() as *mut _,
            otw_format: otw.as_ptr() as *mut _,
            args: c"".as_ptr() as *mut _,
            channel_list: &mut chan,
            n_channels: 1,
        };
        // SAFETY: UHD fills the handles; the strings outlive the calls
        let ok = unsafe {
            (api.rx_streamer_make)(&mut st) == ffi::ERROR_NONE
                && (api.rx_metadata_make)(&mut md) == ffi::ERROR_NONE
                && (api.get_rx_stream)(self.dev, &mut sa, st) == ffi::ERROR_NONE
        };
        let start = ffi::StreamCmd {
            stream_mode: ffi::START_CONTINUOUS,
            num_samps: 0,
            stream_now: true,
            time_spec_full_secs: 0,
            time_spec_frac_secs: 0.0,
        };
        // SAFETY: the streamer made above
        let ok = ok && unsafe { (api.rx_streamer_issue_stream_cmd)(st, &start) } == ffi::ERROR_NONE;
        if !ok {
            let err = self.fail("cannot start the sample stream");
            // SAFETY: the handles made above (free takes a null one)
            unsafe { free_stream(api, &mut st, &mut md) };
            return Err(err);
        }
        let (feed, stop) = (Arc::clone(&self.feed), Arc::clone(&self.stop));
        let (tx, rx) = std::sync::mpsc::channel();
        let (st, md) = (Raw(st), Raw(md));
        let spawned = std::thread::Builder::new()
            .name("rusty-air-sdr-usrp-rx".into())
            .spawn(move || {
                let (mut st, mut md) = (st, md);
                receive(api, st.0, &mut md.0, &feed, &stop);
                // SAFETY: the stream is the thread's own; nothing else uses it
                unsafe { free_stream(api, &mut st.0, &mut md.0) };
                let _ = tx.send(());
            });
        if let Err(e) = spawned {
            return Err(Error::Device(format!(
                "USRP: cannot start the receive thread: {e}"
            )));
        }
        self.done = Some(rx);
        Ok(())
    }
}

/// Stops the stream and frees the streamer and metadata.
unsafe fn free_stream(api: &Api, st: &mut ffi::RxStreamer, md: &mut ffi::RxMetadata) {
    // SAFETY: the caller's own handles, or null
    unsafe {
        if !st.is_null() {
            let stop = ffi::StreamCmd {
                stream_mode: ffi::STOP_CONTINUOUS,
                num_samps: 0,
                stream_now: true,
                time_spec_full_secs: 0,
                time_spec_frac_secs: 0.0,
            };
            (api.rx_streamer_issue_stream_cmd)(*st, &stop);
            (api.rx_streamer_free)(st);
        }
        if !md.is_null() {
            (api.rx_metadata_free)(md);
        }
    }
}

/// Seconds without samples before the radio counts as lost (a network
/// USRP whose cable was pulled only times out).
const STALL_S: u32 = 5;

/// The receive loop: samples into the feed until `stop`, or until the
/// radio is lost.
fn receive(
    api: &Api,
    st: ffi::RxStreamer,
    md: &mut ffi::RxMetadata,
    feed: &Feed,
    stop: &AtomicBool,
) {
    let mut max = 0usize;
    // SAFETY: the open streamer
    unsafe { (api.rx_streamer_max_num_samps)(st, &mut max) };
    let n = if max > 0 { max.min(65536) } else { 16384 };
    let mut buf = vec![Complex32::default(); n];
    let (mut timeouts, mut failures, mut overflows) = (0u32, 0u32, 0u64);
    const WAIT: f64 = 0.2;
    while !stop.load(Ordering::Relaxed) {
        let mut p = buf.as_mut_ptr() as *mut c_void;
        let mut got = 0usize;
        let mut code = 0;
        // SAFETY: one buffer of n fc32 samples (Complex32 is two f32, as fc32)
        let e = unsafe { (api.rx_streamer_recv)(st, &mut p, n, md, WAIT, false, &mut got) };
        if e == ffi::ERROR_NONE {
            // SAFETY: the metadata the call filled
            unsafe { (api.rx_metadata_error_code)(*md, &mut code) };
        }
        match (e, code) {
            (ffi::ERROR_NONE, ffi::RX_NONE | ffi::RX_OVERFLOW) => {
                if code == ffi::RX_OVERFLOW {
                    overflows += 1;
                    if overflows <= 3 || overflows.is_multiple_of(1000) {
                        log::warn!(
                            "USRP: samples lost (overflow {overflows}): the computer did not keep up"
                        );
                    }
                }
                if got > 0 {
                    feed.push(&buf[..got.min(n)]);
                    timeouts = 0;
                    failures = 0;
                }
            }
            (ffi::ERROR_NONE, ffi::RX_TIMEOUT) => {
                timeouts += 1;
                if f64::from(timeouts) * WAIT >= f64::from(STALL_S) {
                    feed.fail(&format!(
                        "no samples for {STALL_S} s (unplugged, or the network link is down)"
                    ));
                    return;
                }
            }
            _ => {
                failures += 1;
                if failures > 20 {
                    feed.fail(&format!(
                        "the sample stream failed (UHD error {e}, code {code:#x})"
                    ));
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}
