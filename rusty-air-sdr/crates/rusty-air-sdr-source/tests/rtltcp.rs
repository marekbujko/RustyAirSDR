// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! rtl_tcp client against a fake server on 127.0.0.1.

use rusty_air_sdr_core::{Complex32, Error, Source};
use rusty_air_sdr_source::rtltcp::{U8_LUT, cmd};
use rusty_air_sdr_source::{RtlTcpConfig, RtlTcpSource};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Log = Arc<Mutex<Vec<(u8, u32)>>>;

fn greeting() -> Vec<u8> {
    let mut h = b"RTL0".to_vec();
    h.extend(5u32.to_be_bytes());
    h.extend(29u32.to_be_bytes());
    h
}

/// Records the commands the client sends on `s`.
fn record_commands(mut s: TcpStream, log: Log) {
    std::thread::spawn(move || {
        let mut c = [0u8; 5];
        while s.read_exact(&mut c).is_ok() {
            log.lock()
                .unwrap()
                .push((c[0], u32::from_be_bytes([c[1], c[2], c[3], c[4]])));
        }
    });
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn has(log: &Log, c: (u8, u32)) -> bool {
    log.lock().unwrap().contains(&c)
}

/// Reads until `n` samples came (or fails after 10 s).
fn read_n(src: &mut RtlTcpSource, n: usize) -> Vec<Complex32> {
    let mut got = Vec::new();
    let mut buf = vec![Complex32::default(); 4096];
    wait_for("samples", || {
        if let Ok(k) = src.read(&mut buf) {
            got.extend_from_slice(&buf[..k]);
        }
        got.len() >= n
    });
    got
}

#[test]
fn fake_server_stream_commands_and_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let log: Log = Arc::default();
    let (to_server, from_test) = std::sync::mpsc::channel::<&'static str>();

    let server_log = Arc::clone(&log);
    let server = std::thread::spawn(move || {
        // first connection: greeting, an odd number of bytes in two writes (a sample split across reads)
        let (mut s, _) = listener.accept().unwrap();
        record_commands(s.try_clone().unwrap(), Arc::clone(&server_log));
        s.write_all(&greeting()).unwrap();
        let pattern: Vec<u8> = (0..2000u32).map(|i| (i % 256) as u8).collect();
        s.write_all(&pattern[..1001]).unwrap();
        s.flush().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        s.write_all(&pattern[1001..]).unwrap();
        // wait, then drop the connection
        assert_eq!(from_test.recv().unwrap(), "drop");
        s.shutdown(std::net::Shutdown::Both).ok();
        drop(s);
        // second connection: the client comes back by itself
        assert_eq!(from_test.recv().unwrap(), "accept");
        let (mut s, _) = listener.accept().unwrap();
        record_commands(s.try_clone().unwrap(), Arc::clone(&server_log));
        s.write_all(&greeting()).unwrap();
        s.write_all(&[255u8; 400]).unwrap();
        // keep it open until the test ends
        let _ = from_test.recv();
    });

    let cfg = RtlTcpConfig {
        sample_rate: 1_024_000,
        center: 162e6,
        ..RtlTcpConfig::default()
    };
    let mut src = RtlTcpSource::connect_with("127.0.0.1", port, cfg).unwrap();
    assert!(src.is_realtime());
    assert_eq!(src.sample_rate(), 1_024_000.0);
    assert_eq!(src.greeting().unwrap().tuner_name(), "R820T");
    assert!(src.describe().contains("RTL0"));
    assert_eq!(src.controls().bits, 8);

    let got = read_n(&mut src, 1000);
    assert_eq!(got.len(), 1000);
    for (i, s) in got.iter().enumerate() {
        let (a, b) = ((2 * i) % 256, (2 * i + 1) % 256);
        assert_eq!(*s, Complex32::new(U8_LUT[a], U8_LUT[b]), "sample {i}");
    }

    wait_for("initial settings", || {
        has(&log, (cmd::SAMPLE_RATE, 1_024_000)) && has(&log, (cmd::FREQ, 162_000_000))
    });
    assert!(has(&log, (cmd::GAIN_MODE, 0)));
    assert!(has(&log, (cmd::AGC, 0)));

    assert_eq!(src.set_center_frequency(145.8e6).unwrap(), 145.8e6);
    src.set_gain(Some(29.7)).unwrap();
    wait_for("tune and gain", || {
        has(&log, (cmd::FREQ, 145_800_000))
            && has(&log, (cmd::GAIN_MODE, 1))
            && has(&log, (cmd::GAIN, 297))
    });
    assert_eq!(src.set_center_frequency(9e9).unwrap(), f64::from(u32::MAX));
    assert_eq!(src.set_center_frequency(144.39e6).unwrap(), 144.39e6);

    // the server goes away: read reports it, the source stays usable
    log.lock().unwrap().clear();
    to_server.send("drop").unwrap();
    let mut buf = vec![Complex32::default(); 64];
    wait_for("disconnect error", || {
        matches!(src.read(&mut buf), Err(Error::Device(_)))
    });
    assert!(!src.is_connected());
    assert!(src.describe().contains("disconnected"));
    // a control call while down fails (after one retry) but is kept for the reconnect
    assert!(src.set_center_frequency(100e6).is_err());

    to_server.send("accept").unwrap();
    let got = read_n(&mut src, 200);
    assert!(
        got.iter()
            .all(|s| *s == Complex32::new(U8_LUT[255], U8_LUT[255]))
    );
    assert!(src.is_connected());
    // every setting is sent again, with the newest frequency and gain
    wait_for("replayed settings", || {
        has(&log, (cmd::FREQ, 100_000_000))
            && has(&log, (cmd::GAIN, 297))
            && has(&log, (cmd::SAMPLE_RATE, 1_024_000))
    });
    assert_eq!(src.dropped_samples(), 0);

    drop(src);
    to_server.send("end").ok();
    server.join().unwrap();
}

#[test]
fn full_buffer_drops_oldest() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        s.write_all(&greeting()).unwrap();
        // 5000 samples: 0 first, then 255
        s.write_all(&[0u8; 2000]).unwrap();
        s.write_all(&[255u8; 8000]).unwrap();
        std::thread::sleep(Duration::from_millis(500));
    });
    let cfg = RtlTcpConfig {
        buffer_samples: 1000,
        ..RtlTcpConfig::default()
    };
    let mut src = RtlTcpSource::connect_with("127.0.0.1", port, cfg).unwrap();
    wait_for("drops", || src.dropped_samples() >= 4000);
    assert_eq!(src.dropped_samples(), 4000);
    assert_eq!(src.buffered(), 1000);
    let mut buf = vec![Complex32::default(); 5000];
    assert_eq!(src.read(&mut buf).unwrap(), 1000);
    // the newest samples were kept
    assert!(buf[..1000].iter().all(|s| s.re == U8_LUT[255]));
    drop(src);
    server.join().unwrap();
}

#[test]
fn not_rtl_tcp_or_nothing_there() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        s.write_all(b"<!DOCTYPE ht").unwrap();
        std::thread::sleep(Duration::from_millis(200));
    });
    assert!(matches!(
        RtlTcpSource::connect("127.0.0.1", port),
        Err(Error::Device(_))
    ));
    server.join().unwrap();
    // nothing listens on the port now
    assert!(matches!(
        RtlTcpSource::connect("127.0.0.1", port),
        Err(Error::Device(_))
    ));
    assert!(RtlTcpSource::connect("no-such-host.invalid", 1234).is_err());
}

/// A server in real time (240 kS/s, blocks of 5 ms) whose samples are all the number of its frequency. A tune is done
/// `delay` after its command came.
fn numbered_server(delay: Duration) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        s.write_all(&greeting()).unwrap();
        let now = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let (mut c, n2) = (s.try_clone().unwrap(), Arc::clone(&now));
        std::thread::spawn(move || {
            let mut b = [0u8; 5];
            while c.read_exact(&mut b).is_ok() {
                if b[0] == cmd::FREQ {
                    // not a sleep: that of a busy macOS is much longer
                    let t = std::time::Instant::now();
                    while t.elapsed() < delay {
                        std::thread::yield_now();
                    }
                    n2.store(u32::from_be_bytes([b[1], b[2], b[3], b[4]]), std::sync::atomic::Ordering::SeqCst);
                }
            }
        });
        let v = || (now.load(std::sync::atomic::Ordering::SeqCst) / 1000 % 200) as u8;
        while s.write_all(&[v(); 2400]).is_ok() {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    port
}

#[test]
fn the_samples_of_a_tune_have_the_right_frequency() {
    for delay in [0, 15, 30] {
        let port = numbered_server(Duration::from_millis(delay));
        let cfg = RtlTcpConfig { sample_rate: 240_000, center: 100_000_000.0, ..RtlTcpConfig::default() };
        let mut src = RtlTcpSource::connect_with("127.0.0.1", port, cfg).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        // the first samples can be of the time before the first command
        let mut buf = vec![Complex32::default(); 4096];
        while src.read(&mut buf).unwrap() > 0 {}
        // the protocol does not tell when the server is late, and a busy computer makes it late now and then
        let mut late = 0;
        for k in 1..=12u32 {
            std::thread::sleep(Duration::from_millis(30)); // some samples wait in the queue
            wait_for("samples in the queue", || src.buffered() > 0); // also when the server was held up
            let to = 100_000_000.0 + f64::from(k) * 7_000.0;
            assert_eq!(src.start_tune(to).unwrap(), None);
            let (mut old, mut new, mut wrong) = (0, 0, false);
            let mut check = |src: &mut RtlTcpSource, new: bool| {
                let n = src.read(&mut buf).unwrap();
                let want = U8_LUT[((src.center_frequency() / 1000.0) as u32 % 200) as usize];
                let right = buf[..n].iter().all(|s| s.re == want);
                assert!(right || new, "delay {delay}, tune {k}: what waited is of the old frequency");
                wrong |= !right;
                n
            };
            while src.center_frequency() != to {
                old += check(&mut src, false);
                if let Some(r) = src.poll_tune() {
                    assert_eq!(r.unwrap(), to);
                    assert_eq!(src.center_frequency(), to);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            wait_for("new samples", || {
                new += check(&mut src, true);
                new > 2400
            });
            assert!(old > 0, "what waited in the queue is not lost");
            late += u32::from(wrong);
        }
        assert!(late <= 3, "delay {delay}: {late} of 12 tunes gave old samples as new ones");
        assert_eq!(src.start_tune(src.center_frequency()).unwrap(), Some(src.center_frequency()), "nothing to do");
    }
}
