// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Lists inside pop-ups (egui keeps one pop-up open, so a drop-down in a
//! pop-up closed it), and the copy of the sound on a second output.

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
    assert!(h.query_by_label("Long wire").is_none(), "nine values are a list, not buttons");
    combo(&h, "Dipole").click();
    h.run();
    h.get_by_label("Long wire").click();
    h.run();
    assert_eq!(h.state().0.s.prefs.simtx.antenna, "LONGWIRE");
    combo(&h, "Long wire");
    assert!(h.query_by_label("Beverage").is_none(), "a choice closes the list");
    h.get_by_label("Antenna height"); // the pop-up stays
}

/// The list opens with the selected mode in view, also when that is far down.
#[test]
fn the_second_mode_list_opens_at_the_selected_mode() {
    let last = rusty_air_sdr_modes::registry::by_group().last().unwrap().1.last().unwrap().info;
    for size in [DESKTOP, PHONE, SMALL] {
        let mut h = harness(new_app(), size);
        h.state_mut().0.s.second.mode = last.id;
        h.run();
        if size != DESKTOP {
            h.get_by_label("Radio").click();
            h.run();
        }
        h.get_by_label("Second mode").scroll_to_me();
        h.run();
        h.get_by_label("Second mode").click();
        h.run();
        combo(&h, last.name).click();
        h.run();
        let rows: Vec<_> = h.query_all_by_label(last.name).map(|n| n.rect()).collect();
        let play = h.get_by_label("Play its sound").rect();
        let open = combo(&h, last.name).rect();
        assert!(rows.iter().any(|r| r.top() > open.bottom() && r.bottom() < play.top()), "{size:?} {open:?} {rows:?} {play:?}");
    }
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
        combo(&h, "Dipole").scroll_to_me();
        h.run();
        let r = combo(&h, "Dipole").rect();
        assert!(r.right() <= size.x + 0.5 && r.height() >= 44.0, "{r:?}");
        combo(&h, "Dipole").click();
        h.run();
        h.get_by_label("Long wire").scroll_to_me();
        h.run();
        let r = h.get_by_label("Long wire").rect();
        assert!(r.right() <= size.x + 0.5 && r.height() >= 44.0, "{r:?}");
        h.get_by_label("Long wire").click();
        h.run();
        assert_eq!(h.state().0.s.prefs.simtx.antenna, "LONGWIRE");
        combo(&h, "Long wire");
    }
}

const COPY: &str = "Also play a copy on a second output";
const SAME: &str = "This output already plays the sound. Pick another output for the copy.";

/// The saved settings of the copy.
fn copy(h: &Harness<'static, State>) -> serde_json::Value {
    let t = h.state().0.panels.iter().find(|p| p.id() == "audio_output").and_then(|p| p.save()).expect("the copy panel");
    serde_json::from_str(&t).expect("JSON")
}

fn volume(h: &Harness<'static, State>) -> f64 {
    copy(h)["volume"].as_f64().expect("a number")
}

/// It began at once at full volume on the system default, which already played the sound.
#[test]
fn the_copy_begins_at_the_main_volume_and_not_on_the_same_output() {
    let dev = |id: &str, name: &str, default| rusty_air_sdr_engine::OutputDevice { id: id.into(), name: name.into(), host: "WASAPI".into(), default };
    for size in [DESKTOP, PHONE, SMALL] {
        let mut h = harness(new_app(), size);
        crate::widgets::sound_output::set_devices(&h.ctx, vec![dev("wasapi:spk", "Speakers", true), dev("wasapi:vac1", "Line 1", false)]);
        h.state_mut().0.s.volume = 0.3;
        h.run();
        if size != DESKTOP {
            h.get_by_label("Radio").click();
            h.run();
        }
        h.get_by_label(COPY).scroll_to_me();
        h.run();
        h.get_by_label(COPY).click();
        h.run();
        assert!((volume(&h) - 0.3).abs() < 1e-6, "{}", copy(&h));
        let slider = h.get_by(|n| n.role() == Role::Slider && n.label().is_some_and(|l| l == "Copy volume")).rect();
        assert!(slider.right() <= size.x + 0.5, "{slider:?}");
        assert!(h.query_by_label(SAME).is_some(), "both are the system default");
        // the main sound on another output: the copy may play on the default
        h.state_mut().0.s.audio_device = "wasapi:vac1".into();
        h.run();
        assert!(h.query_by_label(SAME).is_none());
        // the default by its own name is the same output
        h.state_mut().0.s.audio_device = "wasapi:spk".into();
        h.run();
        assert!(h.query_by_label(SAME).is_some());
        // a later switch-on keeps the volume of the copy
        h.get_by_label(COPY).click();
        h.run();
        h.state_mut().0.s.volume = 0.9;
        h.run();
        h.get_by_label(COPY).click();
        h.run();
        assert!((volume(&h) - 0.3).abs() < 1e-6, "{}", copy(&h));
    }
}
