// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The file picker of Android. The picker is another activity, and its
//! answer comes later, so it cannot be a call that waits (the thread of the
//! window must go on with the events of Android). The app starts the picker
//! with [`start`] and asks for the answer once for each frame with [`poll`].
//! The Java class of the APK (`android/java/.../MainActivity.java`) shows the
//! picker and copies the picked file into the files folder of the app.
//!
//! On a desktop computer there is no such picker: [`start`] gives false.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What the picked file is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickFor {
    /// Voice codec plug-ins: a `.so` file or a `.zip` of them.
    Codecs,
    /// An IQ recording to play.
    IqFile,
}

/// The answer of the picker: the paths of the files (none when the user
/// picked nothing), or the reason of an error.
pub type Answer = Result<Vec<PathBuf>, String>;

/// The purpose of the picker that is open.
static PENDING: Mutex<Option<PickFor>> = Mutex::new(None);

fn pending_slot() -> std::sync::MutexGuard<'static, Option<PickFor>> {
    PENDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(target_os = "android")]
use crate::android::{pick_copied as backend_copied, pick_file as backend_start, take_picked as backend_take};

#[cfg(not(target_os = "android"))]
fn backend_start(_pair: bool) -> Result<(), String> {
    Err("this system has no file picker of this kind".to_owned())
}

#[cfg(not(target_os = "android"))]
fn backend_copied() -> Option<u64> {
    None
}

#[cfg(not(target_os = "android"))]
fn backend_take() -> Option<String> {
    None
}

/// Opens the picker. An error says why it did not open; the text is also
/// left as a notice for the user (`filedlg::take_notice`).
pub fn start(what: PickFor) -> Result<(), String> {
    let mut slot = pending_slot();
    let r = if slot.is_some() { Err(if backend_copied().is_some() { "the files of the last pick are still being copied" } else { "a file picker is open already" }.to_owned()) } else { backend_start(what == PickFor::IqFile) };
    match &r {
        Ok(()) => *slot = Some(what),
        Err(why) => crate::filedlg::set_notice(format!("The file picker did not open: {why}.")),
    }
    r
}

/// Forgets the picker that is open. For Android, when the activity that
/// opened it is not the current one any more: its answer does not come to the
/// new activity, and without this no picker could open again.
pub fn reset() {
    *pending_slot() = None;
}

/// True while a picker is open or its file is being copied.
pub fn pending() -> bool {
    pending_slot().is_some()
}

/// The bytes copied of the picked files, while they are being copied.
pub fn copied() -> Option<u64> {
    pending().then(backend_copied).flatten()
}

/// Deletes the copies of a pick that is not used. The copies of one pick are in their own folder.
pub fn discard(files: &[PathBuf]) {
    for f in files {
        let _ = std::fs::remove_file(f);
    }
    if let Some(d) = files.first().and_then(|f| f.parent()) {
        let _ = std::fs::remove_dir(d);
    }
}

/// Deletes the copies of all earlier picks, now that `used` is the open recording.
pub fn discard_others(used: &Path) {
    let Some(keep) = used.parent() else { return };
    let Some(all) = keep.parent().filter(|d| d.file_name().is_some_and(|n| n == "picked")) else { return };
    for p in std::fs::read_dir(all).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p != keep) {
        // a file: a copy of an older version of the app
        let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    }
}

/// The answer of the picker, once.
pub fn poll() -> Option<(PickFor, Answer)> {
    let mut slot = pending_slot();
    let what = (*slot)?;
    let text = backend_take()?;
    *slot = None;
    Some((what, parse(&text)))
}

/// Reads the answer text of the Java class: "" = nothing picked, "!text" =
/// an error, else the paths of the files, one on each line.
pub fn parse(text: &str) -> Answer {
    match text.strip_prefix('!') {
        Some(why) => Err(why.trim().to_owned()),
        None => Ok(text.lines().map(PathBuf::from).collect()),
    }
}

/// How to pick a SigMF recording, which is two files.
pub const PICK_BOTH: &str = "A SigMF recording is two files with the same time: a large one and a very small one. Hold one until it is marked, tap the other, then tap Select.";

/// The file to open of the picked `files` of a recording: one file, or the two of a SigMF recording.
/// Those get one name when the phone gave one of them a number ("a (1).sigmf-meta").
pub fn recording(files: &[PathBuf]) -> Result<PathBuf, String> {
    let is = |p: &Path, ext: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext));
    let (meta, data) = match files {
        [one] if is(one, "sigmf-meta") => return Err(format!("the small .sigmf-meta file alone has no samples. {PICK_BOTH}")),
        [one] => return Ok(one.clone()),
        [a, b] if is(a, "sigmf-meta") && is(b, "sigmf-data") => (a, b),
        [b, a] if is(a, "sigmf-meta") && is(b, "sigmf-data") => (a, b),
        _ => return Err("the picked files are not the two files of one SigMF recording.".to_owned()),
    };
    if meta.file_stem() != data.file_stem() {
        if plain_stem(meta) != plain_stem(data) {
            return Err("the picked files are of two recordings.".to_owned());
        }
        std::fs::rename(data, meta.with_extension("sigmf-data")).map_err(|e| e.to_string())?;
    }
    Ok(meta.clone())
}

/// The name without its extension and without the number of a second download.
fn plain_stem(p: &Path) -> String {
    let s = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    match s.strip_suffix(')').and_then(|t| t.rsplit_once(" (")) {
        Some((name, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => name.to_owned(),
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two tests use the same place (`PENDING`).
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn the_answer_text_is_read() {
        let _one_at_a_time = TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(parse(""), Ok(Vec::new()));
        assert_eq!(parse("! the file is too large"), Err("the file is too large".to_owned()));
        assert_eq!(parse("/data/picked/a.zip"), Ok(vec![PathBuf::from("/data/picked/a.zip")]));
        assert_eq!(parse("/p/a.sigmf-data\n/p/a.sigmf-meta").map(|v| v.len()), Ok(2));
        // a desktop computer has no picker
        assert!(start(PickFor::Codecs).is_err() && !pending() && poll().is_none());
        assert!(crate::filedlg::take_notice().unwrap().contains("did not open"));
    }

    #[test]
    fn a_picker_of_an_older_activity_is_forgotten() {
        let _one_at_a_time = TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *pending_slot() = Some(PickFor::IqFile);
        assert!(pending());
        reset();
        assert!(!pending() && poll().is_none());
    }

    #[test]
    fn a_picked_recording_is_one_file_or_a_sigmf_pair() {
        let dir = std::env::temp_dir().join(format!("rasdr_pick_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n);
        assert_eq!(recording(&[p("a.cs8")]), Ok(p("a.cs8")));
        // without its meta file the samples can still open
        assert_eq!(recording(&[p("a.sigmf-data")]), Ok(p("a.sigmf-data")));
        assert!(recording(&[p("a.sigmf-meta")]).unwrap_err().contains("two files"));
        for files in [[p("a.sigmf-meta"), p("a.sigmf-data")], [p("a.sigmf-data"), p("a.sigmf-meta")]] {
            assert_eq!(recording(&files), Ok(p("a.sigmf-meta")));
        }
        assert!(recording(&[p("a.sigmf-meta"), p("b.sigmf-data")]).is_err());
        assert!(recording(&[p("a.wav"), p("b.wav")]).is_err());
        // the phone numbered one of the two
        std::fs::write(p("a.sigmf-data"), b"iq").unwrap();
        assert_eq!(recording(&[p("a.sigmf-data"), p("a (1).sigmf-meta")]), Ok(p("a (1).sigmf-meta")));
        assert!(p("a (1).sigmf-data").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_a_good_pick_deletes_the_earlier_copies() {
        let dir = std::env::temp_dir().join(format!("rasdr_picked_{}", std::process::id()));
        let all = dir.join("picked");
        let put = |n: &str| {
            let p = all.join(n);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
            p
        };
        let (open, bad, old_version) = (put("1/a.cs8"), [put("2/b.wav"), put("2/c.wav")], put("d.cs8"));
        discard(&bad);
        assert!(open.exists() && !all.join("2").exists());
        let new = put("3/e.cs8");
        discard_others(&new);
        assert!(new.exists() && !all.join("1").exists() && !old_version.exists());
        // a recording of another folder deletes nothing
        let other = dir.join("Recordings/x/f.cs8");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::create_dir_all(dir.join("Recordings/y")).unwrap();
        discard_others(&other);
        assert!(dir.join("Recordings/y").exists() && new.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
