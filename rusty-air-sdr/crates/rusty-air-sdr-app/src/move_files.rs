// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Moves the recordings of an older version from the app's own folder, which
//! file managers cannot open on Android 11 and later, to the shared folder.
//! No file is ever overwritten, and a file that cannot be moved stays.
//!
//! The files of one recording (the two of a SigMF pair, a call and its JSON
//! file) have the same name before the extension. They move together or not
//! at all, and get the same new name when the old one is taken.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::{Error, Read, Result};
use std::path::{Path, PathBuf};

/// The end of the name of a copy that is not complete.
const PART: &str = ".moving";

/// What a move did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Moved {
    /// Files that are in the new folder now.
    pub moved: usize,
    /// Files that stay in the old folder.
    pub failed: usize,
    /// Why the last of them could not be moved.
    pub why: String,
}

/// Moves all files under `from` to the same place under `to`, and adds what it
/// did to `done`. `progress` is called after each recording.
pub fn move_tree(from: &Path, to: &Path, done: &mut Moved, progress: &mut dyn FnMut(&Moved)) {
    let Ok(rd) = std::fs::read_dir(from) else {
        return;
    };
    remove_parts(to);
    let mut recordings: BTreeMap<OsString, Vec<PathBuf>> = BTreeMap::new();
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => move_tree(&p, &to.join(e.file_name()), done, progress),
            Ok(t) if t.is_file() => recordings.entry(p.file_stem().unwrap_or_default().to_owned()).or_default().push(p),
            _ => {}
        }
    }
    for files in recordings.values_mut() {
        files.sort();
        match move_recording(files, to) {
            Ok(()) => done.moved += files.len(),
            Err(e) => {
                log::warn!("{} was not moved: {e}", files[0].display());
                done.failed += files.len();
                done.why = e.to_string();
            }
        }
        progress(done);
    }
    // only an empty folder can be removed
    let _ = std::fs::remove_dir(from);
}

/// Removes the copies that a stop of the app left incomplete.
fn remove_parts(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for p in rd.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(PART)) {
        let _ = std::fs::remove_file(p);
    }
}

/// Moves the files of one recording into `to`: all of them or, with an error, none.
fn move_recording(files: &[PathBuf], to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    let same_names = with_number(files, to, 1);
    // the app was stopped after the copy and before the old files were removed
    if files.iter().zip(&same_names).all(|(a, b)| same_content(a, b)) {
        return files.iter().try_for_each(std::fs::remove_file);
    }
    let new = (1..10_000)
        .map(|n| with_number(files, to, n))
        .find(|v| v.iter().all(|p| std::fs::symlink_metadata(p).is_err()))
        .ok_or_else(|| Error::other("no free name"))?;
    if rename_all(files, &new).is_ok() {
        return Ok(());
    }
    // the two folders can be on different file systems for the app
    copy_all(files, &new)
}

/// The names of `files` in `to`; `n` over 1 adds `_n` before each extension.
fn with_number(files: &[PathBuf], to: &Path, n: usize) -> Vec<PathBuf> {
    files.iter().map(|f| numbered(&to.join(f.file_name().unwrap_or_default()), n)).collect()
}

fn numbered(p: &Path, n: usize) -> PathBuf {
    if n < 2 {
        return p.to_path_buf();
    }
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    p.with_file_name(format!("{stem}_{n}{ext}"))
}

/// Renames all files; when one fails, those before it get their old names back.
fn rename_all(old: &[PathBuf], new: &[PathBuf]) -> Result<()> {
    for (i, (a, b)) in old.iter().zip(new).enumerate() {
        if let Err(e) = std::fs::rename(a, b) {
            for (a, b) in old.iter().zip(new).take(i) {
                std::fs::rename(b, a)?;
            }
            return Err(e);
        }
    }
    Ok(())
}

/// Copies all files, then removes the old ones. When a step fails, the copies
/// are removed and the old files stay.
fn copy_all(old: &[PathBuf], new: &[PathBuf]) -> Result<()> {
    // a new name for each try: Android can keep a deleted file's name taken for some time
    let try_id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let parts: Vec<PathBuf> = new
        .iter()
        .map(|p| {
            let mut s = p.clone().into_os_string();
            s.push(format!(".{try_id}{PART}"));
            PathBuf::from(s)
        })
        .collect();
    let copied = old.iter().zip(&parts).try_for_each(|(a, b)| copy(a, b)).and_then(|()| rename_all(&parts, new));
    if let Err(e) = copied {
        remove_all(&parts);
        return Err(e);
    }
    for (i, p) in old.iter().enumerate() {
        if let Err(e) = std::fs::remove_file(p) {
            // else each start of the app would add a copy. After the first file is gone, the copy is the
            // recording: the rest is seen as the same content at the next start.
            if i == 0 {
                remove_all(new);
            }
            return Err(e);
        }
    }
    Ok(())
}

fn remove_all(files: &[PathBuf]) {
    for p in files {
        let _ = std::fs::remove_file(p);
    }
}

fn copy(src: &Path, to: &Path) -> Result<()> {
    let mut i = File::open(src)?;
    let mut o = File::create_new(to)?;
    let want = i.metadata()?.len();
    let n = std::io::copy(&mut i, &mut o)?;
    if n != want {
        return Err(Error::other(format!("{n} of {want} bytes copied")));
    }
    // the Recording library sorts by this time
    if let Ok(t) = i.metadata().and_then(|m| m.modified()) {
        let _ = o.set_modified(t);
    }
    o.sync_all()
}

/// True when both files can be read and hold the same bytes.
fn same_content(a: &Path, b: &Path) -> bool {
    let same = || -> Result<bool> {
        let (mut a, mut b) = (File::open(a)?, File::open(b)?);
        let mut left = a.metadata()?.len();
        if left != b.metadata()?.len() {
            return Ok(false);
        }
        let (mut x, mut y) = (vec![0; 1 << 18], vec![0; 1 << 18]);
        while left > 0 {
            let n = left.min(x.len() as u64) as usize;
            a.read_exact(&mut x[..n])?;
            b.read_exact(&mut y[..n])?;
            if x[..n] != y[..n] {
                return Ok(false);
            }
            left -= n as u64;
        }
        Ok(true)
    };
    same().unwrap_or(false)
}

/// `p`, or `p` with `_2`, `_3` ... before its extension when the name is taken.
pub fn free_name(p: &Path) -> PathBuf {
    (1..10_000).map(|n| numbered(p, n)).find(|p| std::fs::symlink_metadata(p).is_err()).unwrap_or_else(|| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder of this test with `old` and `new` in it.
    fn folders(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let t = std::env::temp_dir().join(format!("rasdr_move_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (old, new) = (t.join("old"), t.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        (t, old, new)
    }

    fn run(from: &Path, to: &Path) -> (usize, usize) {
        let mut m = Moved::default();
        move_tree(from, to, &mut m, &mut |_| {});
        assert_eq!(m.failed > 0, !m.why.is_empty());
        (m.moved, m.failed)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    fn write(dir: &Path, files: &[(&str, &str)]) {
        for (n, text) in files {
            let p = dir.join(n);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    #[test]
    fn moves_the_files_and_overwrites_none() {
        let (t, old, new) = folders("all");
        write(&old, &[("a.wav", "old"), ("Calls/2026-12-01/c.wav", "call")]);
        write(&new, &[("a.wav", "new"), ("b.wav.123.moving", "cut")]);
        assert_eq!(run(&old, &new), (2, 0));
        assert_eq!(names(&new), ["Calls", "a.wav", "a_2.wav"]);
        assert_eq!(std::fs::read(new.join("a.wav")).unwrap(), b"new");
        assert_eq!(std::fs::read(new.join("a_2.wav")).unwrap(), b"old");
        assert_eq!(std::fs::read(new.join("Calls/2026-12-01/c.wav")).unwrap(), b"call");
        assert!(!old.exists());
        assert_eq!(run(&old, &new), (0, 0));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn the_files_of_one_recording_get_the_same_new_name() {
        let (t, old, new) = folders("pair");
        write(&old, &[("r.sigmf-data", "iq"), ("r.sigmf-meta", "meta")]);
        // only one of the two names is taken, by another recording
        write(&new, &[("r.sigmf-meta", "other")]);
        assert_eq!(run(&old, &new), (2, 0));
        assert_eq!(names(&new), ["r.sigmf-meta", "r_2.sigmf-data", "r_2.sigmf-meta"]);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_recording_moves_as_a_whole_or_stays() {
        let (t, old, new) = folders("whole");
        write(&old, &[("r.sigmf-data", "iq"), ("r.sigmf-meta", "meta")]);
        let files = [old.join("r.sigmf-data"), old.join("r.sigmf-meta")];
        // the second file cannot be written: its place is in a folder that is not there
        let bad = [new.join("r.sigmf-data"), new.join("none/r.sigmf-meta")];
        assert!(rename_all(&files, &bad).is_err());
        assert!(copy_all(&files, &bad).is_err());
        assert_eq!(names(&old), ["r.sigmf-data", "r.sigmf-meta"]);
        assert!(names(&new).is_empty());
        // the copy between two file systems gives the same bytes and time
        let time = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        let was = time(&files[0]);
        let good = [new.join("r.sigmf-data"), new.join("r.sigmf-meta")];
        copy_all(&files, &good).unwrap();
        assert!(names(&old).is_empty());
        assert_eq!(names(&new), ["r.sigmf-data", "r.sigmf-meta"]);
        assert_eq!(std::fs::read(&good[0]).unwrap(), b"iq");
        assert_eq!(time(&good[0]), was);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_copy_that_was_complete_is_not_made_again() {
        let (t, old, new) = folders("again");
        write(&old, &[("r.sigmf-data", "iq"), ("r.sigmf-meta", "meta")]);
        write(&new, &[("r.sigmf-data", "iq"), ("r.sigmf-meta", "meta")]);
        assert_eq!(run(&old, &new), (2, 0));
        assert_eq!(names(&new), ["r.sigmf-data", "r.sigmf-meta"]);
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_file_that_cannot_be_moved_stays() {
        let (t, old, _) = folders("bad");
        write(&old, &[("a.wav", "x")]);
        std::fs::write(t.join("file"), b"").unwrap();
        assert_eq!(run(&old, &t.join("file/new")), (0, 1));
        assert!(old.join("a.wav").exists());
        let _ = std::fs::remove_dir_all(&t);
    }
}
