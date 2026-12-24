// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Lists inside pop-ups (egui keeps one pop-up open, so a drop-down in a
//! pop-up closed it).

use super::*;
use egui::accesskit::Role;
use rusty_air_sdr_core::ModeId;

const DESKTOP: egui::Vec2 = vec2(1400.0, 860.0);
const SMALL: egui::Vec2 = vec2(320.0, 568.0);

fn combo<'a>(h: &'a Harness<'static, State>, text: &'a str) -> egui_kittest::Node<'a> {
    h.get_by(move |n| n.role() == Role::ComboBox && n.value().is_some_and(|v| v == text))
}

#[test]
fn the_second_mode_changes_on_the_phone() {
    let name = |id| rusty_air_sdr_modes::registry::name(ModeId(id));
    for size in [PHONE, SMALL] {
        let mut h = harness(new_app(), size);
        h.state_mut().0.s.second.mode = ModeId("am");
        h.run();
        h.get_by_label("Radio").click();
        h.run();
        h.get_by_label("Second mode").scroll_to_me();
        h.run();
        let r = h.get_by_label("Second mode").rect();
        assert!(r.height() >= 44.0 && r.right() <= size.x + 0.5, "{size:?} the button: {r:?}");
        h.get_by_label("Second mode").click();
        h.run();
        combo(&h, name("am")).click();
        h.run();
        // the list is open and the whole pop-up is on the screen, finger sized
        let screen = egui::Rect::from_min_size(Pos2::ZERO, size).expand(0.5);
        // the page under the pop-up has a search box of its own
        let search = |h: &Harness<'static, State>| h.query_all_by_label("Search modes").count();
        let boxes = search(&h);
        let r = h.query_all_by_label("Search modes").find(|n| n.rect().height() >= 44.0).expect("the search box").rect();
        assert!(screen.contains_rect(r) && r.height() >= 44.0, "{size:?} the search box: {r:?}");
        for l in ["Play its sound", "Run", "Off"] {
            let r = h.get_by_label(l).rect();
            assert!(screen.contains_rect(r) && r.height() >= 44.0, "{size:?} {l}: {r:?}");
        }
        let r = combo(&h, name("am")).rect();
        assert!(screen.contains_rect(r) && r.height() >= 44.0, "{size:?} the mode: {r:?}");
        h.query_all_by_label("Search modes").find(|n| n.rect().height() >= 44.0).expect("the search box").click();
        h.run();
        h.query_all_by_label("Search modes").find(|n| n.rect().height() >= 44.0).expect("the search box").type_text("nbfm");
        h.run();
        let r = h.get_by_label(name("nfm")).rect();
        assert!(screen.contains_rect(r) && r.height() >= 44.0, "{size:?} a row: {r:?}");
        h.get_by_label(name("nfm")).click();
        h.run();
        assert_eq!(h.state().0.s.second.mode, ModeId("nfm"));
        h.get_by_label("Play its sound");
        assert_eq!(search(&h), boxes - 1, "a choice closes the list");
    }
}

#[test]
fn the_simtx_antenna_changes_in_the_settings_pop_up() {
    let mut h = harness(new_app(), DESKTOP);
    h.run();
    h.get_by_label("SimTX game").click();
    h.run();
    h.get_by_label("SimTX settings").click();
    h.run();
    assert_eq!(h.query_all_by(|n| n.role() == Role::ComboBox && n.value().is_some_and(|v| v == "Dipole")).count(), 0, "no drop-down in the pop-up");
    h.get_by_label("Long wire").click();
    h.run();
    assert_eq!(h.state().0.s.prefs.simtx.antenna, "LONGWIRE");
    h.get_by_label("Antenna height");
}

#[test]
fn the_simtx_antenna_changes_on_the_phone() {
    for size in [PHONE, SMALL] {
        let mut h = harness(new_app(), size);
        h.run();
        h.get_by_label("More").click();
        h.run();
        h.get_by_label("SimTX game").click();
        h.run();
        h.get_by_label("SimTX settings").click();
        h.run();
        h.get_by_label("Long wire").scroll_to_me();
        h.run();
        let r = h.get_by_label("Long wire").rect();
        assert!(r.right() <= size.x + 0.5 && r.height() >= 44.0, "{r:?}");
        h.get_by_label("Long wire").click();
        h.run();
        assert_eq!(h.state().0.s.prefs.simtx.antenna, "LONGWIRE");
    }
}
