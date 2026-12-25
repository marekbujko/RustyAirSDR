// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Lines at the top and the bottom of the phone: damaged settings (`crate::save_note`), and notes about recordings.

use super::*;
use crate::receivers::Receivers;
use crate::settings_file::SettingsFile;

#[test]
fn the_phone_says_that_the_settings_were_damaged() {
    let mut store = SettingsFile::default();
    store.note = Some("The saved settings were damaged. The settings from the last good start are used.".into());
    let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
    let mut rx = Receivers::new(&cc, Options { no_engine: true, store: Some(store), ..Options::default() });
    let mut frame = eframe::Frame::_new_kittest();
    let mut h = Harness::builder().with_size(PHONE).with_max_steps(60).with_accessibility_check(false).build_ui(move |ui| rx.ui(ui, &mut frame));
    h.run();
    let line = h.get_by_label_contains("settings were damaged").rect();
    assert!(line.right() <= PHONE.x && line.top() < 60.0, "{line:?}");
    // the lessons of a first start can have a Close button too
    let close = h.get_all_by_label("Close").min_by(|a, b| a.rect().top().total_cmp(&b.rect().top())).unwrap();
    assert!(close.rect().height() >= 44.0, "{:?}", close.rect());
    close.click();
    h.run();
    assert!(h.query_by_label_contains("settings were damaged").is_none());
}

#[test]
fn the_move_of_old_recordings_is_shown_while_it_runs() {
    let mut h = harness(new_app(), PHONE);
    h.run();
    crate::filedlg::set_moving(Some("Moving the recordings to Download: 3 files done…".into()));
    h.step();
    let r = h.get_by_label_contains("3 files done").rect();
    assert!(r.left() >= 0.0 && r.right() <= PHONE.x, "{r:?}");
    crate::filedlg::set_moving(None);
    h.step();
    assert!(h.query_by_label_contains("3 files done").is_none());
}

#[test]
fn a_gap_in_a_recording_is_told_in_the_width_of_the_phone() {
    let mut h = harness(new_app(), PHONE);
    h.run();
    crate::filedlg::set_notice(crate::panels::audio::pause_text(49.4));
    h.step();
    h.step(); // the bar has the height of the note from the second frame on
    let r = h.get_by_label_contains("paused for 49 s").rect();
    assert!(r.left() >= 0.0 && r.right() <= PHONE.x, "{r:?}");
    let ok = h.get_by_label("OK").rect();
    assert!(ok.right() <= PHONE.x && ok.bottom() <= PHONE.y && ok.height() >= 44.0, "{ok:?}");
    assert!(ok.top() > 600.0 && r.right() <= ok.left(), "beside the text, and the note is not higher than it: {r:?} {ok:?}");
}
