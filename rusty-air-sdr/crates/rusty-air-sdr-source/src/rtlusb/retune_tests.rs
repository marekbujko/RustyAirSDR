// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A tune on a thread of its own (`retune`), on a fake dongle that waits where the test wants.

use super::*;

/// Where the fake dongle waits in a tune.
#[derive(Default)]
struct Hold {
    before_the_move: AtomicBool,
    after_the_move: AtomicBool,
    /// The control calls fail.
    dead: AtomicBool,
    moved: AtomicBool,
    calls: std::sync::atomic::AtomicU32,
}

struct Held(FakeRtl, Arc<Hold>);

impl Held {
    fn wait(&self, on: &AtomicBool) {
        while on.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn call(&self) -> bool {
        self.1.calls.fetch_add(1, Ordering::SeqCst);
        if self.1.moved.load(Ordering::SeqCst) {
            self.wait(&self.1.after_the_move);
        }
        self.1.dead.load(Ordering::SeqCst)
    }
}

impl UsbTransfer for Held {
    fn control_in(&mut self, rt: u8, rq: u8, v: u16, i: u16, b: &mut [u8], t: u32) -> i32 {
        if self.call() {
            return code::NO_DEVICE;
        }
        self.0.control_in(rt, rq, v, i, b, t)
    }
    fn control_out(&mut self, rt: u8, rq: u8, v: u16, i: u16, d: &[u8], t: u32) -> i32 {
        if self.call() {
            return code::NO_DEVICE;
        }
        self.0.control_out(rt, rq, v, i, d, t)
    }
    fn bulk_read(&mut self, ep: u8, b: &mut [u8], t: u32) -> i32 {
        self.0.bulk_read(ep, b, t)
    }
    fn string_descriptor(&mut self, w: UsbString, o: &mut [u8]) -> i32 {
        self.0.string_descriptor(w, o)
    }
    fn reset_device(&mut self) -> i32 {
        self.0.reset_device()
    }
    fn delay_ms(&mut self, _: u32) {}
    fn frequency_moves(&mut self) {
        self.wait(&self.1.before_the_move);
        self.1.moved.store(true, Ordering::SeqCst);
    }
}

fn held() -> (RtlUsbSource, mpsc::Sender<Vec<u8>>, Arc<Hold>) {
    let hold = Arc::new(Hold::default());
    let usb = Held(FakeRtl::new(FakeChip::R820T), hold.clone());
    let dev = RtlSdr::open(AnyUsb::new(usb)).map_err(|e| e.0).unwrap();
    let (tx, rx) = mpsc::channel();
    let cfg = RtlUsbConfig { center: 446e6, ..RtlUsbConfig::default() };
    let s = RtlUsbSource::start(dev, Box::new(ChanStream(rx)), "fake".into(), &cfg).unwrap();
    hold.moved.store(false, Ordering::SeqCst);
    (s, tx, hold)
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A block of one value, to see which one `read` gives.
fn block(v: u8) -> Vec<u8> {
    vec![v; 200]
}

fn value(v: u8) -> f32 {
    let mut o = Vec::new();
    crate::queue::cu8_to_complex(&[v, v], &mut o);
    o[0].re
}

/// The first samples of a block, by the values in it.
fn seen(v: &[Complex32]) -> Vec<f32> {
    let mut o: Vec<f32> = v.iter().map(|c| c.re).collect();
    o.dedup();
    o
}

fn drain(s: &mut RtlUsbSource) -> Vec<f32> {
    std::thread::sleep(Duration::from_millis(60));
    let mut buf = vec![Complex32::default(); 4096];
    let n = s.read(&mut buf).unwrap();
    seen(&buf[..n])
}

#[test]
fn reads_go_on_in_a_tune_and_give_no_sample_of_the_way() {
    let (mut s, tx, hold) = held();
    hold.before_the_move.store(true, Ordering::SeqCst);
    hold.after_the_move.store(true, Ordering::SeqCst);
    assert_eq!(s.start_tune(446.3e6).unwrap(), None);
    // still on the old frequency
    tx.send(block(10)).unwrap();
    assert_eq!(seen(&read_n(&mut s, 100)), [value(10)]);
    assert!(s.poll_tune().is_none());
    assert_eq!(s.center_frequency(), 446e6);
    // on the way
    hold.before_the_move.store(false, Ordering::SeqCst);
    until("moved", || hold.moved.load(Ordering::SeqCst));
    std::thread::sleep(Duration::from_millis(20));
    tx.send(block(20)).unwrap();
    assert!(drain(&mut s).is_empty());
    assert!(s.poll_tune().is_none());
    // there: the first block was being filled meanwhile
    hold.after_the_move.store(false, Ordering::SeqCst);
    let mut got = None;
    until("tuned", || {
        got = s.poll_tune();
        got.is_some()
    });
    assert_eq!(got.unwrap().unwrap(), 446.3e6);
    assert_eq!(s.center_frequency(), 446.3e6);
    assert!(s.poll_tune().is_none(), "told once");
    for v in [30, 40, 50] {
        tx.send(block(v)).unwrap();
    }
    assert_eq!(seen(&read_n(&mut s, 200)), [value(40), value(50)]);
    assert_eq!(s.dropped_samples(), 0);
}

#[test]
fn what_the_screen_asks_does_not_wait_for_a_tune() {
    let (mut s, _tx, hold) = held();
    let stages = s.gain_stages();
    hold.before_the_move.store(true, Ordering::SeqCst);
    s.start_tune(446.3e6).unwrap();
    // would hang here
    assert_eq!(s.gain_stages().len(), stages.len());
    assert!(s.notes().is_empty());
    assert_eq!(s.sample_rate(), 2_400_000.0);
    assert!(!s.describe().is_empty());
    hold.before_the_move.store(false, Ordering::SeqCst);
}

#[test]
fn a_change_in_a_tune_waits_and_the_tune_is_still_told() {
    let (mut s, _tx, _hold) = held();
    for (i, f) in [446.3e6, 100e6, 446.1e6, 433e6].into_iter().enumerate() {
        s.start_tune(f).unwrap();
        match i {
            0 => s.set_gain(Some(20.0)).unwrap(),
            1 => s.set_ppm(3).unwrap(),
            2 => drop(s.set_sample_rate(2_048_000.0).unwrap()),
            _ => s.set_gain(None).unwrap(),
        }
        let mut got = None;
        until("tuned", || {
            got = s.poll_tune();
            got.is_some()
        });
        assert!((got.unwrap().unwrap() - f).abs() < 2.0, "{f}");
        assert!((s.center_frequency() - f).abs() < 2.0, "{f}");
    }
    // another tune takes the place of the first
    s.start_tune(100e6).unwrap();
    assert_eq!(s.set_center_frequency(101e6).unwrap(), 101e6);
    assert!(s.poll_tune().is_none());
    assert_eq!(s.center_frequency(), 101e6);
}

#[test]
fn a_tune_that_fails_is_told_and_the_samples_go_on() {
    let (mut s, tx, hold) = held();
    hold.dead.store(true, Ordering::SeqCst);
    assert_eq!(s.start_tune(446.3e6).unwrap(), None);
    let mut got = None;
    until("ended", || {
        got = s.poll_tune();
        got.is_some()
    });
    assert!(got.unwrap().is_err());
    assert_eq!(s.center_frequency(), 446e6);
    for v in [30, 40] {
        tx.send(block(v)).unwrap();
    }
    assert_eq!(seen(&read_n(&mut s, 100)), [value(40)]);
}

#[test]
fn closing_in_a_tune_waits_for_it() {
    let (mut s, tx, hold) = held();
    hold.before_the_move.store(true, Ordering::SeqCst);
    s.start_tune(446.3e6).unwrap();
    let h = hold.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        h.before_the_move.store(false, Ordering::SeqCst);
    });
    drop(s);
    assert!(hold.moved.load(Ordering::SeqCst), "the tune ended first");
    t.join().unwrap();
    let calls = hold.calls.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(calls, hold.calls.load(Ordering::SeqCst), "USB after the close");
    drop(tx);
}
