// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Errors of the storage that come late. On Android the shared storage
//! (`Download`) takes each write into its cache and says "ok", also when the
//! storage is full: only a sync of the file gives the error. So on Android
//! the recorders sync their files about once per second.

use std::path::Path;
use std::time::Duration;

/// The error of a write can come at a sync only.
pub const LATE_ERRORS: bool = cfg!(target_os = "android");

/// The time between two syncs, and the most time that samples stay in the
/// memory of the app: they stay in the file when the app is ended from outside.
pub const PERIOD: Duration = Duration::from_secs(1);

/// The error of a file that was written and closed, if it comes late.
pub fn check(path: &Path) -> std::io::Result<()> {
    if LATE_ERRORS { sync(path) } else { Ok(()) }
}

fn sync(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new().append(true).open(path)?.sync_data()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_closed_file_can_be_synced() {
        let p = std::env::temp_dir().join(format!("rusty-air-sdr-sync-{}", std::process::id()));
        assert!(super::sync(&p).is_err(), "no file");
        std::fs::write(&p, b"abc").unwrap();
        super::sync(&p).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"abc");
        let _ = std::fs::remove_file(&p);
    }
}
