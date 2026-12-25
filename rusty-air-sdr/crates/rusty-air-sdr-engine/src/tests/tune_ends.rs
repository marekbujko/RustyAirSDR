// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tunes by hand that end late, never, or without a new frequency (worker/tune.rs).

use super::tune::{HOME, WAIT, Way, live, live_with};
use super::*;

/// Longer than `TUNE_MAX` of the tests (2 s).
const LATE_MS: u64 = 3_000;

#[test]
fn a_tune_that_ends_very_late_is_told_and_the_rows_come_back() {
    let (e, tunes) = live(Way::ReadsOn, LATE_MS, false, 60e3);
    e.send(Command::SetCenter(101e6));
    let s = wait_for(&e, WAIT, |s| s.error.is_some());
    assert!(s.error.as_deref().is_some_and(|m| m.contains("does not answer")), "{:?}", s.error);
    assert_eq!(s.center, HOME);
    // the user goes on meanwhile
    e.send(Command::SetOffset(50e3));
    let s = wait_for(&e, WAIT, |s| s.center == 101e6);
    assert_eq!((s.error.as_deref(), s.offset), (None, 50e3));
    wait_for(&e, WAIT, |n| n.spectrum_seq > s.spectrum_seq + 5);
    assert_eq!(*tunes.lock().unwrap(), vec![101e6]);
}

#[test]
fn a_radio_that_never_answers_is_opened_again() {
    let (e, tunes) = live(Way::Stuck, 0, false, 60e3);
    e.send(Command::SetCenter(101e6));
    tunes.wait_begun(101e6);
    // this needs the radio, so the engine waits for the tune, but not without an end
    e.send(Command::SetDcMode(crate::DcMode::Remove));
    let seq = e.snapshot().spectrum_seq;
    let s = wait_for(&e, WAIT, |s| s.running && s.center == 101e6 && s.spectrum_seq > seq + 5);
    assert_eq!(s.offset, 60e3);
}

/// Asks for a move when `ask` is set, and takes it that it was made.
struct MovesRx {
    ask: Arc<std::sync::atomic::AtomicBool>,
    tuned: (Hz, Hz),
}

impl Receiver for MovesRx {
    fn mode(&self) -> ModeId {
        ModeId("nfm")
    }
    fn process(&mut self, _iq: &[Complex32], out: &mut RxOutput) {
        if self.ask.swap(false, Ordering::SeqCst) {
            self.tuned.1 = 1_234.0;
            out.retune = Some(RetuneRequest::Offset(1_234.0));
        }
    }
    fn status(&self) -> RxStatus {
        RxStatus { text: format!("{} {}", self.tuned.0, self.tuned.1), ..RxStatus::default() }
    }
    fn reset(&mut self) {}
    fn set_tuning(&mut self, center: Hz, offset: Hz) {
        self.tuned = (center, offset);
    }
}

#[test]
fn a_receiver_hears_that_its_move_during_a_failed_tune_was_not_made() {
    let ask = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (mut f, _) = factories(tone_src(0.0), 0, None);
    let a = ask.clone();
    f.make_receiver = Box::new(move |_| Some(Box::new(MovesRx { ask: a.clone(), tuned: (0.0, 0.0) }) as Box<dyn Receiver>));
    let (e, tunes) = live_with(Way::ReadsOn, 1_800, true, 60e3, f);
    wait_for(&e, WAIT, |s| s.status.text == "100000000 60000");
    e.send(Command::SetCenter(101e6));
    tunes.wait_begun(101e6);
    ask.store(true, Ordering::SeqCst);
    // it must ask before the end of the tune (1.8 s, under the 2 s of `TUNE_MAX`)
    let s = wait_for(&e, WAIT, |s| s.error.is_some());
    assert_eq!((s.center, s.offset), (HOME, 60e3));
    assert!(!ask.load(Ordering::SeqCst), "it asked");
    wait_for(&e, WAIT, |s| s.status.text == "100000000 60000");
}
