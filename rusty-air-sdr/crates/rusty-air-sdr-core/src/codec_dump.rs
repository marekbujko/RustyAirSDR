// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A frame dump of the speech codecs: every coded frame that a receiver hands to a codec is written to a text
//! file, so that a codec can be tested on the frames of a real recording without the radio part (the CLI's
//! `--dump-codec-frames`).
//!
//! The dump wraps the installed codecs ([`FrameDump::wrap`]). Each decoder that a receiver opens is one
//! *stream*: a call, or one slot of a call (a receiver opens one decoder per call or slot and drops it at the end).
//! Streams are numbered from 1 in the order they are opened. The file is plain text, one event per line:
//!
//! ```text
//! # rusty-air-sdr codec frame dump 1
//! S <stream> <codec id>        a decoder was opened
//! F <stream> <hex bytes>       one coded frame, exactly the bytes the codec got
//! L <stream>                   a lost frame, given to the codec's own concealment (TETRA)
//! E <stream>                   the decoder was closed (end of the call)
//! ```
//!
//! The first lost frames in a row are filled with the last good frame again (`CallVoice::conceal`), which shows as
//! that frame's `F` line again; an `L` line is written only for the later lost frames of a longer loss, and only
//! when the codec has concealment.
//!
//! Frames are written whether or not the codec is installed: when it is missing, the decoder that the dump hands
//! out gives no sound, so a dump can be made on a computer that has no codec plug-ins.

use crate::codec::{SpeechCodecs, SpeechDecoder};
use std::fmt::Write as _;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The first line of a dump file.
pub const DUMP_HEADER: &str = "# rusty-air-sdr codec frame dump 1";

/// The ids that the dump hands a decoder for (the ids of `docs/CODECS.md`).
const IDS: &[&str] = &[
    "ambe2", "ambe", "imbe", "ysf", "tetra", "aeroambe", "iridium", "tetrapol",
];

/// Writes the frames that the receivers give the codecs, and passes them on to the codecs it wraps.
pub struct FrameDump {
    inner: Option<Arc<dyn SpeechCodecs>>,
    state: Arc<State>,
}

struct State {
    out: Mutex<Box<dyn Write + Send>>,
    streams: AtomicU64,
    frames: AtomicU64,
}

impl State {
    fn line(&self, s: &str) {
        // a full disk must not stop the receiver: the error shows at the end (flush)
        let _ = self
            .out
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write_all(s.as_bytes());
    }
}

impl FrameDump {
    /// A dump into `out` (the header is written at once) that passes the frames on to `inner`.
    pub fn wrap(
        inner: Option<Arc<dyn SpeechCodecs>>,
        mut out: Box<dyn Write + Send>,
    ) -> std::io::Result<Arc<FrameDump>> {
        writeln!(out, "{DUMP_HEADER}")?;
        Ok(Arc::new(FrameDump {
            inner,
            state: Arc::new(State {
                out: Mutex::new(out),
                streams: AtomicU64::new(0),
                frames: AtomicU64::new(0),
            }),
        }))
    }

    /// Streams (decoders) opened so far.
    pub fn streams(&self) -> u64 {
        self.state.streams.load(Ordering::Relaxed)
    }

    /// Frames written so far.
    pub fn frames(&self) -> u64 {
        self.state.frames.load(Ordering::Relaxed)
    }

    /// Writes what is buffered to the file.
    pub fn flush(&self) -> std::io::Result<()> {
        self.state
            .out
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .flush()
    }
}

impl SpeechCodecs for FrameDump {
    fn decoder(&self, id: &str) -> Option<Box<dyn SpeechDecoder>> {
        let real = self.inner.as_ref().and_then(|c| c.decoder(id));
        if real.is_none() && !IDS.contains(&id) {
            return None;
        }
        let stream = self.state.streams.fetch_add(1, Ordering::Relaxed) + 1;
        self.state.line(&format!("S {stream} {id}\n"));
        Some(Box::new(DumpDecoder {
            dump: self.state.clone(),
            stream,
            real,
        }))
    }

    fn available(&self, id: &str) -> bool {
        IDS.contains(&id) || self.inner.as_ref().is_some_and(|c| c.available(id))
    }
}

struct DumpDecoder {
    dump: Arc<State>,
    stream: u64,
    real: Option<Box<dyn SpeechDecoder>>,
}

impl SpeechDecoder for DumpDecoder {
    fn sample_rate(&self) -> u32 {
        self.real.as_ref().map_or(8000, |d| d.sample_rate())
    }

    fn decode(&mut self, coded: &[u8]) -> Vec<i16> {
        let mut s = String::with_capacity(8 + coded.len() * 2);
        let _ = write!(s, "F {} ", self.stream);
        for b in coded {
            let _ = write!(s, "{b:02x}");
        }
        s.push('\n');
        self.dump.line(&s);
        self.dump.frames.fetch_add(1, Ordering::Relaxed);
        self.real
            .as_mut()
            .map_or_else(Vec::new, |r| r.decode(coded))
    }

    fn conceal(&mut self) -> Option<Vec<i16>> {
        let pcm = self.real.as_mut()?.conceal()?;
        self.dump.line(&format!("L {}\n", self.stream));
        self.dump.frames.fetch_add(1, Ordering::Relaxed);
        Some(pcm)
    }
}

impl Drop for DumpDecoder {
    fn drop(&mut self) {
        let s = format!("E {}\n", self.stream);
        self.dump.line(&s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::CallVoice;

    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);
    impl Write for Buf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn writes_streams_frames_and_ends() {
        let buf = Buf::default();
        let dump = FrameDump::wrap(None, Box::new(buf.clone())).unwrap();
        let _g = crate::codec::install_local(dump.clone());
        let mut a = CallVoice::new("ambe2", 8000);
        let mut b = CallVoice::new("ambe2", 8000);
        assert!(a.frame(&[0x01, 0xab]));
        assert!(b.frame(&[0xff]));
        assert!(a.frame(&[0x00]));
        a.end_call();
        b.end_call();
        assert!(!CallVoice::new("nope", 8000).frame(&[1]));
        let text = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        assert_eq!(
            text,
            format!("{DUMP_HEADER}\nS 1 ambe2\nF 1 01ab\nS 2 ambe2\nF 2 ff\nF 1 00\nE 1\nE 2\n")
        );
        assert_eq!((dump.streams(), dump.frames()), (2, 3));
    }

    struct Conceals;
    impl SpeechDecoder for Conceals {
        fn sample_rate(&self) -> u32 {
            8000
        }
        fn decode(&mut self, _: &[u8]) -> Vec<i16> {
            vec![1; 240]
        }
        fn conceal(&mut self) -> Option<Vec<i16>> {
            Some(vec![2; 240])
        }
    }
    struct ConcealSet;
    impl SpeechCodecs for ConcealSet {
        fn decoder(&self, _: &str) -> Option<Box<dyn SpeechDecoder>> {
            Some(Box::new(Conceals))
        }
        fn available(&self, _: &str) -> bool {
            true
        }
    }

    #[test]
    fn lost_frames_are_l_lines_when_the_codec_conceals() {
        let buf = Buf::default();
        let dump = FrameDump::wrap(Some(Arc::new(ConcealSet)), Box::new(buf.clone())).unwrap();
        let _g = crate::codec::install_local(dump.clone());
        let mut a = CallVoice::new("tetra", 8000);
        a.conceal(30); // before the first frame: silence, nothing reaches the codec
        assert!(a.frame(&[1, 0]));
        a.conceal(150); // 5 frames: the last frame 3 times, then the codec's concealment
        a.end_call();
        let text = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
        assert_eq!(
            text,
            format!(
                "{DUMP_HEADER}\nS 1 tetra\n{}L 1\nL 1\nE 1\n",
                "F 1 0100\n".repeat(4)
            )
        );
    }
}
