// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What the snapshot still has of a run that ended.

use super::*;

/// Every open but the first takes a while, as that of a radio does. `fails`: the first one does not succeed.
fn slow_open(fails: bool) -> Engine {
    let (mut f, counts) = factories(tone_src(10_000.0), 1, None);
    let open = f.open_source;
    f.open_source = Box::new(move |k: &SourceKind, r: &crate::deps::OpenRequest| {
        let first = counts.opens.load(Ordering::SeqCst) == 0;
        if !first {
            std::thread::sleep(Duration::from_millis(300));
        }
        let s = open(k, r);
        if first && fails { Err(rusty_air_sdr_core::Error::Unsupported("busy".into())) } else { s }
    });
    Engine::spawn_with(cfg(ModeId("ais"), 0.0, false), true, f)
}

fn stopped() -> Engine {
    let e = slow_open(false);
    wait_for(&e, 5.0, |s| s.running && !s.spectrum.is_empty() && s.status.decodes > 0);
    assert!(e.send(Command::Stop));
    wait_idle(&e);
    e
}

#[test]
fn the_picture_stays_after_stop_and_goes_at_the_next_start() {
    let e = stopped();
    let s = wait_for(&e, 5.0, |s| !s.running);
    assert!(!s.spectrum.is_empty());
    // the channel moves inside the picture
    assert!(e.send(Command::SetOffset(1000.0)));
    assert!(!wait_for(&e, 5.0, |s| s.offset == 1000.0).spectrum.is_empty());
    assert!(e.send(Command::Start));
    let s = wait_for(&e, 5.0, |s| s.starting);
    assert!(s.spectrum.is_empty() && !s.receiver_status.locked && s.tables.is_empty(), "{s:?}");
    wait_for(&e, 5.0, |s| s.running && !s.spectrum.is_empty() && s.receiver_status.locked);
}

#[test]
fn a_picture_does_not_get_the_frequencies_of_another_band() {
    let e = stopped();
    let center = e.snapshot().center;
    assert!(e.send(Command::SetCenter(center)));
    assert!(e.send(Command::SetOffset(1000.0)));
    assert!(!wait_for(&e, 5.0, |s| s.offset == 1000.0).spectrum.is_empty(), "the same band");
    assert!(e.send(Command::SetCenter(center + 5e6)));
    assert!(wait_for(&e, 5.0, |s| s.center == center + 5e6).spectrum.is_empty());
}

#[test]
fn a_new_try_after_a_failure_is_a_start() {
    let e = slow_open(true);
    wait_for(&e, 5.0, |s| s.failed && !s.running);
    assert!(e.send(Command::Start));
    let s = wait_for(&e, 5.0, |s| s.starting);
    assert!(!s.failed && s.error.is_none(), "{s:?}");
    wait_for(&e, 5.0, |s| s.running && !s.starting);
}

#[test]
fn another_input_shows_nothing_of_the_one_before() {
    let e = slow_open(false);
    wait_for(&e, 5.0, |s| s.running && !s.spectrum.is_empty() && s.receiver_status.locked);
    assert!(e.send(Command::SetSource(SourceKind::TestSignal(ModeId("adsb")))));
    let s = wait_for(&e, 5.0, |s| s.starting);
    assert!(s.spectrum.is_empty() && s.tables.is_empty() && !s.receiver_status.locked, "{s:?}");
}
