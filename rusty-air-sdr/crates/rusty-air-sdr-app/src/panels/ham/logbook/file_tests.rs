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

#[test]
fn a_new_log_does_not_replace_a_log() {
    let d = Dir::new("again");
    let mut p = LogPanel::new(Hub::default());
    log(&mut p, "K1ABC");
    p.new_file(d.file("a.adi"));
    settle(&mut p);
    p.new_file(d.file("a.adi"));
    settle(&mut p);
    assert!(calls(&p) == ["K1ABC"] && has(&d.file("a.adi"), "K1ABC") && p.status.contains("another name"), "{}", p.status);
    p.new_file(d.file("a_2.adi"));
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

#[test]
fn a_file_that_is_no_log_is_not_overwritten() {
    let d = Dir::new("csv");
    std::fs::write(d.file("a.csv"), "call,band\nK1ABC,20m\n").expect("file");
    let mut p = LogPanel::new(Hub::default());
    p.open(d.file("a.csv"));
    log(&mut p, "W2XYZ");
    settle(&mut p);
    assert!(p.unread && p.status.contains("not an ADIF log"), "{}", p.status);
    assert!(p.unsaved().is_some_and(|t| t.starts_with("1 QSOs")));
    // nor by "New..." with its name
    p.new_file(d.file("a.csv"));
    settle(&mut p);
    assert!(has(&d.file("a.csv"), "call,band"));
}

#[test]
fn records_that_are_left_out_stay_in_a_copy() {
    let d = Dir::new("parts");
    std::fs::write(d.file("a.adi"), "<EOH><CALL:5>K1ABC<BAND:3>20m<MODE:2>CW<EOR><BAND:3>40m<COMMENT:4>keep<EOR>").expect("file");
    let mut p = LogPanel::new(Hub::default());
    p.open(d.file("a.adi"));
    log(&mut p, "W2XYZ");
    settle(&mut p);
    assert!(p.status.contains("1 records") && p.unsaved().is_none(), "{}", p.status);
    assert!(has(&d.file("a.adi"), "W2XYZ") && has(&d.file("a-original.adi"), "keep"));
}

#[test]
fn a_latin1_log_keeps_its_letters() {
    let d = Dir::new("latin1");
    std::fs::write(d.file("a.adi"), b"<EOH><CALL:5>K1ABC<NAME:4>Jos\xe9<BAND:3>20m<MODE:2>CW<EOR>").expect("file");
    let mut p = LogPanel::new(Hub::default());
    p.open(d.file("a.adi"));
    log(&mut p, "W2XYZ");
    settle(&mut p);
    assert!(has(&d.file("a.adi"), "Jos\u{e9}") && has(&d.file("a.adi"), "W2XYZ"));
}

#[test]
fn another_spelling_of_the_open_log_is_refused() {
    let d = Dir::new("same");
    let mut p = LogPanel::new(Hub::default());
    log(&mut p, "K1ABC");
    assert!(p.unsaved().is_some());
    p.new_file(d.file("a.adi"));
    settle(&mut p);
    std::fs::create_dir_all(d.file("x")).expect("folder");
    p.new_file(d.file("x/../a.adi"));
    settle(&mut p);
    assert!(calls(&p) == ["K1ABC"] && has(&d.file("a.adi"), "K1ABC"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(d.file("a.adi"), d.file("link.adi")).expect("link");
        p.new_file(d.file("link.adi"));
        settle(&mut p);
        assert!(calls(&p) == ["K1ABC"] && has(&d.file("a.adi"), "K1ABC"));
    }
}

#[test]
fn two_windows_on_one_log_keep_all_contacts() {
    let d = Dir::new("two");
    let mut a = LogPanel::new(Hub::default());
    log(&mut a, "K1ABC");
    a.new_file(d.file("a.adi"));
    settle(&mut a);
    let mut b = LogPanel::new(Hub::default());
    b.open(d.file("a.adi"));
    settle(&mut b);
    log(&mut b, "W2XYZ");
    settle(&mut b);
    log(&mut a, "DL1AA");
    settle(&mut a);
    assert!(["K1ABC", "W2XYZ", "DL1AA"].iter().all(|c| has(&d.file("a.adi"), c) && calls(&a).contains(c)));
    assert!(a.status.contains("Another window") && a.book.len() == 3, "{}", a.status);
    log(&mut b, "F5AAA");
    b.exit();
    assert!(["K1ABC", "W2XYZ", "DL1AA", "F5AAA"].iter().all(|c| has(&d.file("a.adi"), c)));
}

#[test]
fn a_contact_deleted_in_one_window_stays_deleted() {
    let d = Dir::new("deleted");
    let (mut a, mut b) = (LogPanel::new(Hub::default()), LogPanel::new(Hub::default()));
    for c in ["K1ABC", "W2XYZ"] {
        log(&mut a, c);
    }
    a.new_file(d.file("a.adi"));
    settle(&mut a);
    b.open(d.file("a.adi"));
    settle(&mut b);
    // the other window has logged since then
    log(&mut b, "DL1AA");
    settle(&mut b);
    let id = a.book.qsos()[0].id;
    a.book.remove(id);
    a.changed();
    settle(&mut a);
    assert_eq!(calls(&a), ["W2XYZ", "DL1AA"]);
    assert!(!has(&d.file("a.adi"), "K1ABC") && has(&d.file("a.adi"), "DL1AA"));
    log(&mut b, "F5AAA");
    settle(&mut b);
    assert_eq!(calls(&b), ["W2XYZ", "DL1AA", "F5AAA"]);
    assert!(!has(&d.file("a.adi"), "K1ABC"));
}

#[test]
fn two_windows_make_the_missing_log_together() {
    let d = Dir::new("missing");
    let (mut a, mut b) = (LogPanel::new(Hub::default()), LogPanel::new(Hub::default()));
    for p in [&mut a, &mut b] {
        p.open(d.file("a.adi"));
        settle(p);
    }
    log(&mut a, "K1ABC");
    settle(&mut a);
    log(&mut b, "W2XYZ");
    settle(&mut b);
    assert!(has(&d.file("a.adi"), "K1ABC") && has(&d.file("a.adi"), "W2XYZ"));
}

#[test]
fn a_damaged_part_and_one_copy_of_it() {
    let d = Dir::new("damaged");
    // a record without a call, and a last one without its end
    let text = "<EOH><BAND:3>40m<EOR><CALL:5>K1ABC<BAND:3>20m<MODE:2>CW";
    std::fs::write(d.file("a.adi"), text).expect("file");
    for _ in 0..2 {
        let mut p = LogPanel::new(Hub::default());
        p.open(d.file("a.adi"));
        settle(&mut p);
        assert!(p.status.contains("2 records"), "{}", p.status);
    }
    assert!(has(&d.file("a-original.adi"), "40m") && !std::path::Path::new(&d.file("a-original-2.adi")).exists());
}

#[test]
fn a_file_that_another_program_spoils_gets_all_contacts_again() {
    let d = Dir::new("spoiled");
    let mut p = LogPanel::new(Hub::default());
    let all = ["K1ABC", "W2XYZ", "DL1AA", "F5AAA"];
    for c in all {
        log(&mut p, c);
    }
    p.new_file(d.file("a.adi"));
    settle(&mut p);
    let text = std::fs::read_to_string(d.file("a.adi")).expect("log");
    let second = text.find("W2XYZ").expect("the second contact");
    let first = text[..second].to_ascii_uppercase().rfind("<EOR>").expect("its end") + 5;
    // emptied, cut in a record, cut behind a record, and the new log of another window
    for (n, left) in ["", &text[..second + 12], &text[..first], "<EOH><CALL:5>G0AAA<BAND:3>40m<MODE:2>CW<QSO_DATE:8>20260101<TIME_ON:6>120000<EOR>"].into_iter().enumerate() {
        std::fs::write(d.file("a.adi"), left).expect("file");
        let new = format!("N{n}NEW");
        log(&mut p, &new);
        settle(&mut p);
        assert!(all.iter().chain([&new.as_str()]).all(|c| calls(&p).iter().filter(|x| *x == c).count() == 1 && has(&d.file("a.adi"), c)), "{n}: {:?}", calls(&p));
        assert!(p.status.contains("in it again"), "{n}: {}", p.status);
    }
    assert!(calls(&p).contains(&"G0AAA"));
}

#[test]
fn a_contact_of_another_program_with_text_behind_it_is_kept() {
    let d = Dir::new("behind");
    let mut p = LogPanel::new(Hub::default());
    log(&mut p, "K1ABC");
    p.new_file(d.file("a.adi"));
    settle(&mut p);
    let text = std::fs::read_to_string(d.file("a.adi")).expect("log");
    std::fs::write(d.file("a.adi"), text + "<call:4>OT1H <band:3>40m <mode:3>SSB <qso_date:8>20260202 <time_on:6>101010 <eor>\n// end of log\n").expect("file");
    log(&mut p, "W2XYZ");
    settle(&mut p);
    assert!(["K1ABC", "W2XYZ", "OT1H"].iter().all(|c| has(&d.file("a.adi"), c)), "{:?}", calls(&p));
}

/// The run in which the log moved can end before the user opens this page.
#[test]
fn the_page_says_that_the_log_moved_when_it_is_open_at_last() {
    let d = Dir::new("moved");
    let mut p = LogPanel::new(Hub::default());
    p.open(d.file("a.adi"));
    p.s.moved = d.file("a.adi");
    settle(&mut p);
    let draw = |p: &mut LogPanel| {
        let mut out = egui::Context::default().run_ui(egui::RawInput::default(), |ui| with_cx(&[], |cx| p.ui(ui, cx)));
        out.textures_delta.clear();
    };
    // the next start
    let mut next = LogPanel::new(Hub::default());
    next.load(&p.save().expect("settings"));
    assert_eq!(next.s.moved, d.file("a.adi"));
    draw(&mut next);
    assert!(next.say_moved == d.file("a.adi") && next.s.moved.is_empty());
    // and not at the start after it
    let mut last = LogPanel::new(Hub::default());
    last.load(&next.save().expect("settings"));
    draw(&mut last);
    assert!(last.say_moved.is_empty());
}
