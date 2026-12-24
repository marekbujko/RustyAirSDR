// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Controls that cannot act now are off and say why (UI audit, second
//! round): the zoom while there is no spectrum, the rig before it answers.

use super::*;
use eframe::App as _;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

type State = (RustyAirSdrApp, eframe::Frame);

fn harness(size: egui::Vec2) -> Harness<'static, State> {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx);
    let app = RustyAirSdrApp::new(&cc, Options { no_engine: true, ..Options::default() });
    Harness::builder().with_size(size).with_max_steps(60).with_accessibility_check(false).build_ui_state(
        |ui, (app, frame): &mut State| app.ui(ui, frame),
        (app, eframe::Frame::_new_kittest()),
    )
}

fn off(h: &Harness<'static, State>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn the_phone_zoom_is_off_without_a_spectrum_and_on_with_one() {
    let mut h = harness(egui::vec2(390.0, 800.0));
    h.run_steps(4);
    assert!(off(&h, "+") && off(&h, "\u{2212}"));
    // a spectrum: zoom in, then out
    Arc::make_mut(&mut h.state_mut().0.snap).spectrum = vec![-90.0; 8192];
    h.run_steps(2);
    assert!(!off(&h, "+") && off(&h, "\u{2212}"));
    h.get_by_label("+").click();
    h.run_steps(2);
    assert_eq!(h.state().0.s.zoom, 2.0);
    assert!(!off(&h, "\u{2212}"));
}

#[test]
fn the_zoom_slider_is_off_without_a_spectrum() {
    let mut h = harness(egui::vec2(1600.0, 1000.0));
    h.run_steps(4);
    let zoom = |h: &Harness<'static, State>| {
        h.root().children_recursive().find(|n| n.accesskit_node().role() == egui::accesskit::Role::Slider && n.accesskit_node().label().is_some_and(|l| l.starts_with("Zoom x"))).map(|n| n.accesskit_node().is_disabled())
    };
    assert_eq!(zoom(&h), Some(true));
    Arc::make_mut(&mut h.state_mut().0.snap).spectrum = vec![-90.0; 8192];
    h.run_steps(2);
    assert_eq!(zoom(&h), Some(false));
}

#[test]
fn the_rig_takes_no_command_before_it_answers() {
    let mut h = harness(egui::vec2(1600.0, 1000.0));
    h.state_mut().0.open_panel("sdr_rig");
    h.run_steps(3);
    h.get_by_label("Connect").click();
    h.run_steps(3);
    let tune = h.get_by_label_contains("Tune the rig to");
    assert!(tune.accesskit_node().is_disabled());
    assert!(off(&h, "USB"));
}

/// All text on the screen, also what is painted.
fn painted(h: &Harness<'static, State>, text: &str) -> bool {
    fn has(s: &egui::Shape, text: &str) -> bool {
        match s {
            egui::Shape::Text(t) => t.galley.text() == text,
            egui::Shape::Vec(v) => v.iter().any(|s| has(s, text)),
            _ => false,
        }
    }
    h.output().shapes.iter().any(|s| has(&s.shape, text))
}

/// The values of the last run are marked as old, on a desktop screen and on a phone.
#[test]
fn what_stays_after_stop_says_that_it_is_old() {
    use crate::widgets::phone_bar::PhoneTab;
    use crate::widgets::empty::OLD_VALUES;
    for size in [egui::vec2(1600.0, 1000.0), egui::vec2(390.0, 800.0)] {
        let mut h = harness(size);
        let phone = size.x < 600.0;
        {
            let app = &mut h.state_mut().0;
            let mode = app.s.mode;
            let s = Arc::make_mut(&mut app.snap);
            (s.mode, s.spectrum, s.running) = (Some(mode), vec![-90.0; 8192], true);
            (s.receiver_status.locked, s.receiver_status.text) = (true, "stereo".into());
            let table = rusty_air_sdr_core::TableOut { key: "rds".into(), title: "RDS".into(), columns: vec!["PS".into()], rows: vec![vec!["ONAIR".into()]] };
            s.tables = Arc::new(vec![Arc::new(table)]);
            app.tab = Tab::Tables;
        }
        let show = |h: &mut Harness<'static, State>, t: PhoneTab| {
            if phone {
                h.state_mut().0.show_phone_tab(t);
            }
            h.run_steps(4);
        };
        show(&mut h, PhoneTab::Results);
        assert!(h.query_by_label("ONAIR").is_some() && h.query_by_label_contains(OLD_VALUES).is_none());
        Arc::make_mut(&mut h.state_mut().0.snap).running = false;
        h.run_steps(2);
        assert!(h.query_by_label("ONAIR").is_some() && h.query_by_label_contains(OLD_VALUES).is_some());
        // the state of the receiver was "stereo"
        h.state_mut().0.tab = Tab::Reception;
        h.run_steps(2);
        assert!(h.query_by_label("stereo").is_none());
        show(&mut h, PhoneTab::Spectrum);
        assert!(painted(&h, "The last picture before Stop"));
        Arc::make_mut(&mut h.state_mut().0.snap).running = true;
        h.run_steps(2);
        assert!(!painted(&h, "The last picture before Stop"));
        // the radio is unplugged, and the engine tries it again
        Arc::make_mut(&mut h.state_mut().0.snap).failed = true;
        h.run_steps(2);
        assert!(painted(&h, "The last picture before the error") && painted(&h, "Error. The radio is tried again…"));
    }
}

/// The spectrum is empty for a moment at a start: that must not undo the zoom of the user.
#[test]
fn a_new_start_keeps_the_zoom() {
    let mut h = harness(egui::vec2(1600.0, 1000.0));
    let picture = |h: &mut Harness<'static, State>, bins: usize| {
        let s = Arc::make_mut(&mut h.state_mut().0.snap);
        (s.spectrum, s.spectrum_seq) = (vec![-90.0; bins], 7);
        h.run_steps(2);
    };
    picture(&mut h, 8192);
    let app = &mut h.state_mut().0;
    (app.s.zoom, app.view_pan) = (4.0, 0.1);
    h.run_steps(2);
    let view = |h: &Harness<'static, State>| (h.state().0.s.zoom, h.state().0.view_pan);
    let before = view(&h);
    assert_eq!(before.0, 4.0);
    picture(&mut h, 0);
    picture(&mut h, 8192);
    assert_eq!(view(&h), before);
}

/// A profile changes the mode while the engine is stopped: the count of the mode before is not the count of the new one.
#[test]
fn the_decodes_of_another_mode_are_not_counted() {
    let mut h = harness(egui::vec2(1600.0, 1000.0));
    let app = &mut h.state_mut().0;
    app.s.mode = rusty_air_sdr_core::ModeId("dmr");
    app.decode_count = (app.s.mode, 2);
    assert_eq!(app.decodes_shown(), Some(2));
    app.s.mode = rusty_air_sdr_core::ModeId("ais");
    assert_eq!(app.decodes_shown(), Some(0));
}

/// A phone on its side with the bars of Android: the note about old values takes no row from the table.
#[test]
fn the_note_leaves_the_rows_on_a_phone_on_its_side() {
    let mut h = harness(egui::vec2(800.0, 330.0));
    {
        let app = &mut h.state_mut().0;
        let mode = app.s.mode;
        let s = Arc::make_mut(&mut app.snap);
        s.mode = Some(mode);
        let rows = (0..5).map(|k| vec![format!("ROW{k}")]).collect();
        let table = rusty_air_sdr_core::TableOut { key: "rds".into(), title: "RDS".into(), columns: vec!["PS".into()], rows };
        s.tables = Arc::new(vec![Arc::new(table)]);
        app.tab = Tab::Tables;
        app.show_phone_tab(crate::widgets::phone_bar::PhoneTab::Results);
    }
    h.run_steps(6);
    assert!(h.query_by_label("From before").is_some());
    let top_of_tabs = h.get_by_label("Modes").rect().top();
    assert!(h.get_by_label("ROW1").rect().bottom() < top_of_tabs, "two rows are in sight");
}
