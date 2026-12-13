// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Which code a plug-in file was built from, so the user can see whether the Rust plug-in or the C one is in use
//! (the build helpers can put either in place: `docs/CODECS.md`, "Rust plug-ins").
//!
//! A Rust plug-in (rusty-air-sdr-codecs) holds the NUL-terminated text
//! `rusty-air-sdr-codec-build: Rust <version> <commit>` and also returns it from the optional export
//! `const char* rusty_air_sdr_speech_build(void)`. The text is read from the file here, without loading the
//! library, so it works the same for the helper process, for Android (in-app plug-ins) and for a plug-in that fails.
//! A file without it was built from C (mbelib-neo or another C library).

use std::path::Path;

const MARK: &[u8] = b"rusty-air-sdr-codec-build: ";
/// Larger files are not read (no speech codec plug-in comes near this).
const MAX_FILE: u64 = 64 << 20;

/// Which code a plug-in was built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Build {
    /// The Rust plug-in: the text after `Rust `, its version and commit (for example `0.1.0 a117932a`).
    Rust(String),
    /// A plug-in built from C.
    C,
}

impl Build {
    /// For the user: `Rust 0.1.0 (a117932a)` or `C`.
    pub fn label(&self) -> String {
        match self {
            Build::C => "C".into(),
            Build::Rust(v) => match v.split_once(' ') {
                Some((ver, rev)) => format!("Rust {ver} ({rev})"),
                None if v.is_empty() => "Rust".into(),
                None => format!("Rust {v}"),
            },
        }
    }
}

/// The build of a plug-in file; `None` when it cannot be read.
pub fn of_file(path: &Path) -> Option<Build> {
    if std::fs::metadata(path).ok()?.len() > MAX_FILE {
        return None;
    }
    Some(of_bytes(&std::fs::read(path).ok()?))
}

/// The build named in the bytes of a plug-in file.
pub fn of_bytes(b: &[u8]) -> Build {
    let mut from = 0;
    while let Some(i) = b[from..].windows(MARK.len()).position(|w| w == MARK) {
        let start = from + i + MARK.len();
        let rest = &b[start..b.len().min(start + 96)];
        if let Some(end) = rest.iter().position(|&c| c == 0) {
            let text = &rest[..end];
            if let (Some(v), true) = (
                text.strip_prefix(b"Rust"),
                text.iter().all(|c| (0x20..0x7f).contains(c)),
            ) {
                return Build::Rust(String::from_utf8_lossy(v).trim().to_owned());
            }
        }
        from = start;
    }
    Build::C
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_tag() {
        let mut f = vec![0x7f, b'E', b'L', b'F', 0, 1, 2];
        f.extend_from_slice(b"rusty-air-sdr-codec-build: Rust 0.1.0 a117932a\0more");
        let b = of_bytes(&f);
        assert_eq!(b, Build::Rust("0.1.0 a117932a".into()));
        assert_eq!(b.label(), "Rust 0.1.0 (a117932a)");
    }

    #[test]
    fn no_tag_is_c() {
        assert_eq!(of_bytes(b"\x7fELF mbe_processAmbe2450Frame\0"), Build::C);
        // the mark without the NUL-terminated text after it (e.g. this file's own string table) is not a tag
        assert_eq!(of_bytes(b"rusty-air-sdr-codec-build: "), Build::C);
        assert_eq!(
            of_bytes(b"rusty-air-sdr-codec-build: Rust\x01x\0"),
            Build::C
        );
        assert_eq!(Build::C.label(), "C");
    }

    #[test]
    fn a_later_tag_counts() {
        let f =
            b"rusty-air-sdr-codec-build: \x01\0 rusty-air-sdr-codec-build: Rust 0.2.0 unknown\0";
        assert_eq!(of_bytes(f).label(), "Rust 0.2.0 (unknown)");
    }
}
