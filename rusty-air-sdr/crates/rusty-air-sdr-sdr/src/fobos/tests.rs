// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;

#[test]
fn plan_keeps_one_output_rate() {
    let stock: Vec<f64> = {
        let mut v = stock::RATES.to_vec();
        v.sort_by(f64::total_cmp);
        v
    };
    let p = plan(&stock, 2.4e6, None);
    assert_eq!(p.out_hz, 8e6);
    assert_eq!(p.hf, Some((80e6, 10)));
    assert_eq!(plan(&stock, 2.4e6, Some(40e6)).hf, Some((40e6, 5)));
    assert_eq!(
        plan(&stock, 30e6, None),
        Plan {
            out_hz: 32e6,
            hf: None
        }
    );
    assert_eq!(plan(&stock, 200e6, None).out_hz, 80e6);
}

#[test]
fn gain_split() {
    assert_eq!(split_gain(0.0), (0, 0));
    assert_eq!(split_gain(20.0), (2, 2));
    assert_eq!(split_gain(95.0), (3, 31));
    assert_eq!(split_gain(f32::NAN), (0, 0));
    assert_eq!(lna_step(16.0), 2);
    assert_eq!(lna_step(33.0), 3);
}

// ---- the port against RigExpert's libraries ----
//
// testdata/*.txt were made by running libfobos 2.4.1 and libfobos-sdr-agile
// 3.3.0 on a fake libusb that logs every control request (testdata/harness:
// `gcc -I/usr/include/libusb-1.0 -I<libfobos>/fobos stock_main.c fakeusb.c
// -lm`, run with no argument for hardware 3.0.0 or with "2.0.0"; the same
// for agile_main.c with libfobos-sdr-agile). The same calls through our
// driver must give the same requests, the same tuned frequencies and the
// same samples.

use crate::usb::Control;
use std::sync::{Arc, Mutex};

struct LogCtl {
    log: Arc<Mutex<Vec<String>>>,
    hw: &'static str,
}

impl Control for LogCtl {
    fn vendor_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        len: usize,
    ) -> std::result::Result<Vec<u8>, String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("in {request:02x} {value:04x} {index:04x} {len}"));
        let s = match value {
            0 => self.hw,
            1 => "3.1.0",
            _ => "b1",
        };
        let mut v = s.as_bytes().to_vec();
        v.resize(len, 0);
        Ok(v)
    }

    fn vendor_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> std::result::Result<(), String> {
        let mut l = format!("out {request:02x} {value:04x} {index:04x}");
        for b in data {
            l += &format!(" {b:02x}");
        }
        self.log.lock().unwrap().push(l);
        Ok(())
    }
}

/// Compares a run with a golden file: request lines exactly, numbers
/// within `tol`.
fn compare(golden: &str, got: &[String]) {
    let want: Vec<&str> = golden
        .lines()
        .filter(|l| !l.starts_with("# ") || l.starts_with("# actual"))
        .collect();
    assert_eq!(want.len(), got.len(), "line count");
    for (i, (w, g)) in want.iter().zip(got).enumerate() {
        if w.starts_with("in ") || w.starts_with("out ") {
            assert_eq!(*w, g, "line {i}");
            continue;
        }
        let wn: Vec<f64> = w
            .split_whitespace()
            .filter_map(|t| t.parse().ok())
            .collect();
        let gn: Vec<f64> = g
            .split_whitespace()
            .filter_map(|t| t.parse().ok())
            .collect();
        assert_eq!(wn.len(), gn.len(), "line {i}: {w} / {g}");
        for (a, b) in wn.iter().zip(&gn) {
            let tol = if w.starts_with("# actual") {
                1e-3
            } else {
                2e-7 + 1e-6 * a.abs()
            };
            assert!((a - b).abs() <= tol, "line {i}: {w} / {g}");
        }
    }
}

struct Lcg(u32);
impl Lcg {
    fn next(&mut self) -> u16 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
        ((self.0 >> 8) & 0xffff) as u16
    }
}

fn bytes_of(w: &[i16]) -> Vec<u8> {
    w.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn stock_run(hw: &'static str) -> Vec<String> {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut r = stock::StockRadio::open(Box::new(LogCtl {
        log: Arc::clone(&log),
        hw,
    }))
    .unwrap();
    r.set_rate(8e6).unwrap();
    let fs = [
        100e6, 433.92e6, 1090e6, 2250e6, 2400e6, 2600e6, 3050e6, 3150e6, 3300e6, 3500e6, 3800e6,
        4400e6, 5800e6, 6900e6,
    ];
    for f in fs {
        let a = r.set_freq(f).unwrap();
        log.lock().unwrap().push(format!("# actual {a:.3}"));
    }
    r.set_gain(2, 10).unwrap();
    r.set_rate(40e6).unwrap();
    r.set_direct(true).unwrap();
    r.set_direct(false).unwrap();
    r.set_clock(true).unwrap();
    r.close();
    let mut out = log.lock().unwrap().clone();
    // the conversion: band swap on (I/Q in the radio's order), then the HF
    // inputs, then the swap off
    let mut c = convert::Conv::new(false);
    c.swap_iq = true;
    let mut rng = Lcg(12345);
    let n = 4096;
    for blk in 0..6 {
        let raw: Vec<i16> = (0..2 * n)
            .map(|i| {
                let r = rng.next();
                let v = if i & 1 == 1 {
                    8192 + (i32::from(r & 0x0fff) - 2048)
                } else {
                    8192 + (i32::from((r >> 4) & 0x07ff) - 1024)
                };
                (v as u16 | (r & 0xc000)) as i16
            })
            .collect();
        if blk == 4 {
            c.direct = true;
        }
        if blk == 5 {
            c.direct = false;
            c.swap_iq = false;
        }
        let mut f = Vec::new();
        c.transfer(&bytes_of(&raw), n * 4, &mut f);
        for i in (0..2 * n).step_by(331) {
            out.push(format!("{blk} {i} {}", f[i]));
        }
    }
    out
}

#[test]
fn stock_matches_libfobos() {
    compare(include_str!("testdata/stock_3.txt"), &stock_run("3.0.0"));
    compare(include_str!("testdata/stock_2.txt"), &stock_run("2.0.0"));
}

#[test]
fn agile_matches_libfobos_sdr() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut r = agile::AgileRadio::open(Box::new(LogCtl {
        log: Arc::clone(&log),
        hw: "3.0.0",
    }))
    .unwrap();
    r.set_rate(8e6).unwrap();
    r.set_freq(433.92e6).unwrap();
    r.set_gain(2, 10).unwrap();
    r.set_direct(true).unwrap();
    r.set_direct(false).unwrap();
    r.set_clock(true).unwrap();
    r.close();
    let mut out = log.lock().unwrap().clone();
    let mut c = convert::Conv::new(true);
    let mut rng = Lcg(777);
    let words = 4 * convert::AGILE_PACK / 2;
    for blk in 0..6 {
        let mut raw: Vec<i16> = (0..words)
            .map(|_| ((8192 + (i32::from(rng.next() & 0x0fff) - 2048)) & 0x3fff) as i16)
            .collect();
        let fl: u16 = match blk {
            1 => 0x8000,
            2 => 0x4000,
            3 => 0xC000,
            _ => 0,
        };
        raw[0] = (raw[0] as u16 | fl) as i16;
        raw[1] = (raw[1] as u16 | fl) as i16;
        c.direct = blk == 4;
        let mut f = Vec::new();
        c.transfer(&bytes_of(&raw), words * 2, &mut f);
        for i in (0..words).step_by(331) {
            out.push(format!("{blk} {i} {}", f[i]));
        }
    }
    compare(include_str!("testdata/agile.txt"), &out);
}

// ---- the whole source over a fake radio ----

use crate::usb::fake::ChanStream;
use rusty_air_sdr_core::{Complex32, Source};
use std::sync::mpsc;

/// A stock radio whose stream is a channel; each start makes a new channel
/// (the sender goes to the test through `tx`).
type ReqLog = Arc<Mutex<Vec<String>>>;
type StreamTx = Arc<Mutex<Option<mpsc::Sender<Vec<u8>>>>>;

fn fake_source(args: &str, rate: f64) -> (FobosSource, ReqLog, StreamTx) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let radio = stock::StockRadio::open(Box::new(LogCtl {
        log: Arc::clone(&log),
        hw: "3.0.0",
    }))
    .unwrap();
    let tx = Arc::new(Mutex::new(None));
    let t2 = Arc::clone(&tx);
    let streamer = source::UsbStreamer::new(
        move || {
            let (s, r) = mpsc::channel();
            *t2.lock().unwrap() = Some(s);
            Ok(Box::new(ChanStream(r)) as Box<dyn crate::feed::ByteStream>)
        },
        source::STOCK_TRANSFER,
        false,
    );
    let cfg = Config::from_args(&crate::args::Args::parse(args), rate).unwrap();
    let s = FobosSource::start(
        Box::new(radio),
        Box::new(streamer),
        "Fobos SDR test".into(),
        cfg,
    )
    .unwrap();
    (s, log, tx)
}

/// A transfer of a complex tone at `cycles` per 64 samples, amplitude 4000
/// of 8192.
fn tone_transfer(cycles: f64) -> Vec<u8> {
    let n = source::STOCK_TRANSFER / 4;
    let mut w = Vec::with_capacity(2 * n);
    for k in 0..n {
        let ph = 2.0 * std::f64::consts::PI * cycles * k as f64 / 64.0;
        let (i, q) = (8192.0 + 4000.0 * ph.cos(), 8192.0 + 4000.0 * ph.sin());
        w.push(q as i16);
        w.push(i as i16);
    }
    bytes_of(&w)
}

fn read_some(s: &mut FobosSource, want: usize) -> Vec<Complex32> {
    let mut got = Vec::new();
    let mut buf = vec![Complex32::default(); 65536];
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while got.len() < want && std::time::Instant::now() < until {
        let n = s.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    got
}

#[test]
fn source_streams_and_switches_to_hf() {
    let (mut s, log, tx) = fake_source("gain=40,freq=433920000", 2.4e6);
    assert_eq!(s.sample_rate(), 8e6);
    assert_eq!(s.gain_db(), 41.0); // LNA 33 + VGA 8
    // the stream started: FX3 start and the ADC on
    assert!(log.lock().unwrap().iter().any(|l| l == "out e1 0001 0000"));
    let t = tx.lock().unwrap().clone().unwrap();
    for _ in 0..3 {
        t.send(tone_transfer(4.0)).unwrap();
    }
    let x = read_some(&mut s, 3 * 65536);
    assert_eq!(x.len(), 3 * 65536);
    // amplitude 4000/8192 of full scale, after the DC filter settles
    let tail = &x[x.len() - 4096..];
    let rms = (tail.iter().map(|c| c.norm_sqr()).sum::<f32>() / tail.len() as f32).sqrt();
    assert!((rms - 4000.0 / 8192.0).abs() < 0.05, "rms {rms}");
    // the tone keeps its frequency (its sign follows the band plan's I/Q
    // order, which the comparison with libfobos covers)
    let rot: f32 = tail
        .windows(2)
        .map(|p| (p[1] * p[0].conj()).arg())
        .sum::<f32>()
        / (tail.len() - 1) as f32;
    assert!(
        (rot.abs() - 2.0 * std::f32::consts::PI * 4.0 / 64.0).abs() < 0.01,
        "rotation {rot}"
    );

    // 7 MHz: the HF1 input, the converter at 80 Msps decimated by 10
    log.lock().unwrap().clear();
    assert_eq!(s.set_center_frequency(7.1e6).unwrap(), 7.1e6);
    assert_eq!(s.sample_rate(), 8e6);
    let l = log.lock().unwrap().clone();
    assert_eq!(
        l.first().map(String::as_str),
        Some("out e1 0000 0000"),
        "{l:?}"
    );
    assert!(l.iter().any(|x| x == "out e1 0001 0000"));
    assert!(s.describe().contains("HF1"), "{}", s.describe());
    assert!(s.notes().is_empty(), "{:?}", s.notes());
    // a 7.15 MHz tone on HF1 (the board's second word) comes out at +50 kHz
    let t = tx.lock().unwrap().clone().unwrap();
    let n = source::STOCK_TRANSFER / 4;
    for b in 0..4 {
        let mut w = Vec::with_capacity(2 * n);
        for k in 0..n {
            let ph = 2.0 * std::f64::consts::PI * 7.15e6 * (b * n + k) as f64 / 80e6;
            w.push(8192i16);
            w.push((8192.0 + 4000.0 * ph.cos()) as i16);
        }
        t.send(bytes_of(&w)).unwrap();
    }
    let x = read_some(&mut s, 4 * n / 10 - 1000);
    let tail = &x[x.len() - 4096..];
    let rot: f32 = tail
        .windows(2)
        .map(|p| (p[1] * p[0].conj()).arg())
        .sum::<f32>()
        / (tail.len() - 1) as f32;
    let want = 2.0 * std::f32::consts::PI * 50e3 / 8e6;
    assert!((rot - want).abs() < 0.002, "HF rotation {rot}, want {want}");
    let rms = (tail.iter().map(|c| c.norm_sqr()).sum::<f32>() / tail.len() as f32).sqrt();
    assert!(rms > 0.2 && rms < 0.8, "HF level {rms}");
    // 80 Msps reaches 40 MHz on HF: no note at 30 MHz
    s.set_center_frequency(30e6).unwrap();
    assert!(s.notes().is_empty());
    // back to the RF input
    s.set_center_frequency(145e6).unwrap();
    assert!(s.describe().contains("RF"));
    // gain stages and the gain slider
    s.set_gain_stage("fobos.lna", 16.0).unwrap();
    s.set_gain_stage("fobos.vga", 20.0).unwrap();
    assert_eq!(s.gain_db(), 36.0);
    s.set_gain(Some(95.0)).unwrap();
    assert_eq!(s.gain_db(), 95.0);
    assert!(s.set_gain_stage("fobos.amp", 1.0).is_err());
    drop(s);
    // closed: stream off, the mixer and the clocks off
    let l = log.lock().unwrap().clone();
    assert!(
        l.iter().rev().take(6).any(|x| x == "out e1 0000 0000"),
        "{l:?}"
    );
}

#[test]
fn hf_off_and_unplug() {
    let (mut s, _log, tx) = fake_source("hf=off,gain=20", 2.4e6);
    // below 50 MHz with HF off: the tuner refuses, the source says why
    let e = s.set_center_frequency(7e6).unwrap_err().to_string();
    assert!(e.contains("outside"), "{e}");
    assert!(s.notes()[0].contains("hf=off"));
    // an unplugged radio: the read reports it, no panic
    *tx.lock().unwrap() = None;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut buf = vec![Complex32::default(); 1024];
    let mut err = None;
    while err.is_none() && std::time::Instant::now() < until {
        if let Err(e) = s.read(&mut buf) {
            err = Some(e.to_string());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(err.unwrap().contains("unplugged"));
}

#[test]
fn bad_arguments_are_errors() {
    let a = crate::args::Args::parse("hf=hf3");
    assert!(Config::from_args(&a, 2.4e6).is_err());
    let a = crate::args::Args::parse("firmware=new");
    assert!(Config::from_args(&a, 2.4e6).is_err());
    // no radio here: an error, not a panic, with both drivers
    assert!(crate::open("fobos", "serial=zzzz", 2.4e6).is_err());
    assert!(crate::open("fobos", "serial=zzzz,use=vendor", 2.4e6).is_err());
}

/// `use=vendor` with the real libfobos built on the fake libusb, which
/// streams a tone (testdata/harness/fakeusb.c):
/// `gcc -shared -fPIC -I/usr/include/libusb-1.0 -I<libfobos>/fobos -o
/// <dir>/libfobos.so.0 <libfobos>/fobos/fobos.c fakeusb.c -lm`, then
/// `FAKE_STREAM=1 LD_LIBRARY_PATH=<dir> cargo test -p rusty-air-sdr-sdr
/// vendor_library -- --ignored`.
#[test]
#[ignore = "needs libfobos built on the fake libusb"]
fn vendor_library_through_fake_usb() {
    assert!(vendor::status().is_ok(), "libfobos.so.0 not found");
    assert!(crate::driver_choices("fobos")[1].available);
    let mut s = crate::open("fobos", "use=vendor,gain=30,freq=433920000", 2.4e6).unwrap();
    assert_eq!(s.sample_rate(), 8e6);
    assert!(
        s.describe().contains("RigExpert library"),
        "{}",
        s.describe()
    );
    let mut buf = vec![Complex32::default(); 65536];
    let mut n = 0;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while n < 200_000 && std::time::Instant::now() < until {
        n += s.read(&mut buf).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(n >= 200_000, "{n} samples");
    let rms = (buf[..1000].iter().map(|c| c.norm_sqr()).sum::<f32>() / 1000.0).sqrt();
    assert!((rms - 4000.0 / 8192.0).abs() < 0.08, "rms {rms}");
    // HF and back, then close while streaming: no hang
    s.set_center_frequency(7.1e6).unwrap();
    s.set_center_frequency(145e6).unwrap();
    s.set_gain_stage("fobos.vga", 10.0).unwrap();
    drop(s);
}
