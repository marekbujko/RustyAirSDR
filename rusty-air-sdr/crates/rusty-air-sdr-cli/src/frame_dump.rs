// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! `--dump-codec-frames`: puts a [`FrameDump`] in front of the codecs, so every
//! coded voice frame a receiver hands to a codec is written to a text file.

use rusty_air_sdr_core::codec::{self, SpeechCodecs};
use rusty_air_sdr_core::codec_dump::FrameDump;
use std::path::Path;
use std::sync::Arc;

/// With a path, installs the dump as the process's codecs (`codecs` still
/// makes the sound). Err (already printed) when the file cannot be written.
pub fn from_args(
    path: Option<&Path>,
    codecs: Arc<dyn SpeechCodecs>,
) -> Result<Option<Arc<FrameDump>>, ()> {
    let Some(path) = path else { return Ok(None) };
    let made = std::fs::File::create(path)
        .and_then(|file| FrameDump::wrap(Some(codecs), Box::new(std::io::BufWriter::new(file))));
    match made {
        Ok(dump) => {
            codec::install(dump.clone());
            Ok(Some(dump))
        }
        Err(e) => {
            eprintln!("rustyairsdr-cli: cannot write {}: {e}", path.display());
            Err(())
        }
    }
}

/// The status-line part: how much was dumped, and a write error if any.
pub fn status(dump: &FrameDump) -> String {
    let mut s = format!(
        " | {} codec frames in {} streams dumped",
        dump.frames(),
        dump.streams()
    );
    if let Err(e) = dump.flush() {
        s += &format!(" | error: frame dump: {e}");
    }
    s
}
