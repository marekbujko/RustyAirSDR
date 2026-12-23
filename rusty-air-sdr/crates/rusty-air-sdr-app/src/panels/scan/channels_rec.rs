// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The recording of one listening channel ("Rec" on its card): the engine
//! copies the channel's sound into a bounded queue
//! (`ListenSpec::audio_out`); a thread writes it to a 16-bit WAV file
//! `hit_<time>_<MHz>_<mode>.wav` in the scan recordings folder. The engine
//! never waits: a full queue drops blocks.
//!
//! The window never waits either. The engine keeps its copy of the queue's
//! sender until it handles the next `SetListen`, which the window sends only
//! after it stopped the recorder: a stop that waited for the queue to be
//! closed would wait for itself. So [`ChannelRecorder::stop`] only tells the
//! thread, which writes what is queued at that moment and closes the file;
//! the panel asks each frame if it is [`ChannelRecorder::done`].

use crossbeam_channel::{Receiver, Sender, bounded, select};
use rusty_air_sdr_audio::wav::WavWriter;
use rusty_air_sdr_core::{AudioBlock, Result as CoreResult};
use rusty_air_sdr_scan::hitlog::hit_file_name;
use std::fs::File;
use std::io::{BufWriter, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Blocks waiting for the writer (a few seconds of sound).
const QUEUE: usize = 256;

/// The folder of the scan recordings, for one that starts now.
pub(super) fn scan_recordings_dir() -> PathBuf {
    crate::filedlg::ask_shared_dir();
    crate::filedlg::recordings_or(crate::filedlg::SCAN, rusty_air_sdr_store::default_root().join("scan-recordings"))
}

/// What the writer did so far.
#[derive(Debug, Default, Clone)]
struct Written {
    /// The files, oldest first (a new one when the sound changes its rate or its number of channels).
    files: Vec<PathBuf>,
    error: String,
}

pub(super) struct ChannelRecorder {
    tx: Sender<AudioBlock>,
    /// Dropped to stop the writer.
    stop: Option<Sender<()>>,
    written: Arc<Mutex<Written>>,
    thread: JoinHandle<()>,
}

impl ChannelRecorder {
    /// Start a recorder for the channel at `freq_hz` in `dir`. The file is made with the first sound.
    pub fn start(dir: &Path, freq_hz: f64, mode: &str) -> Result<ChannelRecorder, String> {
        let at_ms = (rusty_air_sdr_scan::util::wall_now() * 1000.0) as i64;
        let path = dir.join(hit_file_name(at_ms, freq_hz, mode));
        let (tx, rx) = bounded(QUEUE);
        let (stop, stopped) = bounded(0);
        let written = Arc::new(Mutex::new(Written::default()));
        let w = written.clone();
        let thread = std::thread::Builder::new()
            .name("scan-channel-rec".into())
            .spawn(move || {
                let mut file = None;
                let r = write(&path, &rx, &stopped, &w, &mut file);
                // also after an error: the header of what is on the disk
                let closed = file.map_or(Ok(()), |f| f.finish().map(|_| ()));
                if let Err(e) = r.and(closed)
                    && let Ok(mut w) = w.lock()
                {
                    let at = w.files.last().unwrap_or(&path).display().to_string();
                    w.error = format!("{at}: {e}");
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(ChannelRecorder { tx, stop: Some(stop), written, thread })
    }

    /// The queue for the engine.
    pub fn sender(&self) -> Sender<AudioBlock> {
        self.tx.clone()
    }

    /// End the recording: the writer closes the file soon. Never waits.
    pub fn stop(&mut self) {
        self.stop = None;
    }

    /// The writer ended: after `stop`, or because it could not write.
    pub fn done(&self) -> bool {
        self.thread.is_finished()
    }

    /// Stop and wait for the file, at most until `end` (the app closes).
    pub fn finish_by(&mut self, end: Instant) {
        self.stop();
        while !self.done() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// What to tell the user of a recorder that is `done`; an error when a part of the sound is not in a file.
    pub fn result(&self) -> Result<String, String> {
        let w = self.written.lock().map(|w| w.clone()).unwrap_or_default();
        let files: Vec<String> = w.files.iter().map(|p| p.display().to_string()).collect();
        match (w.error.is_empty(), files.is_empty()) {
            (false, true) => Err(format!("The recording ended, nothing was saved: {}", w.error)),
            (false, false) => Err(format!("The recording ended early: {}. What came before is in {}", w.error, files.join(", "))),
            (true, true) => Err("No file was saved: the channel gave no sound while it recorded.".into()),
            (true, false) => Ok(format!("Saved {}", files.join(", "))),
        }
    }
}

/// Make the file `path`, or `<name>_2`, `_3` ... beside it: never write over another recording.
fn create(path: &Path, b: &AudioBlock) -> CoreResult<(PathBuf, WavWriter)> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut p = path.to_owned();
    let mut n = 1;
    loop {
        match File::options().write(true).create_new(true).open(&p) {
            Ok(f) => return Ok((p, WavWriter::new(BufWriter::with_capacity(1 << 16, f), b.rate, b.channels)?)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists && n < 1000 => {
                n += 1;
                p = path.with_file_name(format!("{stem}_{n}.wav"));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Write what comes until the stop. The caller closes the last `file`.
fn write(path: &Path, rx: &Receiver<AudioBlock>, stopped: &Receiver<()>, written: &Mutex<Written>, file: &mut Option<WavWriter>) -> CoreResult<()> {
    // the blocks still to write, once the user stopped the recording
    let mut left: Option<usize> = None;
    loop {
        let b = match left {
            Some(0) => break,
            Some(n) => {
                left = Some(n - 1);
                rx.try_recv().ok()
            }
            None => select! {
                recv(rx) -> b => b.ok(),
                recv(stopped) -> _ => {
                    // not more than this: the engine can go on sending
                    left = Some(rx.len());
                    continue;
                }
            },
        };
        let Some(b) = b else { break };
        if b.rate == 0 || !(1..=2).contains(&b.channels) {
            continue;
        }
        // a WAV file has one format: the sound goes on in a new file when it changes
        if let Some(w) = file.take_if(|w| w.rate() != b.rate || w.channels() != b.channels) {
            w.finish()?;
        }
        let w = match file {
            Some(w) => w,
            None => {
                let (p, w) = create(path, &b)?;
                if let Ok(mut x) = written.lock() {
                    x.files.push(p);
                }
                file.insert(w)
            }
        };
        w.write_f32(&b.samples)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("scan-rec-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn block(rate: u32, channels: u16) -> AudioBlock {
        AudioBlock { rate, channels, samples: vec![0.25; 800] }
    }

    fn finish(r: &mut ChannelRecorder) -> Vec<PathBuf> {
        r.finish_by(Instant::now() + Duration::from_secs(5));
        assert!(r.done());
        r.written.lock().unwrap().files.clone()
    }

    #[test]
    fn writes_what_was_queued_and_goes_on_in_a_new_file_at_another_format() {
        let dir = dir("formats");
        let mut r = ChannelRecorder::start(&dir, 446.00625e6, "nfm").unwrap();
        let tx = r.sender();
        for _ in 0..3 {
            tx.send(block(8000, 1)).unwrap();
        }
        tx.send(block(8000, 2)).unwrap();
        // the engine still has its sender
        let files = finish(&mut r);
        assert_eq!(files.len(), 2, "{files:?}");
        assert!(files[0].to_string_lossy().contains("446.006"));
        assert_eq!(std::fs::read(&files[0]).unwrap().len(), 44 + 2400 * 2);
        assert_eq!(std::fs::read(&files[1]).unwrap().len(), 44 + 800 * 2, "the stereo part is kept");
        assert!(r.result().unwrap().starts_with("Saved "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stops_while_the_engine_goes_on_sending() {
        let dir = dir("steady");
        let mut r = ChannelRecorder::start(&dir, 446e6, "nfm").unwrap();
        let (tx, end) = (r.sender(), Arc::new(AtomicBool::new(false)));
        let e = end.clone();
        // faster than any pause that a writer could wait for
        let engine = std::thread::spawn(move || {
            while !e.load(Ordering::Relaxed) {
                let _ = tx.try_send(block(8000, 1));
                std::thread::sleep(Duration::from_micros(200));
            }
        });
        std::thread::sleep(Duration::from_millis(50));
        let t0 = Instant::now();
        r.stop();
        assert!(t0.elapsed() < Duration::from_millis(50), "the window does not wait");
        let files = finish(&mut r);
        end.store(true, Ordering::Relaxed);
        engine.join().unwrap();
        assert_eq!(files.len(), 1);
        assert!(std::fs::metadata(&files[0]).unwrap().len() > 44);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_recordings_of_one_second_are_two_files() {
        let dir = dir("names");
        let path = dir.join("hit_x.wav");
        let a = create(&path, &block(8000, 1)).unwrap().0;
        let b = create(&path, &block(8000, 1)).unwrap().0;
        assert_eq!((a, b), (path, dir.join("hit_x_2.wav")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn says_when_there_was_no_sound_and_when_it_cannot_write() {
        let dir = dir("errors");
        let mut r = ChannelRecorder::start(&dir, 446e6, "nfm").unwrap();
        assert!(finish(&mut r).is_empty());
        assert!(r.result().unwrap_err().contains("no sound"));
        // a file where the folder should be
        std::fs::write(&dir, "x").unwrap();
        let r = ChannelRecorder::start(&dir, 446e6, "nfm").unwrap();
        r.sender().send(block(8000, 1)).unwrap();
        let t0 = Instant::now();
        while !r.done() && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(r.done(), "the writer ends by itself");
        assert!(r.result().unwrap_err().contains("446.000MHz"));
        let _ = std::fs::remove_file(&dir);
    }
}
