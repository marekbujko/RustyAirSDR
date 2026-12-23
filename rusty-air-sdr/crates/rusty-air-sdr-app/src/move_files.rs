// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Moves the recordings of an older version from the app's own folder, which
//! file managers cannot open on Android 11 and later, to the shared folder.
//! No file is ever overwritten, and a file that cannot be moved stays.

use std::fs::File;
use std::path::{Path, PathBuf};

/// The end of the name of a copy that is not complete.
const PART: &str = ".moving";

/// Moves all files under `from` to the same place under `to`. Gives the
/// number of files that were moved and that could not be moved.
pub fn move_tree(from: &Path, to: &Path) -> (usize, usize) {
    let Ok(rd) = std::fs::read_dir(from) else {
        return (0, 0);
    };
    let (mut moved, mut failed) = (0, 0);
    for e in rd.flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        match e.file_type() {
            Ok(t) if t.is_dir() => {
                let (m, f) = move_tree(&src, &dst);
                moved += m;
                failed += f;
            }
            Ok(t) if t.is_file() => match move_file(&src, &dst) {
                Ok(()) => moved += 1,
                Err(e) => {
                    log::warn!("{} was not moved: {e}", src.display());
                    failed += 1;
                }
            },
            _ => {}
        }
    }
    // only an empty folder can be removed
    let _ = std::fs::remove_dir(from);
    (moved, failed)
}

fn move_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d)?;
    }
    let dst = free_name(dst);
    if std::fs::rename(src, &dst).is_ok() {
        return Ok(());
    }
    // the two folders can be on different file systems for the app
    let mut part = dst.clone().into_os_string();
    part.push(PART);
    let part = PathBuf::from(part);
    let r = copy(src, &part).and_then(|()| std::fs::rename(&part, &dst));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
        return r;
    }
    std::fs::remove_file(src)
}

fn copy(src: &Path, to: &Path) -> std::io::Result<()> {
    let mut i = File::open(src)?;
    let mut o = File::create(to)?;
    let want = i.metadata()?.len();
    let n = std::io::copy(&mut i, &mut o)?;
    if n != want {
        return Err(std::io::Error::other(format!("{n} of {want} bytes copied")));
    }
    // the Recording library sorts by this time
    if let Ok(t) = i.metadata().and_then(|m| m.modified()) {
        let _ = o.set_modified(t);
    }
    o.sync_all()
}

/// `p`, or `p` with `_2`, `_3` ... before its extension when the name is taken.
pub fn free_name(p: &Path) -> PathBuf {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    std::iter::once(p.to_path_buf())
        .chain((2..10_000).map(|n| p.with_file_name(format!("{stem}_{n}{ext}"))))
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .unwrap_or_else(|| p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_the_files_and_overwrites_none() {
        let t = std::env::temp_dir().join(format!("rasdr_move_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (from, to) = (t.join("old"), t.join("new"));
        std::fs::create_dir_all(from.join("Calls/2026-12-01")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("a.wav"), b"old").unwrap();
        std::fs::write(from.join("Calls/2026-12-01/c.wav"), b"call").unwrap();
        std::fs::write(to.join("a.wav"), b"new").unwrap();
        assert_eq!(move_tree(&from, &to), (2, 0));
        assert_eq!(std::fs::read(to.join("a.wav")).unwrap(), b"new");
        assert_eq!(std::fs::read(to.join("a_2.wav")).unwrap(), b"old");
        assert_eq!(std::fs::read(to.join("Calls/2026-12-01/c.wav")).unwrap(), b"call");
        assert!(!from.exists());
        assert_eq!(move_tree(&from, &to), (0, 0));
        // the copy between two file systems gives the same bytes and time
        copy(&to.join("a.wav"), &to.join("b.wav")).unwrap();
        assert_eq!(std::fs::read(to.join("b.wav")).unwrap(), b"new");
        let time = |n: &str| std::fs::metadata(to.join(n)).unwrap().modified().unwrap();
        assert_eq!(time("a.wav"), time("b.wav"));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_file_that_cannot_be_moved_stays() {
        let t = std::env::temp_dir().join(format!("rasdr_move_bad_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("old")).unwrap();
        std::fs::write(t.join("old/a.wav"), b"x").unwrap();
        std::fs::write(t.join("file"), b"").unwrap();
        assert_eq!(move_tree(&t.join("old"), &t.join("file/new")), (0, 1));
        assert!(t.join("old/a.wav").exists());
        let _ = std::fs::remove_dir_all(&t);
    }
}
