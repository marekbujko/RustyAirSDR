// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The start and the end decode of each voice call of dPMR, NXDN and P25 Phase 2.

use crate::call_check::{Cut, Pair, field, loud_codecs, pairs};
use crate::dpmr::signal::Kind;
use crate::{dpmr, nxdn, p25p2};
use rusty_air_sdr_core::{Generator, Receiver};

const KEYS: [&str; 2] = ["src", "dst"];

fn play(g: &mut dyn Generator, rx: &mut dyn Receiver, secs: f64, lead: f64) -> Vec<Pair> {
    let _c = loud_codecs();
    pairs(g, rx, secs, lead, KEYS)
}

fn who(p: &[Pair]) -> Vec<(&str, &str)> {
    p.iter()
        .map(|p| (field(&p.start, "src"), field(&p.start, "dst")))
        .collect()
}

fn dpmr_play(txs: Vec<dpmr::signal::Tx>, cut: (f64, f64), secs: f64, lead: f64) -> Vec<Pair> {
    let g = dpmr::signal::DpmrGen::new(dpmr::ID, txs, 25.0, 0.0, 0.0);
    let mut g = Cut::new(g, cut.0, cut.1);
    play(&mut g, &mut dpmr::rx::DpmrRx::new(), secs, lead)
}

#[test]
fn dpmr_calls() {
    let p = dpmr_play(dpmr::signal::schedule(), (0.0, 0.0), 12.0, 0.0);
    // the messages between them are no calls
    assert_eq!(who(&p)[..2], [("1001", "200"), ("2001", "2002")]);
    assert_eq!(field(&p[1].start, "emergency"), "true");
}

#[test]
fn dpmr_lost_and_late() {
    let voice = || {
        let mut t = dpmr::signal::schedule();
        t.retain(|t| t.kind == Kind::Voice);
        t
    };
    // the first call goes away, the input ends in the second
    let p = dpmr_play(voice(), (1.5, 2.6), 4.5, 0.0);
    assert_eq!(who(&p), [("1001", "200"), ("2001", "2002")]);
    // joined late: the two ends come with the voice frames
    let p = dpmr_play(voice(), (0.0, 1.0), 3.0, 0.7);
    assert_eq!(who(&p), [("1001", "200")]);
}

#[test]
fn nxdn_calls() {
    let mut g = nxdn::signal::NxdnGen::new(nxdn::ID, nxdn::signal::schedule(), 25.0, 0.0, 0.0);
    let p = play(&mut g, &mut nxdn::rx::NxdnRx::new(), 12.0, 0.5);
    assert_eq!(who(&p)[0], ("1001", "200"));
    // the input ends in the first call
    let mut g = nxdn::signal::NxdnGen::new(nxdn::ID, nxdn::signal::schedule(), 25.0, 0.0, 0.0);
    let p = play(&mut g, &mut nxdn::rx::NxdnRx::new(), 2.5, 0.5);
    assert_eq!(who(&p), [("1001", "200")]);
}

fn p25p2_play(sc: &p25p2::signal::Scene, cut: (f64, f64), secs: f64) -> Vec<Pair> {
    let g = p25p2::signal::P25p2Gen::new(p25p2::ID, sc, 25.0, 0.0, 0.0);
    let mut g = Cut::new(g, cut.0, cut.1);
    play(&mut g, &mut p25p2::rx::P25p2Rx::new(), secs, 0.0)
}

#[test]
fn p25p2_calls() {
    let sc = p25p2::signal::demo_scene();
    let p = p25p2_play(&sc, (0.0, 0.0), 5.0);
    assert_eq!(who(&p), [("1234567", "1001"), ("7654321", "2002")]);
    for (p, slot, enc) in [(&p[0], "1", "false"), (&p[1], "2", "true")] {
        assert_eq!(field(&p.start, "slot"), slot);
        assert_eq!(field(&p.start, "encrypted"), enc);
        assert_eq!(field(&p.end, "ended_by"), "MAC_END_PTT");
        assert_eq!(field(&p.start, "group"), "true");
    }
}

#[test]
fn p25p2_next_call_lost_and_late() {
    let mut sc = p25p2::signal::demo_scene();
    sc.calls.truncate(1);
    let mut b = sc.calls[0].clone();
    // the next caller of the talkgroup in the superframe after the end
    b.start_sf = sc.calls[0].start_sf + sc.calls[0].n_sf;
    b.src = 42;
    sc.calls.push(b);
    let p = p25p2_play(&sc, (0.0, 0.0), 5.0);
    assert_eq!(who(&p), [("1234567", "1001"), ("42", "1001")]);
    // the end and the start between them are lost for a moment, the input ends in the second call
    let p = p25p2_play(&sc, (2.0, 2.3), 3.4);
    assert_eq!(who(&p)[0], ("1234567", "1001"));
    // joined late; the call goes away
    let p = p25p2_play(&sc, (0.0, 0.8), 2.0);
    assert_eq!(who(&p), [("1234567", "1001")]);
    // to one unit
    sc.calls.truncate(1);
    sc.calls[0].unit_to_unit = true;
    let p = p25p2_play(&sc, (0.0, 0.0), 3.0);
    assert_eq!(who(&p), [("1234567", "1001")]);
}
