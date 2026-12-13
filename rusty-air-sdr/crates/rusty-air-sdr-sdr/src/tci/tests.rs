// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tests of the TCI client: stream blocks, the audio fallback and loopback servers.

use super::*;
use crate::net::testws;
use std::net::TcpListener;
use std::time::Duration;

fn block(rx: u32, fmt: u32, payload: &[u8]) -> Vec<u8> {
    let mut h = [0u32; 16];
    h[0] = rx;
    h[1] = 96_000;
    h[2] = fmt;
    h[7] = 2;
    let mut m: Vec<u8> = h.iter().flat_map(|w| w.to_le_bytes()).collect();
    m.extend_from_slice(payload);
    m
}

#[test]
fn commands_and_blocks() {
    let c = parse_commands("Device:SunSDR2PRO; protocol:ExpertSDR3,1.9;\r\nready;");
    assert_eq!(c[0], ("device".into(), vec!["SunSDR2PRO".into()]));
    assert_eq!(c[1].1, vec!["ExpertSDR3".to_owned(), "1.9".to_owned()]);
    assert_eq!(c[2], ("ready".into(), vec![]));
    assert_eq!(pick_rate(50e3), 96e3);
    assert_eq!(pick_rate(1e6), 384e3);
    let mut v = Vec::new();
    assert_eq!(
        iq_block(&block(0, 0, &[0, 0x40, 0, 0xc0]), 0, &mut v),
        Some(96_000)
    );
    assert_eq!(v, vec![Complex32::new(0.5, -0.5)]);
    v.clear();
    iq_block(&block(0, 1, &[0, 0, 0x40, 0, 0, 0xc0]), 0, &mut v);
    assert_eq!(v, vec![Complex32::new(0.5, -0.5)]);
    v.clear();
    iq_block(&block(0, 2, &[0, 0, 0, 0x40, 0, 0, 0, 0xc0]), 0, &mut v);
    assert_eq!(v, vec![Complex32::new(0.5, -0.5)]);
    v.clear();
    iq_block(
        &block(
            0,
            3,
            &[f32::NAN.to_le_bytes(), 0.25f32.to_le_bytes()].concat(),
        ),
        0,
        &mut v,
    );
    assert_eq!(v, vec![Complex32::new(0.0, 0.25)]);
    assert_eq!(iq_block(&block(1, 0, &[0; 4]), 0, &mut v), None);
    assert_eq!(iq_block(&[0; 10], 0, &mut v), None);
}

fn audio(rx: u32, ch: u32, samples: &[f32]) -> Vec<u8> {
    let mut h = [0u32; 16];
    h[0] = rx;
    h[1] = 48_000;
    h[2] = 3;
    h[6] = RX_AUDIO_STREAM;
    h[7] = ch;
    let mut m: Vec<u8> = h.iter().flat_map(|w| w.to_le_bytes()).collect();
    for v in samples {
        m.extend_from_slice(&v.to_le_bytes());
    }
    m
}

/// The commands the client sends until (and with) one starting `last`.
fn recv_until(s: &mut std::net::TcpStream, last: &str) -> Vec<String> {
    let mut cmds = Vec::new();
    loop {
        let c = String::from_utf8(testws::recv(s).unwrap().1).unwrap();
        let done = c.starts_with(last);
        cmds.push(c);
        if done {
            return cmds;
        }
    }
}

#[test]
fn audio_blocks_and_analytic_signal() {
    // stereo: the left channel; mono when the block says one channel
    let mut v = Vec::new();
    assert_eq!(
        audio_block(&audio(0, 2, &[0.5, 0.1, -0.5, 0.1]), 0, &mut v),
        Some(48_000)
    );
    assert_eq!(v, vec![0.5, -0.5]);
    v.clear();
    audio_block(&audio(0, 1, &[0.5, 0.1]), 0, &mut v);
    assert_eq!(v, vec![0.5, 0.1]);
    // wfview leaves the channel field unset: stereo
    v.clear();
    audio_block(&audio(0, 0x5a5a, &[0.5, 0.1]), 0, &mut v);
    assert_eq!(v, vec![0.5]);
    assert_eq!(audio_block(&audio(1, 2, &[0.5, 0.1]), 0, &mut v), None);
    assert_eq!(
        iq_block(&audio(0, 2, &[0.5, 0.1]), 0, &mut Vec::new()),
        None
    );
    assert_eq!(audio_block(&block(0, 0, &[0; 4]), 0, &mut v), None);

    // a 1500 Hz tone: +1500 Hz in upper sideband, -1500 Hz in lower
    let tone: Vec<f32> = (0..4800)
        .map(|n| (2.0 * std::f32::consts::PI * 1500.0 * n as f32 / 48_000.0).cos())
        .collect();
    for lower in [false, true] {
        let mut c = AudioIq::new();
        c.lower = lower;
        let mut out = Vec::new();
        c.push(&tone, &mut out);
        let (mut up, mut down) = (Complex32::default(), Complex32::default());
        for (n, x) in out.iter().enumerate().skip(200) {
            let ph = 2.0 * std::f32::consts::PI * 1500.0 * n as f32 / 48_000.0;
            let r = Complex32::new(ph.cos(), ph.sin());
            up += x * r.conj();
            down += x * r;
        }
        let (up, down) = (up.norm(), down.norm());
        if lower {
            assert!(down > 50.0 * up, "lower: {up} {down}");
        } else {
            assert!(up > 50.0 * down, "upper: {up} {down}");
        }
    }
    assert!(lower_sideband("DIGL") && lower_sideband("lsb") && !lower_sideband("digu"));
}

/// wfview: no IQ stream, iq_start is only echoed; receiver audio comes.
#[test]
fn falls_back_to_audio_without_iq() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        testws::accept(&mut s);
        testws::send(&mut s, 1, b"protocol:WFVIEW,1.9;").unwrap();
        testws::send(&mut s, 1, b"device:IC-7300MK2;").unwrap();
        testws::send(&mut s, 1, b"modulation:0,digu").unwrap();
        testws::send(&mut s, 1, b"iq_samplerate:48000;").unwrap();
        testws::send(&mut s, 1, b"ready;").unwrap();
        let mut cmds = recv_until(&mut s, "audio_start");
        testws::send(&mut s, 1, b"iq_start:0;").unwrap();
        // a little over a second of audio
        for _ in 0..13 {
            testws::send(&mut s, 2, &audio(0, 0, &[0.25; 8192])).unwrap();
        }
        cmds.push(String::from_utf8(testws::recv(&mut s).unwrap().1).unwrap());
        for _ in 0..4 {
            testws::send(&mut s, 2, &audio(0, 0, &[0.25; 8192])).unwrap();
        }
        tx.send(cmds).unwrap();
        let last = testws::recv(&mut s)
            .map(|m| String::from_utf8(m.1).unwrap())
            .unwrap_or_default();
        assert_eq!(last, "audio_stop:0;");
    });
    let mut t = TciSource::open(
        &Args::parse(&format!("127.0.0.1:{port},freq=14074000")),
        384e3,
    )
    .unwrap();
    assert!(t.info().audio);
    assert_eq!(t.info().device, "IC-7300MK2");
    assert_eq!(t.sample_rate(), 48e3);
    assert!(t.describe().contains("upper sideband"), "{}", t.describe());
    let cmds = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        cmds,
        vec![
            "iq_samplerate:384000;",
            "dds:0,14074000;",
            "vfo:0,0,14074000;",
            "iq_start:0;",
            "audio_samplerate:48000;",
            "audio_stream_sample_type:float32;",
            "audio_stream_channels:2;",
            "audio_start:0;",
            "iq_stop:0;",
        ]
    );
    let mut buf = [Complex32::default(); 4096];
    let mut got = 0;
    let until = Instant::now() + Duration::from_secs(5);
    while got < 8000 && Instant::now() < until {
        got += t.read(&mut buf).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(got >= 8000, "{got}");
    drop(t);
    server.join().unwrap();
}

/// AetherSDR without IQ: iq_start is answered with iq_stop.
#[test]
fn refused_iq_takes_audio() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        testws::accept(&mut s);
        testws::send(
            &mut s,
            1,
            b"protocol:ExpertSDR3,2.1;device:AetherSDR;ready;",
        )
        .unwrap();
        recv_until(&mut s, "audio_start");
        testws::send(&mut s, 1, b"iq_samplerate:192000;iq_stop:0;").unwrap();
        assert_eq!(
            String::from_utf8(testws::recv(&mut s).unwrap().1).unwrap(),
            "iq_stop:0;"
        );
        testws::send(&mut s, 1, b"modulation:0,lsb;").unwrap();
        for _ in 0..4 {
            testws::send(&mut s, 2, &audio(0, 2, &[0.25; 8192])).unwrap();
        }
        let _ = testws::recv(&mut s);
    });
    let mut t = TciSource::open(
        &Args::parse(&format!("127.0.0.1:{port},freq=7074000")),
        384e3,
    )
    .unwrap();
    assert!(t.info().audio);
    assert_eq!(t.sample_rate(), 48e3);
    let mut buf = [Complex32::default(); 4096];
    let mut got = 0;
    let until = Instant::now() + Duration::from_secs(5);
    while got < 8000 && Instant::now() < until {
        got += t.read(&mut buf).unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(got >= 8000, "{got}");
    assert!(t.describe().contains("lower sideband"), "{}", t.describe());
    drop(t);
    server.join().unwrap();
}

#[test]
fn loopback_tci() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        testws::accept(&mut s);
        testws::send(
            &mut s,
            1,
            b"protocol:ExpertSDR3,1.9;device:SunSDR2DX;vfo_limits:10000,500000000;stop;",
        )
        .unwrap();
        testws::send(&mut s, 1, b"ready;").unwrap();
        let mut cmds = recv_until(&mut s, "audio_start");
        testws::send(&mut s, 1, b"iq_samplerate:96000;").unwrap();
        // the first block settles the stream; the next ones are read
        testws::send(&mut s, 2, &block(0, 0, &[0; 4])).unwrap();
        testws::send(&mut s, 2, &block(0, 0, &[0, 0x40, 0, 0xc0, 0, 0x20, 0, 0])).unwrap();
        for _ in 0..3 {
            cmds.push(String::from_utf8(testws::recv(&mut s).unwrap().1).unwrap());
        }
        tx.send(cmds).unwrap();
        // iq_stop when the client goes
        let last = testws::recv(&mut s)
            .map(|m| String::from_utf8(m.1).unwrap())
            .unwrap_or_default();
        assert_eq!(last, "iq_stop:0;");
    });
    let mut t = TciSource::open(
        &Args::parse(&format!("127.0.0.1:{port},freq=14074000")),
        80e3,
    )
    .unwrap();
    assert_eq!(t.info().device, "SunSDR2DX");
    assert!(!t.info().audio);
    let mut buf = [Complex32::default(); 8];
    let mut got = Vec::new();
    let until = Instant::now() + Duration::from_secs(5);
    while got.len() < 2 && Instant::now() < until {
        let n = t.read(&mut buf).unwrap();
        got.extend_from_slice(&buf[..n]);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        got,
        vec![Complex32::new(0.5, -0.5), Complex32::new(0.25, 0.0)]
    );
    assert_eq!(t.sample_rate(), 96e3);
    t.set_center_frequency(7.074e6).unwrap();
    let cmds = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        cmds,
        vec![
            "iq_samplerate:96000;",
            "dds:0,14074000;",
            "vfo:0,0,14074000;",
            "start;",
            "iq_start:0;",
            "audio_samplerate:48000;",
            "audio_stream_sample_type:float32;",
            "audio_stream_channels:2;",
            "audio_start:0;",
            "audio_stop:0;",
            "dds:0,7074000;",
            "vfo:0,0,7074000;"
        ]
    );
    drop(t);
    server.join().unwrap();
}
