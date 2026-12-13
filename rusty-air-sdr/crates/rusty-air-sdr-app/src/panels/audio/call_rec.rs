// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The call recorder: the sound of every call of the Calls tab is held in memory while it is on the air and a while
//! after, so that any call can be saved, also two at once (the two DMR time slots, trunked calls), as a WAV or MP3
//! file with a JSON file of its details, in `<recordings>/Calls/<date>/`, named by the time (UTC), the mode, the
//! frequency, the talkgroup or destination and the source (as the C++ voice monitor's "Record calls").
//!
//! A call is on the air while the Calls list has it on the air, and also while its stream still gives sound (a call
//! the list ended because no decode came for a while, but whose voice goes on): it ends [`QUIET`] after its last
//! sound. A call is saved when it ends if "Record each call" is on or the user pressed Record on its row; an ended call
//! whose sound is still held is saved when the user presses Save. Encrypted calls are never decoded, so never saved.
//!
//! The calls are the app's list ([`crate::widgets::calls::desk`]). An engine tap copies the sound to a worker
//! thread, which holds it and writes the files ([`super::call_file`]); this side says which call each sound belongs
//! to and when a call is to be saved.

use super::call_file::{Done, MAIN, Tapes, json_str};
use crate::widgets::calls::desk::{CallDesk, Tape};
use crate::widgets::calls::{Call, End};
use rusty_air_sdr_audio::timefmt::Utc;
use rusty_air_sdr_core::AudioBlock;
use rusty_air_sdr_engine::{Tap, TapCtx, TapEvent, TapMask};
use rusty_air_sdr_modes::registry;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// After the end of a call, the sound still in the pipeline goes into its file for this long.
const END_TAIL: Duration = Duration::from_millis(500);
/// A call the list no longer has on the air (and whose end did not come) is still recorded until its sound has been
/// quiet this long.
const QUIET: Duration = Duration::from_secs(2);

enum Msg {
    Audio(String, AudioBlock),
    Route(HashMap<String, u64>),
    Save { id: u64, path: PathBuf, json: String, mp3: bool },
    Drop(u64),
    #[cfg(test)]
    Sync(SyncSender<()>),
}

#[derive(Default)]
struct Shared {
    files: AtomicU64,
    last_file: Mutex<String>,
    error: Mutex<String>,
    /// Seconds of sound held of each call.
    held: Mutex<HashMap<u64, f64>>,
    /// When sound last came for each call.
    heard: Mutex<HashMap<u64, Instant>>,
    /// What saving each call gave.
    results: Mutex<HashMap<u64, Result<PathBuf, String>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The recorder of the calls. Keep it for the life of the app.
pub(super) struct CallRecorder {
    tx: SyncSender<Msg>,
    shared: Arc<Shared>,
    desk: CallDesk,
    /// The frequency each call was heard on.
    freq: HashMap<u64, f64>,
    /// When each call was first seen over.
    ending: HashMap<u64, Instant>,
    /// The calls handed to the writer or dropped.
    done: HashSet<u64>,
    route: HashMap<String, u64>,
    /// The calls being recorded now (they are saved when they end).
    recording: Vec<String>,
}

impl Default for CallRecorder {
    fn default() -> Self {
        CallRecorder::with_desk(CallDesk::global())
    }
}

fn work(rx: &Receiver<Msg>, s: &Shared) {
    let mut t = Tapes::default();
    while let Ok(m) = rx.recv() {
        let mut next = Some(m);
        let mut changed = false;
        // a batch: the sound of a frame, then what is held is told once
        while let Some(m) = next.take() {
            match m {
                Msg::Audio(stream, b) => {
                    t.audio(&stream, &b, Instant::now());
                    changed = true;
                }
                Msg::Route(r) => t.set_route(r),
                Msg::Save { id, path, json, mp3 } => {
                    let r = match t.save(id, &path, &json, mp3) {
                        Ok(Done::Saved(p, _)) => {
                            s.files.fetch_add(1, Ordering::Relaxed);
                            *lock(&s.last_file) = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            Ok(p)
                        }
                        Ok(Done::Silent) => Err("no sound".to_owned()),
                        Err(e) => {
                            *lock(&s.error) = format!("call recording: {e}");
                            Err(e.to_string())
                        }
                    };
                    lock(&s.results).insert(id, r);
                    changed = true;
                }
                Msg::Drop(id) => {
                    t.drop_call(id);
                    changed = true;
                }
                #[cfg(test)]
                Msg::Sync(tx) => {
                    *lock(&s.held) = t.held();
                    *lock(&s.heard) = t.heard();
                    let _ = tx.send(());
                }
            }
            next = rx.try_recv().ok();
        }
        if changed {
            *lock(&s.held) = t.held();
            *lock(&s.heard) = t.heard();
        }
    }
}

struct CallTap {
    tx: SyncSender<Msg>,
}

impl Tap for CallTap {
    fn name(&self) -> &str {
        "call recorder"
    }
    fn wants(&self) -> TapMask {
        TapMask::AUDIO | TapMask::STREAMS
    }
    fn event(&mut self, ev: &TapEvent<'_>, _ctx: &mut TapCtx) {
        // lost quietly when the worker is behind (a slow disk): the call goes on
        match ev {
            TapEvent::Audio(a) => {
                let _ = self.tx.try_send(Msg::Audio(MAIN.to_owned(), (*a).clone()));
            }
            TapEvent::StreamAudio(a) => {
                let _ = self.tx.try_send(Msg::Audio(a.stream.clone(), a.block.clone()));
            }
            _ => {}
        }
    }
}

/// A file-name part: letters, digits and '-', the rest '_'.
fn part(s: &str) -> String {
    s.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

fn known(v: &str) -> bool {
    !matches!(v.trim(), "" | "?" | "-1" | "-")
}

/// `<dir>/Calls/2026-12-11/180700_dmr_403.775MHz_TG9_from_2620001.wav` (UTC; `ext` is wav or mp3).
pub(super) fn call_path(dir: &Path, c: &Call, freq_hz: f64, ext: &str) -> PathBuf {
    let t = Utc::from_system(c.start);
    let mut stem = format!("{}_{}", t.time_compact(), part(c.mode.0));
    if freq_hz > 0.0 && freq_hz.is_finite() {
        stem += &format!("_{:.3}MHz", freq_hz / 1e6);
    }
    if known(&c.to) {
        stem += &if c.group { format!("_TG{}", part(&c.to)) } else { format!("_to_{}", part(&c.to)) };
    } else if known(&c.call_id) {
        stem += &format!("_call{}", part(&c.call_id));
    }
    if known(&c.from) {
        stem += &format!("_from_{}", part(&c.from));
    }
    let day = dir.join("Calls").join(t.date_iso());
    let mut p = day.join(format!("{stem}.{ext}"));
    for k in 2..1000 {
        if !p.exists() {
            break;
        }
        p = day.join(format!("{stem}_{k}.{ext}"));
    }
    p
}

/// The details of a call, for the JSON file (`audio_s` and `file` are filled in by the writer).
pub(super) fn call_json(c: &Call, freq_hz: f64, end: SystemTime) -> String {
    let opt = |v: &str| if known(v) { json_str(v) } else { "null".into() };
    let mut j = String::from("{\n");
    j += &format!("  \"mode\": {},\n  \"mode_name\": {},\n", json_str(c.mode.0), json_str(registry::name(c.mode)));
    j += &format!("  \"frequency_hz\": {freq_hz:.0},\n");
    j += &format!("  \"name\": {},\n  \"to\": {},\n  \"from\": {},\n  \"group\": {},\n", json_str(&c.name()), opt(&c.to), opt(&c.from), c.group);
    j += &format!("  \"slot\": {},\n  \"call_id\": {},\n  \"network\": {},\n", opt(&c.slot), opt(&c.call_id), opt(&c.network));
    j += &format!("  \"emergency\": {},\n", c.emergency);
    j += &format!("  \"start_utc\": {},\n  \"end_utc\": {},\n", json_str(&crate::format::iso_utc(c.start)), json_str(&crate::format::iso_utc(end)));
    j += &format!("  \"length_s\": {:.2},\n", c.length_s());
    if let Some(e) = c.errors_pct {
        j += &format!("  \"errors_pct\": {e:.1},\n");
    }
    j += "  \"details\": {";
    let d: Vec<String> = c.details.iter().map(|(k, v)| format!("{}: {}", json_str(k), json_str(v))).collect();
    j += &d.join(", ");
    j += "},\n  \"audio_s\": 0,\n  \"file\": \"\"\n}\n";
    j
}

/// A call whose sound is heard here now (`now`: the wall clock; a list that is not updated any more ends its calls).
/// `sounding`: its stream gave sound in the last [`QUIET`], so a call the list let go silent goes on until its end.
fn on_air(c: &Call, now: SystemTime, sounding: bool) -> bool {
    let recent = now.duration_since(c.last).map_or(true, |t| t <= c.idle_after());
    c.end == End::Open && !c.encrypted && !c.elsewhere() && ((c.active && recent) || sounding)
}

impl CallRecorder {
    /// A recorder of the calls of `desk`.
    pub(super) fn with_desk(desk: CallDesk) -> Self {
        let (tx, rx) = sync_channel(1024);
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        let _ = std::thread::Builder::new().name("rusty-air-sdr-callrec".into()).spawn(move || work(&rx, &s));
        CallRecorder {
            tx,
            shared,
            desk,
            freq: HashMap::new(),
            ending: HashMap::new(),
            done: HashSet::new(),
            route: HashMap::new(),
            recording: Vec::new(),
        }
    }

    pub(super) fn tap(&self) -> Box<dyn Tap> {
        Box::new(CallTap { tx: self.tx.clone() })
    }

    pub(super) fn desk(&self) -> &CallDesk {
        &self.desk
    }

    /// Files saved, the calls being recorded, the last file, the last error.
    pub(super) fn status(&self) -> (u64, Vec<String>, String, String) {
        (self.shared.files.load(Ordering::Relaxed), self.recording.clone(), lock(&self.shared.last_file).clone(), lock(&self.shared.error).clone())
    }

    /// A call is being recorded now.
    pub(super) fn busy(&self) -> bool {
        !self.recording.is_empty()
    }

    /// A new engine: the calls of before end by themselves (the list ends them).
    pub(super) fn reset(&mut self) {
        self.route.clear();
        let _ = self.tx.send(Msg::Route(HashMap::new()));
    }

    /// Each frame. `auto`: "Record each call"; `dir`: the recordings folder; `mp3`: save as MP3; `freq_hz`: where
    /// the receiver listens.
    pub(super) fn tick(&mut self, auto: bool, dir: &str, mp3: bool, freq_hz: f64) {
        let now = Instant::now();
        let wall = SystemTime::now();
        let mut msgs = Vec::new();
        {
            let mut d = self.desk.lock();
            d.attached = true;
            d.auto = auto;
            d.dir = dir.to_owned();
            let heard = lock(&self.shared.heard).clone();
            let sounding = |c: &Call| heard.get(&c.id).is_some_and(|t| now.saturating_duration_since(*t) < QUIET);
            let live = |c: &Call| on_air(c, wall, sounding(c));
            // the call of each stream: the newest call on the air of each slot, and the newest of all for the one sound
            let mut route: HashMap<String, (u64, SystemTime)> = HashMap::new();
            for c in d.calls.iter().filter(|c| live(c)) {
                self.freq.entry(c.id).or_insert(freq_hz);
                let keys = if c.slot.is_empty() { vec![MAIN.to_owned()] } else { vec![MAIN.to_owned(), c.slot.clone()] };
                for k in keys {
                    let e = route.entry(k).or_insert((c.id, c.last));
                    if c.last > e.1 {
                        *e = (c.id, c.last);
                    }
                }
            }
            let route: HashMap<String, u64> = route.into_iter().map(|(k, v)| (k, v.0)).collect();
            if route != self.route {
                self.route.clone_from(&route);
                msgs.push(Msg::Route(route));
            }
            self.recording.clear();
            let ids: HashSet<u64> = d.calls.iter().map(|c| c.id).collect();
            for c in &d.calls {
                let id = c.id;
                let wanted = (auto && !c.elsewhere()) || d.save.contains(&id);
                if self.done.contains(&id) {
                    continue;
                }
                if c.encrypted {
                    msgs.push(Msg::Drop(id));
                    self.done.insert(id);
                    continue;
                }
                if live(c) {
                    self.ending.remove(&id);
                    if wanted {
                        self.recording.push(c.name());
                    }
                    continue;
                }
                let t = *self.ending.entry(id).or_insert(now);
                if !wanted {
                    continue;
                }
                if now.duration_since(t) < END_TAIL {
                    self.recording.push(c.name());
                    continue;
                }
                let f = self.freq.get(&id).copied().unwrap_or(freq_hz);
                let path = call_path(Path::new(dir), c, f, if mp3 { "mp3" } else { "wav" });
                msgs.push(Msg::Save { id, path, json: call_json(c, f, SystemTime::now()), mp3 });
                self.done.insert(id);
            }
            // what is held of each call, for the rows of the Calls tab
            let held = lock(&self.shared.held).clone();
            let mut results = lock(&self.shared.results);
            results.retain(|id, _| ids.contains(id));
            let mut tapes = HashMap::new();
            for id in held.keys().chain(results.keys()) {
                let r = results.get(id);
                tapes.insert(
                    *id,
                    Tape {
                        secs: held.get(id).copied().unwrap_or(0.0),
                        saved: r.and_then(|r| r.as_ref().ok().cloned()),
                        error: r.and_then(|r| r.as_ref().err().cloned()),
                    },
                );
            }
            d.tapes = tapes;
            d.save.retain(|id| ids.contains(id));
            self.freq.retain(|id, _| ids.contains(id));
            self.ending.retain(|id, _| ids.contains(id));
            self.done.retain(|id| ids.contains(id));
        }
        for m in msgs {
            // the routes and the saves are never dropped: wait for room
            let _ = self.tx.send(m);
        }
    }

    /// Hands a block of sound to the worker as the tap does (tests).
    #[cfg(test)]
    pub(super) fn feed(&self, stream: &str, a: &AudioBlock) {
        let _ = self.tx.send(Msg::Audio(stream.to_owned(), a.clone()));
    }

    /// Waits until the worker did what it got (tests).
    #[cfg(test)]
    pub(super) fn flush(&self) {
        let (t, r) = sync_channel(1);
        let _ = self.tx.send(Msg::Sync(t));
        let _ = r.recv_timeout(Duration::from_secs(5));
    }
}
