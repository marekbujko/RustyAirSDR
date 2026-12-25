// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Recording the radio's IQ samples to a file (port of the C++
//! `iq_record`), for bug reports and for replaying a signal later. An engine
//! tap copies each block into a bounded queue (a byte budget); a writer
//! thread converts and writes with `rusty_air_sdr_source::IqWriter`. When the queue
//! is full the block is dropped and counted. After each break the SigMF file
//! gets a capture with the time of the next sample, taken at the tap. A SigMF meta file can go beside
//! the recording (with SigMF on, the samples go into the `.sigmf-data` file of the pair).
//! The file name has the mode, the frequency and the rate, so a replay can
//! read them back.

use crate::timefmt::{Utc, iso_ms, safe_id};
use crossbeam_channel::{Receiver, Sender, unbounded};
use rusty_air_sdr_core::{Complex32, Hz};
use rusty_air_sdr_engine::{Tap, TapCtx, TapEvent, TapMask, Tuning};
use rusty_air_sdr_source::{IqFormat, IqWriter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

mod auto;
mod recorder;
mod writer;

pub(crate) use auto::Kept;
pub use auto::{Empty, FLOAT_RATE, auto_format};

pub use recorder::{
    data_path, expand_pattern, extension, iq_file_name, sigmf_meta, write_sigmf_beside,
};

/// Bytes of samples the queue may hold (as complex f32).
pub const QUEUE_BYTES: usize = 64 << 20;
/// A recording stops by itself at this size (default cap).
pub const MAX_BYTES: u64 = 4 << 30;

/// Which samples to record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum IqTapPoint {
    /// The source's samples, at the source rate.
    #[default]
    Radio,
    /// The receiver's channel, at the channel rate (small files).
    Channel,
}

/// SigMF fields of a recording.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SigmfInfo {
    pub format: Option<IqFormat>,
    pub rate: f64,
    /// 0: not known (left out).
    pub center: Hz,
    /// The time of the first sample, "2026-10-13T09:15:30.250Z" ("" leaves it out).
    pub datetime: String,
    /// The data file's own name (core:dataset; "" leaves it out).
    pub data_file: String,
    /// 0 leaves it out.
    pub samples: u64,
    pub description: String,
    /// core:hw: the radio ("" leaves it out).
    pub hw: String,
    /// core:geolocation (only when the user allows it).
    pub position: Option<(f64, f64)>,
    /// One more capture for each break in the samples and each new centre (of a channel: when it moved by 0.1 % of
    /// its width).
    pub resumed: Vec<Resumed>,
}

/// Where a recording goes on after a break (a pause of the app, see
/// [`crate::pause`], a lost radio, a full queue) or at another centre.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resumed {
    pub sample_start: u64,
    pub datetime: String,
    pub center: Hz,
}

/// The settings of one IQ recording.
#[derive(Debug, Clone, PartialEq)]
pub struct IqRecOptions {
    /// None: "Auto" ([`auto_format`]), fixed when the first samples come.
    pub format: Option<IqFormat>,
    pub point: IqTapPoint,
    pub sigmf: bool,
    /// SigMF description (the mode the recording was made in).
    pub description: String,
    pub hw: String,
    /// Only when the user allows it.
    pub position: Option<(f64, f64)>,
    /// The recording stops by itself at this size.
    pub max_bytes: u64,
}

/// What the IQ recorder did so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IqRecStats {
    pub active: bool,
    pub path: PathBuf,
    /// Seconds of signal recorded.
    pub seconds: f64,
    /// Size of the file (with what still waits in the queue).
    pub bytes: u64,
    /// Samples left out because the disk could not keep up.
    pub dropped: u64,
    /// The size cap ended the recording.
    pub cap_reached: bool,
    pub rate: f64,
    pub center: Hz,
    /// Seconds in which the app was paused, so that nothing was recorded.
    pub paused: f64,
    /// Why the recording ended by itself.
    pub error: String,
    /// The file holds (almost) nothing of the signal so far.
    pub empty: Option<Empty>,
}

struct Blk {
    samples: Vec<Complex32>,
    rate: f64,
    center: Hz,
    /// When the first sample came.
    at: SystemTime,
    /// Samples are missing before this block.
    cut: bool,
    /// [`TapCtx::bits`].
    bits: u8,
}

#[derive(Default)]
struct Shared {
    active: AtomicBool,
    taps: AtomicUsize,
    channel: AtomicBool,
    queued: AtomicUsize,
    dropped: AtomicU64,
    stats: Mutex<IqRecStats>,
}

/// The engine side of the IQ recorder.
pub struct IqRecTap {
    tx: Sender<Blk>,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    /// The radio stopped, or a block was lost, after the last block that was sent.
    cut: bool,
}

/// The UI side of the IQ recorder.
pub struct IqRecorder {
    tx: Sender<Blk>,
    rx: Receiver<Blk>,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    clock: crate::pause::Clock,
}

#[cfg(test)]
mod format_tests;
#[cfg(test)]
mod tests;
