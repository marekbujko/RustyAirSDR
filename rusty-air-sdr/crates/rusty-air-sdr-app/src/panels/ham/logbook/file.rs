// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The file of the log: a new one, another one, the end of the app. No QSO is lost on the way.

use super::*;
use std::path::Path;

/// The log that was read, and what the user must know about the file.
pub(super) type Loaded = Result<(Logbook, String, Stamp), String>;
/// The time and the length of a file: it changes when another window or program writes the file.
pub(super) type Stamp = Option<(std::time::SystemTime, u64)>;
/// The log was written: the file now, and the QSOs that another window had put into it.
pub(super) type Saved = Result<(Stamp, Vec<LogQso>), String>;

fn stamp(p: &Path) -> Stamp {
    std::fs::metadata(p).ok().and_then(|m| Some((m.modified().ok()?, m.len())))
}

/// Writes the log. When the file is not as this window left it (`seen`), another window logs into it too: its QSOs stay.
pub(super) fn write_log(path: PathBuf, text: String, seen: Stamp) -> Saved {
    let now = stamp(&path);
    let (mut text, mut added) = (text, Vec::new());
    if seen.is_some() && now.is_some() && now != seen {
        let mut other = new_logbook();
        let left_out = other.load(&path).map_err(|e| format!("another program changed the file, and it cannot be read now: {e}"))?;
        if left_out > 0 {
            keep_original(&path).map_err(|e| e.to_string())?;
        }
        let mut mine = new_logbook();
        mine.load_text(&text);
        for q in other.qsos() {
            if mine.find_dupe(&q.call, &q.band, &q.mode, true, true, q.start_utc, 60.0, 0).is_none() {
                mine.add(q.clone());
                added.push(q.clone());
            }
        }
        text = mine.export_adif();
    }
    write_atomic(path.clone(), text)?;
    Ok((stamp(&path), added))
}

impl LogPanel {
    /// Before another file: `book` keeps the QSOs that are in no file, and they go into the next one. The QSOs of a
    /// file leave it, the last ones written first. An error: they could not be written, and `book` still has them.
    pub(super) fn leave_file(&mut self) -> Result<(), String> {
        if self.s.path.is_empty() || self.unread {
            return Ok(());
        }
        self.write_last()?;
        self.book = new_logbook();
        self.book.enrich = self.enricher();
        Ok(())
    }

    /// Writes what the file does not have yet, and waits for it.
    fn write_last(&mut self) -> Result<(), String> {
        // the running save holds an older text of the same file: this one must come after it
        let failed = self.save_job.wait().is_some_and(|r| self.saved_log(r).is_err());
        if self.dirty || failed {
            self.dirty = true;
            self.saved_log(write_log(PathBuf::from(&self.s.path), self.book.export_adif(), self.seen))?;
            self.dirty = false;
        }
        Ok(())
    }

    /// The end of a save.
    pub(super) fn saved_log(&mut self, r: Saved) -> Result<(), String> {
        self.save_failed = r.is_err();
        let (seen, added) = r?;
        self.seen = seen;
        if !added.is_empty() {
            self.status = format!("{} QSOs came from another window or program that uses this file.", added.len());
            for q in added {
                self.book.add(q);
            }
            self.publish = true;
            self.hits_for = "\u{0}".into();
        }
        Ok(())
    }

    /// "New...": a file for a new log.
    pub(super) fn new_file(&mut self, path: String) {
        if !self.s.path.is_empty() && same_file(Path::new(&path), Path::new(&self.s.path)) {
            self.status = "This file is the log of this page. Give the new log another name.".into();
            return;
        }
        let left = self.leave_file();
        self.status = match (left, self.book.len()) {
            // the old file is out of reach: its QSOs are only here, and the new file takes them all
            (Err(e), n) => format!("The new log has all {n} QSOs of the log before: {} could not be saved ({e}).", self.s.path),
            (Ok(()), 0) => String::new(),
            (Ok(()), n) => format!("New log with the {n} QSOs that were not in a file yet."),
        };
        self.loaded = true;
        self.load_job = Job::none();
        self.s.path = path;
        (self.unread, self.save_failed, self.seen) = (false, false, None);
        self.changed();
    }

    pub(in crate::panels::ham) fn open(&mut self, path: String) {
        if let Err(e) = self.leave_file() {
            self.status = format!("The log stays open, it could not be saved: {e}. \"New...\" puts its QSOs into another file.");
            return;
        }
        self.loaded = true;
        self.hits_for = "\u{0}".into();
        self.s.path = path.clone();
        self.unread = true;
        self.load_job = Job::start(move || {
            let mut lb = new_logbook();
            let path = Path::new(&path);
            let seen = stamp(path);
            let left_out = lb.load(path).map_err(|e| e.to_string())?;
            if left_out == 0 {
                return Ok((lb, String::new(), seen));
            }
            // the next save writes only what was read
            let copy = keep_original(path).map_err(|e| format!("{left_out} of its records cannot be read, and no copy could be made: {e}"))?;
            Ok((lb, format!(". {left_out} records without a call sign or damaged are left out; the file as it was is {}", copy.display()), seen))
        });
        self.status = "Loading...".into();
    }

    /// The log file was read: the QSOs that are in no file join it.
    pub(super) fn loaded_log(&mut self, r: Loaded) {
        let (mut lb, note, seen) = match r {
            Ok(l) => l,
            Err(e) => {
                self.status = format!("Cannot open the log: {e}. New QSOs are not saved until it opens.");
                return;
            }
        };
        self.unread = false;
        self.seen = seen;
        lb.enrich = self.enricher();
        let extra = std::mem::replace(&mut self.book, lb);
        let mut added = 0;
        for q in extra.qsos() {
            if self.book.find_dupe(&q.call, &q.band, &q.mode, true, true, q.start_utc, 60.0, 0).is_none() {
                self.book.add(q.clone());
                added += 1;
            }
        }
        self.publish = true;
        self.status = format!("{} QSOs", self.book.len());
        if added > 0 {
            self.dirty = true;
            self.status += &format!(", {added} of them were not in a file yet");
        }
        self.status += &note;
        self.hits_for = "\u{0}".into();
    }

    /// The QSOs that are lost when the app closes now, in words.
    pub(super) fn in_no_file(&self) -> Option<String> {
        let lost = !self.book.is_empty() && !self.load_job.running() && (self.s.path.is_empty() || self.unread || self.save_failed);
        lost.then(|| format!("{} QSOs of Ham > Log are not all in a file. \"New...\" on that page saves them.", self.book.len()))
    }

    /// The app closes: the last QSOs go into the file.
    pub(super) fn finish(&mut self) {
        self.take_inbox();
        if !self.book.is_empty() && let Some(r) = self.load_job.wait() {
            self.loaded_log(r);
        }
        if !self.s.path.is_empty() && !self.unread && let Err(e) = self.write_last() {
            log::warn!("the log {} was not saved: {e}", self.s.path);
        }
    }
}

/// The two names are one file, also through a link or with other letters or "..".
fn same_file(a: &Path, b: &Path) -> bool {
    let full = |p: &Path| {
        p.canonicalize().unwrap_or_else(|_| match (p.parent().and_then(|d| d.canonicalize().ok()), p.file_name()) {
            // not written yet
            (Some(d), Some(n)) => d.join(n),
            _ => p.to_path_buf(),
        })
    };
    full(a) == full(b)
}

/// A copy of `p` beside it.
fn keep_original(p: &Path) -> std::io::Result<PathBuf> {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let copy = (1..1000)
        .map(|n| p.with_file_name(if n == 1 { format!("{stem}-original.adi") } else { format!("{stem}-original-{n}.adi") }))
        .find(|c| !c.exists())
        .ok_or_else(|| std::io::Error::other("there are too many copies"))?;
    std::fs::copy(p, &copy).map(|_| copy)
}
