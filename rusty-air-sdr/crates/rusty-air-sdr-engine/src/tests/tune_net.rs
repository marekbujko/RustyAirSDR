// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A drag with an rtl_tcp server: its samples are late, and do not say their frequency.

use super::tune::{HOME, WAIT};
use super::*;
use rusty_air_sdr_source::rtltcp::cmd;
use rusty_air_sdr_source::{RtlTcpConfig, RtlTcpSource};
use std::io::{Read, Write};
use std::sync::atomic::AtomicU32;

const FS: f64 = 240_000.0;
const ON_AIR: Hz = 100.03e6;

/// A server in real time with a carrier at `ON_AIR`. A tune is done `delay` after its command came.
fn server(delay: Duration) -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        // else the small blocks of this slow server wait 40 ms for the answer to the one before
        s.set_nodelay(true).unwrap();
        s.write_all(b"RTL0\0\0\0\x05\0\0\0\x1d").unwrap();
        let tuned = Arc::new(AtomicU32::new(HOME as u32));
        let (mut c, t2) = (s.try_clone().unwrap(), tuned.clone());
        std::thread::spawn(move || {
            let mut b = [0u8; 5];
            while c.read_exact(&mut b).is_ok() {
                if b[0] == cmd::FREQ {
                    // not a sleep: that of a busy macOS is longer by more than the source has to spare
                    let t = Instant::now();
                    while t.elapsed() < delay {
                        std::thread::yield_now();
                    }
                    t2.store(u32::from_be_bytes([b[1], b[2], b[3], b[4]]), Ordering::SeqCst);
                }
            }
        });
        let (t0, mut sent, mut phase) = (Instant::now(), 0u64, 0.0f64);
        loop {
            let step = std::f64::consts::TAU * (ON_AIR - f64::from(tuned.load(Ordering::SeqCst))) / FS;
            let n = (t0.elapsed().as_secs_f64() * FS) as u64 - sent;
            let mut out = Vec::with_capacity(2 * n as usize);
            for _ in 0..n {
                phase = (phase + step) % std::f64::consts::TAU;
                out.extend([phase.cos(), phase.sin()].map(|v| (127.4 + 60.0 * v).round() as u8));
            }
            if s.write_all(&out).is_err() {
                return;
            }
            sent += n;
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    port
}

#[test]
fn a_carrier_of_a_network_radio_is_straight_during_a_drag() {
    for delay in [0, 15, 30] {
        let port = server(Duration::from_millis(delay));
        let mut f = factories(tone_src(0.0), 0, None).0;
        f.open_source = Box::new(move |_, _| {
            let cfg = RtlTcpConfig { sample_rate: FS as u32, center: HOME, ..RtlTcpConfig::default() };
            Ok(Box::new(RtlTcpSource::connect_with("127.0.0.1", port, cfg)?) as Box<dyn Source>)
        });
        let mut c = cfg(ModeId("nfm"), 60e3, false);
        c.source = SourceKind::RtlTcp { host: "127.0.0.1".into(), port };
        c.spectrum_fps = 30.0;
        let e = Engine::spawn_with(c, true, f);
        // the server also takes its time for each of the commands of the start
        let mut seq = wait_for(&e, WAIT, |s| s.spectrum_seq > 15).spectrum_seq;
        // a computer that is busy for longer than the source waits shows some rows wrong; without the wait it is most of them
        let (mut rows, mut wrong) = (0, Vec::new());
        let (first, t0, mut k) = (seq, Instant::now(), 0);
        while rows < 20 {
            assert!(t0.elapsed().as_secs_f64() < WAIT, "delay {delay}: {} rows", seq - first);
            k = k % 40 + 1;
            let d = 500.0 * f64::from(k);
            e.send(Command::SetTuning { center: HOME + d, offset: 60e3 - d });
            std::thread::sleep(Duration::from_millis(16));
            let s = e.snapshot();
            if s.spectrum_seq != seq {
                seq = s.spectrum_seq;
                rows += 1;
                let n = s.spectrum.len();
                let i = (0..n).max_by(|&a, &b| s.spectrum[a].total_cmp(&s.spectrum[b])).unwrap();
                let at = s.picture().center + (i as f64 - (n / 2) as f64) * FS / n as f64;
                // no second one beside it: a frame has the samples of one centre
                let far = |j: usize| j.abs_diff(i) > n / 100;
                let next = (0..n).filter(|j| far(*j)).map(|j| s.spectrum[j]).fold(f32::MIN, f32::max);
                if (at - ON_AIR).abs() >= 400.0 || next >= s.spectrum[i] - 20.0 {
                    wrong.push((at, next - s.spectrum[i]));
                }
            }
        }
        assert!(wrong.len() * 4 <= rows, "delay {delay}: {} of {rows} rows are wrong: {wrong:?}", wrong.len());
        println!("delay {delay}: {:.1} rows/s", (seq - first) as f64 / t0.elapsed().as_secs_f64());
    }
}
