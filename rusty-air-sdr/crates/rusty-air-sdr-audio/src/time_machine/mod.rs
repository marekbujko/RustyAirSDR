// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! "Time machine" (port of the C++ `time_machine`): a rolling memory of the
//! last seconds of the radio's IQ, so the signal from just BEFORE an event
//! can be saved too. The engine tap converts each block to 16 bits (to 8 for a
//! radio that gives no more, at its full rate) and copies it into a ring that is allocated in advance (no lock, no
//! allocation, never waits). A trigger names how much to keep before it and how much to
//! wait after it; a save thread copies that window out of the ring and
//! writes one `.cs16` or `.cs8` file with SigMF metadata. A memory budget limits the
//! ring; a decimation (boxcar mean of 2, 4, 8 or 16) stretches it. A retune
//! throws the history away (it was at another centre frequency), and so does
//! a source that starts again (its samples do not follow the ones of
//! before). A retune and a radio that stops end a clip that waits for its
//! last seconds.

use crate::iqrec::{Empty, IqTapPoint, Kept, SigmfInfo, write_sigmf_beside};
use crate::timefmt::iso_ms;
use rusty_air_sdr_core::{Complex32, Hz};
use rusty_air_sdr_engine::{Tap, TapCtx, TapEvent, TapMask};
use rusty_air_sdr_source::IqFormat;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod machine;
mod save;

#[cfg(test)]
use machine::{q8, q16};

/// At the end of the app, a clip has this long to write what is in memory.
const LAST_CLIP: Duration = Duration::from_secs(2);

/// A saved file never gets bigger than this.
pub const MAX_FILE_BYTES: u64 = 4 << 30;

/// One stored sample per entry: I in the low half, Q in the high half.
enum Data {
    Bits8(Box<[AtomicU16]>),
    Bits16(Box<[AtomicU32]>),
}

/// The samples that one entry of [`Ring::lost`] counts.
const PART: u64 = 1024;

struct Ring {
    data: Data,
    decim: u32,
    rate: f64,
    /// Stored samples written so far (the position of the next one).
    head: AtomicU64,
    /// `head` after the block that is stored now: what is a whole ring older can be overwritten already.
    filling: AtomicU64,
    /// When the last block came, milliseconds since the Unix epoch.
    head_ms: AtomicU64,
    /// History older than this is not valid (a retune).
    base: AtomicU64,
    /// For each [`PART`] of the ring: the samples that were not zero when they came, and are in the ring.
    lost: Box<[AtomicU32]>,
    /// A clip ends at this position, for this reason ([`Reason::at`]; `u64::MAX`: none).
    cut: AtomicU64,
    /// The save that runs ends at once, with what it wrote.
    cancel: AtomicBool,
    /// The save that runs ends with what it has.
    enough: AtomicBool,
}

/// Why what comes next does not belong to a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reason {
    /// The source was closed, or gives nothing.
    Stopped,
    Retuned,
    /// The memory was made again, or Rewind went off.
    Setting,
}

impl Reason {
    /// The value of [`Ring::cut`] for a clip that ends at `pos`. The least one counts: the first position, and there
    /// the first reason of the list (a radio that stops can also change its frequency).
    fn at(self, pos: u64) -> u64 {
        pos << 2 | self as u64
    }
    /// The position and the reason of a value of [`Ring::cut`].
    fn of(cut: u64) -> (u64, Reason) {
        let r = match cut & 3 {
            0 => Reason::Stopped,
            1 => Reason::Retuned,
            _ => Reason::Setting,
        };
        (cut >> 2, r)
    }
    fn text(self) -> &'static str {
        match self {
            Reason::Stopped => "the radio stopped or was opened again",
            Reason::Retuned => "the frequency or the sample rate changed",
            Reason::Setting => "a Rewind setting changed",
        }
    }
}

/// What the time machine holds and did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimeMachineStats {
    pub enabled: bool,
    /// The ring's rate: the radio's rate divided by the decimation.
    pub stored_rate: f64,
    /// The radio's rate the ring was made for.
    pub radio_rate: f64,
    /// How far back the ring reaches when full.
    pub window_seconds: f64,
    /// History in the ring now.
    pub filled_seconds: f64,
    /// Memory the ring holds.
    pub bytes: u64,
    /// The format of the ring and of its clips (None: off).
    pub format: Option<IqFormat>,
    /// A save waits for its "after" part, or writes.
    pub saving: bool,
    /// Progress of the save, 0..100.
    pub save_pct: f64,
    /// Files written so far.
    pub saves: u32,
    pub last_path: PathBuf,
    pub last_seconds: f64,
    /// Samples of the window that were overwritten before they were saved. At the start the file begins later; inside it they are zero.
    pub last_missing: u64,
    /// Why the last save failed, or what is wrong with the file.
    pub error: String,
    /// Why the last clip, which is saved, is shorter than asked.
    pub early: Option<&'static str>,
    /// The last clip, which is saved, holds nothing.
    pub empty: Option<Empty>,
}

#[derive(Default)]
struct Results {
    saves: u32,
    last_path: PathBuf,
    last_seconds: f64,
    last_missing: u64,
    error: String,
    early: Option<&'static str>,
    empty: Option<Empty>,
}

#[derive(Default)]
struct Shared {
    ring: Mutex<Option<Arc<Ring>>>,
    /// Changes each time the ring is replaced.
    generation: AtomicU64,
    /// The radio rate of the ring (f64 bits).
    radio_rate: AtomicU64,
    busy: AtomicBool,
    save_pos: AtomicU64,
    save_span: AtomicU64,
    results: Mutex<Results>,
}

/// The engine side: fills the ring.
pub struct TimeMachineTap {
    shared: Arc<Shared>,
    generation: u64,
    ring: Option<Arc<Ring>>,
    acc: Complex32,
    acc_n: u32,
    center: Hz,
    rate: f64,
}

/// The UI side of the time machine.
pub struct TimeMachine {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    /// The ring of the last clip, while its thread runs (it can be an older one).
    saving: Weak<Ring>,
}

#[cfg(test)]
mod depth_tests;
#[cfg(test)]
mod tests;
