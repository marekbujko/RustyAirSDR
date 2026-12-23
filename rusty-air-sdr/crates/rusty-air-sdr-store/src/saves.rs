// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Saving the app's own files (settings, memories, presets, ...) in the
//! background.
//!
//! Of two saves of one file the later one wins, also when their threads run
//! in the other order. A save that failed (a full storage) is kept: the
//! window shows it ([`failures`]) and tries it again ([`retry`]). At the end
//! of the program [`wait`] lets the last saves finish.

use rusty_air_sdr_core::files::write_atomic;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A save that did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub path: PathBuf,
    /// What the file holds, for the user: "settings".
    pub what: &'static str,
    pub kind: ErrorKind,
    pub error: String,
}

#[derive(Clone)]
struct Job {
    path: PathBuf,
    what: &'static str,
    data: Arc<Vec<u8>>,
    /// The order of the saves.
    n: u64,
}

#[derive(Default)]
struct State {
    count: u64,
    /// Saves that are not finished.
    pending: usize,
    /// The newest save that was started, for each file.
    newest: HashMap<PathBuf, u64>,
    failed: Vec<(Job, Failure)>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static DONE: Condvar = Condvar::new();
/// Held during a write: one save at a time.
static WRITE: Mutex<()> = Mutex::new(());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(lock(&STATE).get_or_insert_with(State::default))
}

/// Save `data` as `path` on a thread. `what`: the word for the user when it
/// fails. The result also comes on the receiver, which may be dropped.
pub fn later(path: PathBuf, what: &'static str, data: Vec<u8>) -> Receiver<Result<(), String>> {
    let job = with(|s| {
        s.count += 1;
        Job { path, what, data: Arc::new(data), n: s.count }
    });
    start(job)
}

fn start(job: Job) -> Receiver<Result<(), String>> {
    let (tx, rx) = channel();
    with(|s| s.pending += 1);
    let (j, t) = (job.clone(), tx.clone());
    let run = move || {
        let _ = t.send(run(&j));
        with(|s| s.pending -= 1);
        DONE.notify_all();
    };
    if std::thread::Builder::new().name("rusty-air-sdr-save".into()).spawn(run).is_err() {
        // no thread: save here
        let _ = tx.send(self::run(&job));
        with(|s| s.pending -= 1);
    }
    rx
}

fn run(job: &Job) -> Result<(), String> {
    let _one = lock(&WRITE);
    let old = with(|s| {
        let newest = s.newest.entry(job.path.clone()).or_default();
        let old = *newest > job.n;
        *newest = job.n.max(*newest);
        old
    });
    if old {
        // a later save has the newer data
        return Ok(());
    }
    let r = write_atomic(&job.path, &job.data);
    with(|s| {
        s.failed.retain(|(j, _)| j.path != job.path);
        if let Err(e) = &r {
            log::warn!("cannot save the {} ({}): {e}", job.what, job.path.display());
            let f = Failure { path: job.path.clone(), what: job.what, kind: e.kind(), error: e.to_string() };
            s.failed.push((job.clone(), f));
        }
    });
    r.map_err(|e| e.to_string())
}

/// The files whose last save failed.
pub fn failures() -> Vec<Failure> {
    with(|s| s.failed.iter().map(|(_, f)| f.clone()).collect())
}

/// Try the failed saves again.
pub fn retry() {
    let jobs: Vec<Job> = with(|s| s.failed.iter().map(|(j, _)| j.clone()).collect());
    for j in jobs {
        start(j);
    }
}

/// Wait until no save is left, at most `limit`. False when time ran out.
pub fn wait(limit: Duration) -> bool {
    let end = Instant::now() + limit;
    let mut g = lock(&STATE);
    while g.as_ref().is_some_and(|s| s.pending > 0) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        g = DONE.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
    }
    true
}

/// The data of the last save of `path` when it failed: newer than the file.
pub fn unsaved(path: &Path) -> Option<Arc<Vec<u8>>> {
    with(|s| s.failed.iter().find(|(j, _)| j.path == path).map(|(j, _)| j.data.clone()))
}

/// Is the last save of `path` a failed one?
pub fn failed(path: &Path) -> bool {
    with(|s| s.failed.iter().any(|(j, _)| j.path == path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    #[test]
    fn the_last_save_wins() {
        let t = TempDir::new("saves-order");
        let p = t.path().join("a.json");
        for n in 0..200 {
            later(p.clone(), "test", format!("{n}").into_bytes());
        }
        assert!(wait(Duration::from_secs(60)));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "199");
    }

    #[test]
    fn a_failed_save_is_reported_and_tried_again() {
        let t = TempDir::new("saves-fail");
        let dir = t.path().join("sub");
        // a file is in the place of the folder
        std::fs::write(&dir, "x").unwrap();
        let p = dir.join("a.json");
        assert!(later(p.clone(), "presets", b"data".to_vec()).recv().unwrap().is_err());
        let f = failures().into_iter().find(|f| f.path == p).unwrap();
        assert!(f.what == "presets" && failed(&p));
        assert_eq!(unsaved(&p).unwrap().as_slice(), b"data");
        std::fs::remove_file(&dir).unwrap();
        retry();
        assert!(wait(Duration::from_secs(60)));
        assert_eq!(std::fs::read(&p).unwrap(), b"data");
        assert!(!failed(&p));
    }
}
