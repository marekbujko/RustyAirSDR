// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A tune of the HF+ while the samples go on (retune.rs).

use super::tests::{fake, start};
use rusty_air_sdr_core::{Complex32, Source};

/// Q before I, 16 bits: a block of one value.
fn flat_block(i: i16, samples: usize) -> Vec<u8> {
    [0i16, i].into_iter().cycle().take(2 * samples).flat_map(i16::to_le_bytes).collect()
}

#[test]
fn a_tune_beside_the_samples_keeps_the_old_centre_for_the_old_ones() {
    use std::time::{Duration, Instant};
    let (f, tx) = fake();
    let mut s = start(f, "freq=14M,rate=768k");
    let block = super::transfer_bytes(768_000) / 4;
    let wait = |s: &super::AirspyHfSource, n: usize| {
        let t = Instant::now();
        while s.reader.feed.queue.len() < n {
            assert!(t.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    tx.send(flat_block(1000, block)).unwrap();
    tx.send(flat_block(1000, block)).unwrap();
    wait(&s, 2 * block);
    assert!(matches!(s.start_tune(15e6), Ok(None)));
    assert_eq!(s.center_frequency(), 14e6);
    let mut buf = vec![Complex32::default(); 3 * block];
    // all at once: only what is of the old centre (a slow computer may have thrown it away)
    if s.poll_tune().is_none() {
        let n = s.read(&mut buf).unwrap();
        assert!(n == 0 || n == 2 * block, "{n}");
        assert_eq!(s.center_frequency(), 14e6);
    }
    // the block with the change in it, and one with another DC
    tx.send(flat_block(1000, block)).unwrap();
    let t = Instant::now();
    while s.tune.is_some() {
        assert!(t.elapsed() < Duration::from_secs(20));
        assert_eq!(s.read(&mut buf).unwrap(), 0);
        if let Some(r) = s.poll_tune() {
            assert_eq!(r.unwrap(), 15e6);
        }
    }
    assert_eq!(s.center_frequency(), 15e6);
    tx.send(flat_block(9000, block)).unwrap();
    wait(&s, block);
    assert_eq!(s.read(&mut buf).unwrap(), block);
    let most = buf[..block].iter().map(|v| v.norm()).fold(0.0, f32::max);
    assert!(most < 1e-3, "the DC of the new frequency is gone at once: {most}");
}
