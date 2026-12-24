// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The file of the log: a new one, another one, the end of the app. No QSO is lost on the way.

use super::*;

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
        let failed = self.save_job.wait().is_some_and(|r| r.is_err());
        if self.dirty || failed {
            self.dirty = true;
            write_atomic(PathBuf::from(&self.s.path), self.book.export_adif())?;
            self.dirty = false;
        }
        Ok(())
    }

    /// "New...": a file for a new log.
    pub(super) fn new_file(&mut self, path: String) {
        if !self.s.path.is_empty() && std::path::Path::new(&path) == std::path::Path::new(&self.s.path) && !self.unread {
            self.status = "This file is the open log. Give the new log another name.".into();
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
        self.unread = false;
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
            lb.load(std::path::Path::new(&path)).map(|_| lb).map_err(|e| e.to_string())
        });
        self.status = "Loading...".into();
    }

    /// The log file was read: the QSOs that are in no file join it.
    pub(super) fn loaded_log(&mut self, r: Result<Logbook, String>) {
        let mut lb = match r {
            Ok(lb) => lb,
            Err(e) => {
                self.status = format!("Cannot open the log: {e}. New QSOs are not saved until it opens.");
                return;
            }
        };
        self.unread = false;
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
        self.hits_for = "\u{0}".into();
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

/// The name of a new log. Android has no dialog that asks before it replaces a file, and gives the same name each time.
#[cfg(any(target_os = "android", test))]
pub(super) fn new_name(p: PathBuf) -> PathBuf {
    let p = if p.exists() { crate::move_files::free_name(&p) } else { p };
    crate::filedlg::set_notice(format!("The new log is {}", p.display()));
    p
}

#[cfg(not(any(target_os = "android", test)))]
pub(super) fn new_name(p: PathBuf) -> PathBuf {
    p
}
