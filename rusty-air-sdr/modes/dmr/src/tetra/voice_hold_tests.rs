// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tests of a talkgroup hold on the TETRA voice path (stand-in codec of `voice_tests`).

use super::voice::*;
use super::voice_tests::{CLEAR, SCR, Set, burst};
use rusty_air_sdr_core::codec::install_local;
use std::sync::Arc;

/// With a talkgroup held, the release of its call (the slot's talkgroup no longer known) is not a switch: the call is
/// not cut, its queued sound plays out, and it ends when its voice stops.
#[test]
fn a_held_talkgroup_call_keeps_its_last_words() {
    let _g = install_local(Arc::new(Set));
    let mut v = Voice::default();
    let b = burst();
    v.want_group = 100;
    v.slot_group = [None, Some(100), None, None];
    let mut events = Vec::new();
    for k in 0..10 {
        events.extend(v.frame(
            2,
            k,
            Slot::Traffic(&b),
            CLEAR,
            SCR,
            f64::from(k as i32) * 0.06,
        ));
    }
    assert_eq!(events, vec![VoiceEvent::Start { tn: 2 }]);
    // the D-RELEASE: the tracker forgets the call's talkgroup; the last speech burst of the block comes after it
    v.slot_group = [None; 4];
    let ev = v.frame(2, 10, Slot::Traffic(&b), CLEAR, SCR, 0.60);
    assert_eq!(ev, None, "the release does not cut the call");
    assert_eq!(v.timeslot(), 2);
    let left: usize = std::iter::from_fn(|| v.take_audio(0.1))
        .map(|a| a.samples.len())
        .sum();
    assert!(
        left >= 11 * 480,
        "all 11 bursts are played, got {left} samples"
    );
    // no more voice: the call ends after the quiet time
    assert!(matches!(
        v.end_of_block(3.0),
        Some(VoiceEvent::End { tn: 2, .. })
    ));
    // a call of another talkgroup on that slot still ends a held group's play at once
    v.slot_group = [None, Some(100), None, None];
    assert_eq!(
        v.frame(2, 20, Slot::Traffic(&b), CLEAR, SCR, 4.0),
        Some(VoiceEvent::Start { tn: 2 })
    );
    v.slot_group = [None, Some(200), None, None];
    assert!(matches!(
        v.frame(2, 21, Slot::Traffic(&b), CLEAR, SCR, 4.06),
        Some(VoiceEvent::End { tn: 2, .. })
    ));
}
