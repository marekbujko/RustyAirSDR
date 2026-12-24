// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::signal::{DpmrGen, schedule};
use super::*;
use crate::nxdn::tests::run;
use rusty_air_sdr_core::{Complex32, Decode, RxOutput};

fn f<'a>(d: &'a Decode, k: &str) -> &'a str {
    d.fields
        .iter()
        .find(|x| x.0 == k)
        .map(|x| x.1.as_str())
        .unwrap_or("")
}

fn check(d: &[Decode]) {
    let s: Vec<&str> = d.iter().map(|d| d.summary.as_str()).collect();
    let has = |p: &dyn Fn(&Decode) -> bool| d.iter().any(p);
    assert!(
        has(&|d| f(d, "type") == "call"
            && f(d, "src") == "1001"
            && f(d, "dst") == "200"
            && f(d, "cc") == "7"
            && f(d, "end_seen") == "true"
            && f(d, "voice_frames").parse::<u32>().unwrap_or(0) >= 80),
        "{s:#?}"
    );
    assert!(
        has(&|d| f(d, "type") == "status" && f(d, "status") == "17"),
        "{s:#?}"
    );
    assert!(
        has(&|d| f(d, "type") == "message" && f(d, "text") == "HELLO FROM DPMR PMR446 CHANNEL"),
        "{s:#?}"
    );
    assert!(
        has(&|d| f(d, "type") == "packet"
            && f(d, "text") == "PACKET DATA"
            && f(d, "dst") == "16777215"),
        "{s:#?}"
    );
    assert!(
        has(&|d| f(d, "type") == "call"
            && f(d, "src") == "2001"
            && f(d, "emergency") == "true"
            && f(d, "voice") != "on"
            && f(d, "cc") == "12"),
        "{s:#?}"
    );
}

#[test]
fn clean_and_noisy() {
    for (snr, cfo, ppm) in [(30.0, 0.0, 0.0), (14.0, 500.0, 0.0), (16.0, -300.0, 80.0)] {
        let mut g = DpmrGen::new(ID, schedule(), snr, cfo, ppm);
        let mut r = rx::DpmrRx::new();
        let d = run(&mut g, &mut r, 15.0, 4096);
        check(&d);
        if snr > 20.0 {
            // the repeated header frame of a voice call does not end the call
            let s: Vec<&str> = d.iter().map(|d| d.summary.as_str()).collect();
            assert!(s.iter().all(|s| !s.contains("signal lost")), "{s:#?}");
        }
    }
}

/// The end of a call and the header of the next one are lost, and the frames go on in step: the IDs in the voice frames
/// name another caller.
#[test]
fn another_caller_is_another_call() {
    use crate::call_check::field;
    use super::signal::{RATE, tx_symbols};
    let tx = |own| {
        let mut t = schedule()[0].clone();
        t.own = own;
        t.dur_s = 1.6;
        tx_symbols(&t)
    };
    // two header frames (192 symbols each with the preamble), 20 voice frames of 192, the end frame
    let mut s = tx(1001)[..(2 + 20) * 192].to_vec();
    s.extend_from_slice(&tx(4099)[2 * 192..]);
    let mut m = crate::fsk::FskMod::new(RATE, 20.0, crate::fsk::rc_taps(20.0, 4, 0.2), 350.0, 0.05);
    m.push(&vec![None; 720]);
    m.push(&s.into_iter().map(Some).collect::<Vec<_>>());
    m.push(&vec![None; 2400]);
    let mut iq = vec![Complex32::default(); 48_000 * 4];
    let n = m.read(&mut iq);
    let mut out = RxOutput::default();
    rx::DpmrRx::new().process(&iq[..n], &mut out);
    let got: Vec<_> = out.decodes.iter().map(|d| (field(d, "src"), field(d, "dst"), field(d, "voice"))).collect();
    let want = [("1001", "200", "on"), ("1001", "200", ""), ("4099", "200", "on"), ("4099", "200", "")];
    assert_eq!(got, want, "{:#?}", out.decodes);
}

#[test]
fn block_sizes() {
    let s = |b: usize| {
        let mut g = DpmrGen::new(ID, schedule(), 20.0, 0.0, 0.0);
        let mut r = rx::DpmrRx::new();
        run(&mut g, &mut r, 15.0, b)
            .into_iter()
            .map(|d| d.summary)
            .collect::<Vec<_>>()
    };
    let a = s(4096);
    assert!(a.len() >= 5);
    assert_eq!(a, s(1));
    assert_eq!(a, s(37));
}

#[test]
fn junk() {
    let mut r = receiver();
    let mut out = RxOutput::default();
    r.process(&[], &mut out);
    let mut rng = crate::common::Rng::new(3);
    let x: Vec<Complex32> = (0..200_000)
        .map(|i| {
            if i % 1000 == 0 {
                Complex32::new(f32::NAN, 1.0)
            } else {
                Complex32::new(rng.gauss(), rng.gauss())
            }
        })
        .collect();
    r.process(&x, &mut out);
    assert!(out.decodes.is_empty(), "{:?}", out.decodes);
}
