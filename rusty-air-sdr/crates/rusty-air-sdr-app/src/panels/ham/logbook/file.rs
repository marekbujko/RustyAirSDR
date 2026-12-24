// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The file of the log: a new one, another one, the end of the app. No QSO is lost on the way.

use super::*;
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

/// The time to the next try after a save that failed.
const RETRY: Duration = Duration::from_secs(5);

/// The log that was read, and what the user must know about the file.
pub(super) type Loaded = Result<(Logbook, String, Seen), String>;
/// The time and the length of a file: it changes when another window or program writes the file. None: no file.
type Stamp = Option<(SystemTime, u64)>;
/// The log file as this window read or wrote it last.
pub(super) type Seen = Arc<(Stamp, String)>;
/// The log was written.
pub(super) type Saved = Result<Written, String>;

pub(super) struct Written {
    seen: Seen,
    /// What another window did to the file: the QSOs that it logged and those that it deleted.
    added: Vec<LogQso>,
    removed: HashSet<Key>,
    /// The QSOs that the file had lost in another way, and has again.
    restored: usize,
}

/// More QSOs than this at once are no work of a person in another window.
const MOST_DELETED: usize = 10;

/// One contact in two copies of a log: call, band, mode, start.
type Key = (String, String, String, i64);

fn key(q: &LogQso) -> Key {
    (q.call.clone(), q.band.clone(), q.mode.clone(), q.start_utc.floor() as i64)
}

fn stamp(p: &Path) -> Stamp {
    std::fs::metadata(p).ok().and_then(|m| Some((m.modified().ok()?, m.len())))
}

/// Writes the log. When the file is not as this window left it (`seen`), another window logs into it too: what that one
/// logged and deleted since then counts, and what this one did as well. `seen` None: a new log, it replaces the file.
pub(super) fn write_log(path: PathBuf, text: String, seen: Option<Seen>) -> Saved {
    let _one = lock(&path);
    let now = stamp(&path);
    let (mut text, mut added, mut removed, mut restored) = (text, Vec::new(), HashSet::new(), 0);
    if let Some(seen) = seen.filter(|s| now.is_some() && now != s.0) {
        let mut other = Logbook::new();
        let left_out = other.load(&path).map_err(|e| format!("another program changed the file, and it cannot be read now: {e}"))?;
        if left_out > 0 {
            keep_original(&path).map_err(|e| e.to_string())?;
        }
        let book = |text: &str| {
            let mut b = Logbook::new();
            b.load_text(text);
            b
        };
        let keys = |b: &Logbook| b.qsos().iter().map(key).collect::<HashSet<Key>>();
        let (mine, before) = (book(&text), keys(&book(&seen.1)));
        let (in_file, in_mine) = (keys(&other), keys(&mine));
        // a file that was cut: its last record can have a wrong time
        let whole = std::fs::read(&path).is_ok_and(|b| {
            let end = b.windows(5).rposition(|w| w.eq_ignore_ascii_case(b"<EOR>"));
            // other text may follow the last record
            end.is_some_and(|i| !b[i + 5..].contains(&b'<'))
        });
        let theirs = &other.qsos()[..if whole { other.len() } else { other.len().saturating_sub(1) }];
        added = theirs.iter().filter(|q| !in_mine.contains(&key(q)) && !before.contains(&key(q))).cloned().collect();
        removed = before.iter().filter(|k| in_mine.contains(*k) && !in_file.contains(*k)).cloned().collect();
        // another program emptied, cut or replaced the file: nobody deleted these
        if left_out > 0 || !whole || removed.len() > MOST_DELETED || removed.len() > before.intersection(&in_file).count() {
            restored = removed.len();
            removed.clear();
        }
        let mut all = Logbook::new();
        mine.qsos().iter().filter(|q| !removed.contains(&key(q))).chain(&added).for_each(|q| all.add_from_file(q.clone()));
        text = all.export_adif();
    }
    write_atomic(path.clone(), text.clone())?;
    Ok(Written { seen: Arc::new((stamp(&path), text)), added, removed, restored })
}

/// Only one window at a time reads and writes the log `path`, until the file that this gives is dropped. Where the system
/// gives no lock, the windows go on without it.
fn lock(path: &Path) -> Option<std::fs::File> {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf()).hash(&mut h);
    let f = std::fs::File::create(std::env::temp_dir().join(format!("rustyairsdr-log-{:016x}.lock", h.finish()))).ok()?;
    // another window has it for the time of one save
    (0..200).any(|_| f.try_lock().is_ok() || { std::thread::sleep(Duration::from_millis(10)); false }).then_some(f)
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
            self.saved_log(write_log(PathBuf::from(&self.s.path), self.book.export_adif(), self.seen.clone()))?;
            self.dirty = false;
        }
        Ok(())
    }

    /// The end of a save.
    pub(super) fn saved_log(&mut self, r: Saved) -> Result<(), String> {
        let failed = std::mem::replace(&mut self.retry_at, r.is_err().then(|| Instant::now() + RETRY)).is_some();
        let w = r?;
        if failed {
            self.status = "The log is saved again.".into();
        }
        self.seen = Some(w.seen);
        if !w.added.is_empty() || !w.removed.is_empty() {
            self.status = format!("Another window or program uses this file: {} QSOs came from it, {} were deleted there.", w.added.len(), w.removed.len());
            // Undo brings them back
            let gone: Vec<u64> = self.book.qsos().iter().filter(|q| w.removed.contains(&key(q))).map(|q| q.id).collect();
            for id in gone {
                self.book.remove(id);
            }
            for q in w.added {
                self.book.add_from_file(q);
            }
            self.publish = true;
            self.hits_for = "\u{0}".into();
        }
        if w.restored > 0 {
            self.status = format!("Another program emptied, cut or replaced the log file: the {} QSOs that were missing are in it again.", w.restored);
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
        (self.unread, self.retry_at, self.seen) = (false, None, None);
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
            let seen = Arc::new((seen, lb.export_adif()));
            if left_out == 0 {
                let note = if seen.0.is_none() { format!(". There is no file {}: if it was moved, open it with \"Open...\"", path.display()) } else { String::new() };
                return Ok((lb, note, seen));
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
        self.seen = Some(seen);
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
        let lost = !self.book.is_empty() && !self.load_job.running() && (self.s.path.is_empty() || self.unread || self.retry_at.is_some());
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

/// A copy of `p` beside it; the same text gets only one copy.
fn keep_original(p: &Path) -> std::io::Result<PathBuf> {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let text = std::fs::read(p)?;
    for n in 1..1000 {
        let copy = p.with_file_name(if n == 1 { format!("{stem}-original.adi") } else { format!("{stem}-original-{n}.adi") });
        if !copy.exists() {
            return std::fs::write(&copy, &text).map(|()| copy);
        }
        if std::fs::read(&copy).is_ok_and(|t| t == text) {
            return Ok(copy);
        }
    }
    Err(std::io::Error::other("there are too many copies"))
}
