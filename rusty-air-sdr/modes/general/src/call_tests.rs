// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The start and the end decode of each voice call of M17, D-STAR and Yaesu Fusion.

use crate::call_check::{Cut, Pair, field, loud_codecs, pairs};
use crate::{dstar, fusion, m17};
use rusty_air_sdr_core::Generator;

fn who(p: &[Pair], keys: [&str; 2]) -> Vec<(String, String)> {
    let at = |p: &Pair, k: &str| field(&p.start, k).to_owned();
    p.iter().map(|p| (at(p, keys[0]), at(p, keys[1]))).collect()
}

fn same(p: &[Pair], keys: [&str; 2], want: &[(&str, &str)]) {
    let got = who(p, keys);
    let got: Vec<_> = got.iter().map(|w| (w.0.as_str(), w.1.as_str())).collect();
    assert_eq!(got, want);
}

const M17: [&str; 2] = ["src", "dst"];

fn m17_pairs(g: &mut dyn Generator, secs: f64, lead: f64) -> Vec<Pair> {
    pairs(g, &mut m17::rx::M17Rx::new(), secs, lead, M17)
}

fn m17_gen(txs: Vec<m17::signal::GenTx>) -> m17::signal::M17Gen {
    m17::signal::M17Gen::new(txs, Some(25.0), 1)
}

#[test]
fn m17_calls() {
    let p = m17_pairs(&mut m17_gen(m17::signal::test_schedule()), 11.0, 0.0);
    // the packet between them is no call
    same(
        &p,
        M17,
        &[("N0CALL", "@ALL"), ("N0CALL/P", "ECHO"), ("N0CALL", "@ALL")],
    );
    for (p, enc) in p.iter().zip(["no", "no", "yes"]) {
        assert_eq!(field(&p.start, "encrypted"), enc);
        assert_eq!(field(&p.end, "encrypted"), enc);
    }
    assert_eq!(field(&p[1].start, "can"), "3");
}

#[test]
fn m17_lost_late_and_cut_off() {
    let one = || {
        let mut t = m17::signal::test_schedule();
        t.truncate(1);
        t[0].gap_s = 0.0;
        m17_gen(t)
    };
    // the call goes away and the next comes; the input ends in it
    let p = m17_pairs(&mut Cut::new(one(), 2.0, 3.3), 5.0, 0.0);
    assert_eq!(p.len(), 2);
    // joined late: the link setup comes with the voice frames
    let p = m17_pairs(&mut Cut::new(one(), 0.0, 1.0), 3.0, 0.6);
    same(&p, M17, &[("N0CALL", "@ALL")]);
    // data only: no voice call
    let mut t = m17::signal::test_schedule();
    t.truncate(1);
    t[0].data_type = 1;
    let mut rx = m17::rx::M17Rx::new();
    let d = crate::common::test_util::run(&mut m17_gen(t), &mut rx, 48e3, 3.8, 0.0, 0.0, 4096, 1).0;
    assert_eq!(d.len(), 1, "{d:?}");
}

const DSTAR: [&str; 2] = ["my", "ur"];

fn dstar_pairs(g: &mut dyn Generator, secs: f64, lead: f64) -> Vec<Pair> {
    let _c = loud_codecs();
    pairs(g, &mut dstar::rx::DstarRx::new(), secs, lead, DSTAR)
}

fn dstar_gen(txs: Vec<dstar::signal::GenTx>) -> dstar::signal::DstarGen {
    dstar::signal::DstarGen::new(txs, Some(25.0), 1)
}

#[test]
fn dstar_calls() {
    let p = dstar_pairs(&mut dstar_gen(dstar::signal::test_schedule()), 9.0, 0.0);
    same(&p, DSTAR, &[("N0CALL", "CQCQCQ"), ("LY1TST", "CQCQCQ")]);
}

#[test]
fn dstar_lost_late_and_no_end() {
    let two = |end_pattern| {
        let mut t = dstar::signal::test_schedule();
        for x in &mut t {
            x.gap_s = 0.0;
            x.end_pattern = end_pattern;
        }
        dstar_gen(t)
    };
    // one after the other
    let p = dstar_pairs(&mut two(true), 7.2, 0.0);
    same(&p, DSTAR, &[("N0CALL", "CQCQCQ"), ("LY1TST", "CQCQCQ")]);
    // no end pattern: the next header comes while the receiver still reads frames, so the caller comes from the slow data
    let p = dstar_pairs(&mut two(false), 7.2, 0.0);
    same(&p, DSTAR, &[("N0CALL", "CQCQCQ"), ("?", "?")]);
    assert_eq!(field(&p[1].end, "my"), "LY1TST");
    // joined late, with no header in the slow data: a call of an unknown caller
    let p = dstar_pairs(&mut Cut::new(two(true), 0.0, 0.8), 3.0, 0.0);
    same(&p, DSTAR, &[("?", "?")]);
    // the header sent again in the slow data: the end names the caller
    let mut t = dstar::signal::test_schedule();
    t.remove(0);
    let p = dstar_pairs(&mut Cut::new(dstar_gen(t), 0.0, 0.8), 4.0, 0.0);
    same(&p, DSTAR, &[("?", "?")]);
    assert_eq!(field(&p[0].end, "my"), "LY1TST");
}

const FUSION: [&str; 2] = ["src", "dest"];

fn fusion_pairs(g: &mut dyn Generator, secs: f64, lead: f64) -> Vec<Pair> {
    let _c = loud_codecs();
    pairs(g, &mut fusion::rx::FusionRx::new(), secs, lead, FUSION)
}

fn fusion_gen(txs: Vec<fusion::signal::GenParams>) -> fusion::signal::FusionGen {
    fusion::signal::FusionGen::new(txs, Some(25.0), 1)
}

#[test]
fn fusion_calls() {
    let p = fusion_pairs(&mut fusion_gen(fusion::signal::test_schedule()), 7.2, 0.0);
    same(
        &p,
        FUSION,
        &[("LY1TST", "CQCQCQ"), ("N0CALL", "ALL"), ("N0CALL", "CQCQCQ")],
    );
    // a header, 24 frames and a terminator of 0.1 s
    let s: f64 = field(&p[0].end, "duration_s").parse().unwrap();
    assert!((s - 2.6).abs() < 0.06, "{s}");
}

#[test]
fn fusion_lost_late_and_data() {
    let only = |k: usize| {
        let mut t = fusion::signal::test_schedule();
        t = vec![t.swap_remove(k)];
        t[0].gap_s = 0.0;
        t
    };
    // the end is lost, the next one comes at once; the input ends in it
    let p = fusion_pairs(&mut Cut::new(fusion_gen(only(0)), 2.5, 2.8), 5.0, 0.0);
    assert_eq!(p.len(), 2);
    // joined late: the names come with the voice (V/D mode 1 and 2)
    let p = fusion_pairs(&mut Cut::new(fusion_gen(only(0)), 0.0, 1.0), 2.9, 0.85);
    same(&p, FUSION, &[("LY1TST", "CQCQCQ")]);
    let p = fusion_pairs(&mut Cut::new(fusion_gen(only(1)), 0.0, 0.7), 2.1, 0.85);
    same(&p, FUSION, &[("N0CALL", "ALL")]);
    // voice FR has the names only at its two ends
    let mut t = only(2);
    t[0].comm_frames = 20;
    let p = fusion_pairs(&mut Cut::new(fusion_gen(t), 0.0, 0.8), 2.5, 0.85);
    same(&p, FUSION, &[("", "")]);
    assert_eq!(field(&p[0].end, "src"), "N0CALL");
    // data FR: no voice call
    let mut t = only(0);
    t[0].dt = 1;
    assert!(fusion_pairs(&mut fusion_gen(t), 3.0, 0.0).is_empty());
}
