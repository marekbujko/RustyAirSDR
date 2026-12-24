// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! No contact is lost when another log file is chosen.

use super::*;
use crate::panels::ham::tests::with_cx;

struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("rasdr_log_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("folder");
        Dir(d)
    }
    fn file(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn log(p: &mut LogPanel, call: &str) {
    p.book.add(LogQso { call: call.into(), mode: "CW".into(), freq_hz: 14.01e6, start_utc: 1.7e9, end_utc: 1.7e9, ..Default::default() });
    p.changed();
}

/// Frames until nothing is read or written.
fn settle(p: &mut LogPanel) {
    for _ in 0..500 {
        with_cx(&[], |cx| p.tick(cx));
        if !p.load_job.running() && !p.save_job.running() && (!p.dirty || p.unread) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the log is still busy: {}", p.status);
}

fn calls(p: &LogPanel) -> Vec<&str> {
    p.book.qsos().iter().map(|q| q.call.as_str()).collect()
}

fn has(path: &str, call: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| t.contains(call))
}

#[test]
fn contacts_without_a_file_go_into_the_new_file() {
    let d = Dir::new("new");
    let mut p = LogPanel::new(Hub::default());
    log(&mut p, "K1ABC");
    p.new_file(d.file("a.adi"));
    assert!(p.status.contains("1 QSOs"), "{}", p.status);
    settle(&mut p);
    assert!(calls(&p) == ["K1ABC"] && has(&d.file("a.adi"), "K1ABC"));
    // the next new log is empty, and the first one has its last contact, logged just before
    log(&mut p, "W2XYZ");
    p.new_file(d.file("b.adi"));
    settle(&mut p);
    assert!(calls(&p).is_empty() && has(&d.file("a.adi"), "W2XYZ") && !has(&d.file("b.adi"), "K1ABC"));
}

#[test]
fn contacts_without_a_file_go_into_the_opened_file_once() {
    let d = Dir::new("open");
    let mut p = LogPanel::new(Hub::default());
    log(&mut p, "K1ABC");
    log(&mut p, "W2XYZ");
    std::fs::write(d.file("a.adi"), p.book.export_some(&[0])).expect("file");
    p.open(d.file("a.adi"));
    // logged while the file is read
    log(&mut p, "DL1AA");
    settle(&mut p);
    assert_eq!(calls(&p), ["K1ABC", "W2XYZ", "DL1AA"]);
    assert!(p.status.contains("2 of them"), "{}", p.status);
    assert!(has(&d.file("a.adi"), "W2XYZ") && has(&d.file("a.adi"), "DL1AA"));
    // nothing of one file goes into the next
    std::fs::write(d.file("b.adi"), "").expect("file");
    p.open(d.file("b.adi"));
    settle(&mut p);
    assert!(calls(&p).is_empty());
}

#[test]
fn a_contact_before_the_log_of_the_settings_is_read_does_not_replace_the_log() {
    let d = Dir::new("start");
    let mut first = LogPanel::new(Hub::default());
    log(&mut first, "K1ABC");
    first.new_file(d.file("a.adi"));
    settle(&mut first);
    let mut p = LogPanel::new(Hub::default());
    p.load(&first.save().expect("settings"));
    log(&mut p, "W2XYZ");
    settle(&mut p);
    assert_eq!(calls(&p), ["K1ABC", "W2XYZ"]);
    assert!(has(&d.file("a.adi"), "K1ABC") && has(&d.file("a.adi"), "W2XYZ"));
}

#[test]
fn a_file_that_cannot_be_read_keeps_the_contacts_for_the_next_one() {
    let d = Dir::new("bad");
    let mut p = LogPanel::new(Hub::default());
    std::fs::create_dir_all(d.file("folder.adi")).expect("folder");
    p.open(d.file("folder.adi"));
    log(&mut p, "K1ABC");
    settle(&mut p);
    assert!(p.unread && p.status.contains("Cannot open"), "{}", p.status);
    p.new_file(d.file("a.adi"));
    settle(&mut p);
    assert!(calls(&p) == ["K1ABC"] && has(&d.file("a.adi"), "K1ABC"));
}

/// Android proposes the same name for each new log.
#[test]
fn a_new_log_does_not_replace_a_log() {
    let d = Dir::new("again");
    let mut p = LogPanel::new(Hub::default());
    log(&mut p, "K1ABC");
    p.new_file(d.file("a.adi"));
    settle(&mut p);
    p.new_file(d.file("a.adi"));
    settle(&mut p);
    assert!(calls(&p) == ["K1ABC"] && has(&d.file("a.adi"), "K1ABC") && p.status.contains("open log"), "{}", p.status);
    let other = file::new_name(d.file("a.adi").into());
    assert_eq!(other, PathBuf::from(d.file("a_2.adi")));
    p.new_file(other.to_string_lossy().into_owned());
    settle(&mut p);
    assert!(calls(&p).is_empty() && has(&d.file("a.adi"), "K1ABC"));
}

#[test]
fn a_log_that_cannot_be_written_goes_whole_into_the_new_file() {
    let d = Dir::new("gone");
    let mut p = LogPanel::new(Hub::default());
    log(&mut p, "K1ABC");
    let old = d.file("stick");
    std::fs::create_dir_all(&old).expect("folder");
    p.new_file(format!("{old}/a.adi"));
    settle(&mut p);
    std::fs::remove_dir_all(&old).expect("folder");
    // a file in the place of the folder: the log cannot make the folder again
    std::fs::write(&old, "").expect("file");
    log(&mut p, "W2XYZ");
    p.open(d.file("b.adi"));
    assert!(calls(&p) == ["K1ABC", "W2XYZ"] && p.status.contains("stays open"), "{}", p.status);
    p.load(r#"{"path":"/other.adi"}"#);
    assert!(p.s.path.ends_with("a.adi") && calls(&p).len() == 2, "other settings do not take them either");
    p.new_file(d.file("c.adi"));
    settle(&mut p);
    assert!(calls(&p).len() == 2 && has(&d.file("c.adi"), "K1ABC") && has(&d.file("c.adi"), "W2XYZ"));
}

#[test]
fn the_last_contact_is_written_when_the_app_closes() {
    let d = Dir::new("exit");
    let mut p = LogPanel::new(Hub::default());
    log(&mut p, "K1ABC");
    p.new_file(d.file("a.adi"));
    // one while the first save runs
    p.save_now();
    log(&mut p, "W2XYZ");
    p.exit();
    assert!(has(&d.file("a.adi"), "K1ABC") && has(&d.file("a.adi"), "W2XYZ"));
    // and one while the log is read at the start
    let mut q = LogPanel::new(Hub::default());
    q.open(d.file("a.adi"));
    log(&mut q, "DL1AA");
    q.exit();
    assert!(["K1ABC", "W2XYZ", "DL1AA"].iter().all(|c| has(&d.file("a.adi"), c)));
}
