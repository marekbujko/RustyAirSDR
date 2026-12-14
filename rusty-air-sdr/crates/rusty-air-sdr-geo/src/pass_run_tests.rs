// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;

/// A receiver that applies a request one frame late, as the app does.
#[derive(Default)]
struct Fake {
    running: bool,
    tx: bool,
    mode: String,
    tuned: (f64, f64),
    recording: bool,
    want_start: bool,
    want_stop: bool,
    want_mode: Option<String>,
    log: Vec<String>,
    tunes: u32,
}

impl Fake {
    fn frame(&mut self) {
        if let Some(m) = self.want_mode.take() {
            self.mode = m;
        }
        if std::mem::take(&mut self.want_start) {
            self.running = true;
        }
        if std::mem::take(&mut self.want_stop) {
            self.running = false;
        }
    }
}

impl PassHost for Fake {
    fn running(&self) -> bool {
        self.running
    }
    fn transmitting(&self) -> bool {
        self.tx
    }
    fn mode(&self) -> String {
        self.mode.clone()
    }
    fn tuned(&self) -> (f64, f64) {
        self.tuned
    }
    fn set_mode(&mut self, mode: &str) {
        self.want_mode = Some(mode.to_owned());
    }
    fn tune(&mut self, center: f64, offset: f64) {
        self.tuned = (center, offset);
        self.tunes += 1;
    }
    fn start(&mut self) {
        self.want_start = true;
    }
    fn stop(&mut self) {
        self.want_stop = true;
    }
    fn recording(&self) -> bool {
        self.recording
    }
    fn record(&mut self, on: bool) {
        self.recording = on;
    }
    fn doppler_hz(&self, _: &RunJob, t: f64) -> f64 {
        // 10 kHz at the rise (t = 100) down to -10 kHz at the set (t = 700)
        10_000.0 - (t - 100.0) * 20_000.0 / 600.0
    }
    fn log(&mut self, line: String) {
        self.log.push(line);
    }
}

fn job(mode: &str) -> RunJob {
    let pass = Pass { aos: 100.0, los: 700.0, tca: 400.0, max_el_deg: 40.0, ..Pass::default() };
    RunJob {
        norad: 25544,
        name: "ISS".into(),
        mode: mode.into(),
        hz: 145.8e6,
        pass,
        start: 100.0,
        end: 700.0,
        start_receiver: true,
        record: true,
        take_over: false,
        follow_doppler: true,
        retune_tol_hz: 150.0,
    }
}

/// Run from `t0` to `t1` in one-second frames.
fn run(r: &mut PassRunner, f: &mut Fake, j: Option<&RunJob>, t0: f64, t1: f64, out: &mut Vec<PassResult>) {
    let mut t = t0;
    while t < t1 {
        r.tick(t, j, f, out);
        f.frame();
        t += 1.0;
    }
}

#[test]
fn a_stopped_receiver_starts_records_follows_and_is_put_back() {
    let mut f = Fake { mode: "fm".into(), tuned: (98e6, 50e3), ..Fake::default() };
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    let j = job("nfm");
    run(&mut r, &mut f, Some(&j), 80.0, 101.0, &mut out);
    assert!(f.running && f.mode == "nfm");
    assert!((f.tuned.0 - (145.8e6 + 10_000.0)).abs() < 200.0, "{:?}", f.tuned);
    assert_eq!(f.tuned.1, 0.0);
    run(&mut r, &mut f, Some(&j), 101.0, 400.0, &mut out);
    assert!(f.recording && r.recording_iq() && r.following());
    assert!(r.retunes() > 30, "retunes {}", r.retunes());
    run(&mut r, &mut f, Some(&j), 400.0, 702.0, &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].outcome, PassOutcome::Completed);
    assert!(out[0].recorded);
    assert!(!f.recording && !f.running);
    assert_eq!((f.mode.as_str(), f.tuned), ("fm", (98e6, 50e3)));
    // the same pass is not started again
    run(&mut r, &mut f, Some(&j), 702.0, 705.0, &mut out);
    assert!(!r.active() && out.len() == 1);
}

#[test]
fn a_receiver_in_another_mode_is_skipped_unless_taken_over() {
    let mut f = Fake { running: true, mode: "fm".into(), tuned: (98e6, 0.0), ..Fake::default() };
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    run(&mut r, &mut f, Some(&job("nfm")), 90.0, 120.0, &mut out);
    assert_eq!(out[0].outcome, PassOutcome::SkippedBusy);
    assert_eq!((f.mode.as_str(), f.tuned), ("fm", (98e6, 0.0)));

    let mut f = Fake { running: true, mode: "fm".into(), tuned: (98e6, 0.0), ..Fake::default() };
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    let j = RunJob { take_over: true, ..job("nfm") };
    run(&mut r, &mut f, Some(&j), 90.0, 300.0, &mut out);
    assert!(out.is_empty() && f.mode == "nfm" && f.running && r.following());
    run(&mut r, &mut f, Some(&j), 300.0, 702.0, &mut out);
    assert_eq!(out[0].outcome, PassOutcome::Completed);
    // still running, back in its own mode and frequency
    assert!(f.running);
    assert_eq!((f.mode.as_str(), f.tuned), ("fm", (98e6, 0.0)));
}

#[test]
fn the_same_mode_keeps_running_and_an_empty_mode_keeps_the_mode() {
    let mut f = Fake { running: true, mode: "nfm".into(), tuned: (145.5e6, 12_500.0), ..Fake::default() };
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    run(&mut r, &mut f, Some(&job("")), 90.0, 400.0, &mut out);
    assert!(r.following() && (f.tuned.0 - 145.8e6).abs() < 5_000.0 && f.tuned.1 == 0.0, "on the satellite: {:?}", f.tuned);
    run(&mut r, &mut f, Some(&job("")), 400.0, 702.0, &mut out);
    assert_eq!(out[0].outcome, PassOutcome::Completed);
    assert!(f.running && f.mode == "nfm");
    assert_eq!(f.tuned, (145.5e6, 12_500.0), "back where the user was");

    // cancelled in the middle: also back, not left on the satellite
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    run(&mut r, &mut f, Some(&job("")), 90.0, 300.0, &mut out);
    run(&mut r, &mut f, None, 300.0, 302.0, &mut out);
    assert_eq!(out[0].outcome, PassOutcome::Cancelled);
    assert_eq!(f.tuned, (145.5e6, 12_500.0));
}

#[test]
fn a_change_by_hand_ends_following_and_our_recording() {
    let mut f = Fake { mode: "nfm".into(), ..Fake::default() };
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    let j = job("nfm");
    run(&mut r, &mut f, Some(&j), 90.0, 200.0, &mut out);
    assert!(f.recording);
    f.mode = "fm".into();
    run(&mut r, &mut f, Some(&j), 200.0, 702.0, &mut out);
    assert!(!r.following() || !r.active());
    assert!(!f.recording);
    // the user's receiver is left alone at the end
    assert!(f.running && f.mode == "fm");
    assert!(f.log.iter().any(|l| l.contains("changed by hand")));
}

#[test]
fn a_users_recording_is_not_stopped() {
    let mut f = Fake { running: true, mode: "nfm".into(), recording: true, ..Fake::default() };
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    run(&mut r, &mut f, Some(&job("nfm")), 90.0, 702.0, &mut out);
    assert!(!out[0].recorded);
    assert!(f.recording);
}

#[test]
fn transmitting_skips_and_a_receiver_that_never_starts_fails() {
    let mut f = Fake { tx: true, ..Fake::default() };
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    run(&mut r, &mut f, Some(&job("nfm")), 90.0, 95.0, &mut out);
    assert_eq!(out[0].outcome, PassOutcome::SkippedTx);
    assert!(!f.want_start && !f.running);

    struct Dead(Fake);
    impl PassHost for Dead {
        fn running(&self) -> bool {
            false
        }
        fn transmitting(&self) -> bool {
            false
        }
        fn mode(&self) -> String {
            self.0.mode()
        }
        fn tuned(&self) -> (f64, f64) {
            self.0.tuned
        }
        fn set_mode(&mut self, m: &str) {
            self.0.set_mode(m)
        }
        fn tune(&mut self, c: f64, o: f64) {
            self.0.tune(c, o)
        }
        fn start(&mut self) {}
        fn stop(&mut self) {}
        fn recording(&self) -> bool {
            false
        }
        fn record(&mut self, _: bool) {}
        fn doppler_hz(&self, j: &RunJob, t: f64) -> f64 {
            self.0.doppler_hz(j, t)
        }
        fn log(&mut self, _: String) {}
    }
    let mut d = Dead(Fake::default());
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    for t in 90..200 {
        r.tick(f64::from(t), Some(&job("nfm")), &mut d, &mut out);
    }
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].outcome, PassOutcome::Failed);
}

#[test]
fn a_job_that_goes_away_cancels_and_new_elements_move_the_end() {
    let mut f = Fake::default();
    let (mut r, mut out) = (PassRunner::default(), Vec::new());
    let j = job("");
    run(&mut r, &mut f, Some(&j), 90.0, 150.0, &mut out);
    let mut moved = j.clone();
    moved.pass.tca += 4.0;
    moved.end = 710.0;
    run(&mut r, &mut f, Some(&moved), 150.0, 705.0, &mut out);
    assert!(r.active() && out.is_empty());
    run(&mut r, &mut f, None, 705.0, 706.0, &mut out);
    assert_eq!(out[0].outcome, PassOutcome::Cancelled);
    assert!(!f.running);
}

#[test]
fn priorities() {
    assert!(queue_priority(0, true) > queue_priority(9, false));
    assert!(same_pass(&Pass { tca: 10.0, ..Pass::default() }, &Pass { tca: 200.0, ..Pass::default() }, 300.0));
}
