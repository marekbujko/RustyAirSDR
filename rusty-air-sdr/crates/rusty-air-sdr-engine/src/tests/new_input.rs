// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! `Command::SetSource` at the same rate: the receivers start again, so
//! nothing made of the old input (half a message, filter history) is joined
//! to the new one.

use super::*;

/// Factories whose receivers are counted when built.
fn counted(builds: &Arc<AtomicUsize>) -> (Factories, Arc<Counts>) {
    let (mut f, counts) = factories(tone_src(0.0), 1, None);
    let b = builds.clone();
    f.make_receiver = Box::new(move |mode| {
        registry::info(mode)?;
        b.fetch_add(1, Ordering::SeqCst);
        Some(Box::new(FakeRx {
            mode,
            per_block: 1,
            freq: 0.0,
            count: 0,
            panic_now: false,
        }) as Box<dyn Receiver>)
    });
    (f, counts)
}

fn file(path: &str) -> SourceKind {
    SourceKind::File {
        path: path.into(),
        rate: None,
        center: None,
        looped: true,
    }
}

#[test]
fn another_input_at_the_same_rate_gets_a_new_receiver() {
    let builds = Arc::new(AtomicUsize::new(0));
    let (f, counts) = counted(&builds);
    let mut c = cfg(ModeId("ais"), 0.0, false);
    c.source = file("a.cu8");
    let e = Engine::spawn_with(c, true, f);
    wait_for(&e, 5.0, |s| s.status.decodes > 3);
    let built = builds.load(Ordering::SeqCst);
    // another file at the same rate, mode and offset: no tuning command between
    let opens = counts.opens.load(Ordering::SeqCst);
    assert!(e.send(Command::SetSource(file("b.cu8"))));
    wait_for(&e, 5.0, |_| counts.opens.load(Ordering::SeqCst) > opens);
    wait_for(&e, 5.0, |s| s.running && s.error.is_none());
    assert_eq!(
        builds.load(Ordering::SeqCst),
        built + 1,
        "one new receiver for the new input"
    );
    // and it decodes from its own start
    wait_for(&e, 5.0, |s| s.status.decodes > 0);
}

#[test]
fn a_retune_keeps_the_receiver() {
    let builds = Arc::new(AtomicUsize::new(0));
    let (f, _) = counted(&builds);
    let e = Engine::spawn_with(cfg(ModeId("ais"), 0.0, false), true, f);
    wait_for(&e, 5.0, |s| s.status.decodes > 0);
    let built = builds.load(Ordering::SeqCst);
    assert!(e.send(Command::SetOffset(1000.0)));
    assert!(e.send(Command::SetCenter(101e6)));
    wait_for(&e, 5.0, |s| s.offset == 1000.0);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(builds.load(Ordering::SeqCst), built);
}

#[test]
fn another_input_at_another_rate_gets_one_new_receiver() {
    let builds = Arc::new(AtomicUsize::new(0));
    let (mut f, counts) = counted(&builds);
    let c2 = counts.clone();
    f.open_source = Box::new(move |k: &SourceKind, _r: &crate::deps::OpenRequest| {
        c2.opens.fetch_add(1, Ordering::SeqCst);
        let mut c = tone_src(0.0);
        if matches!(k, SourceKind::File { path, .. } if path == "b.cu8") {
            c.rate = 2.0 * RATE;
        }
        Ok(Box::new(FakeSource {
            c,
            n: 0,
            center: 100e6,
        }) as Box<dyn Source>)
    });
    let mut c = cfg(ModeId("ais"), 0.0, false);
    c.source = file("a.cu8");
    let e = Engine::spawn_with(c, true, f);
    wait_for(&e, 5.0, |s| s.status.decodes > 3);
    let built = builds.load(Ordering::SeqCst);
    assert!(e.send(Command::SetSource(file("b.cu8"))));
    wait_for(&e, 5.0, |s| {
        s.sample_rate == 2.0 * RATE && s.status.decodes > 0
    });
    assert_eq!(
        builds.load(Ordering::SeqCst),
        built + 1,
        "built once for the new rate"
    );
}
