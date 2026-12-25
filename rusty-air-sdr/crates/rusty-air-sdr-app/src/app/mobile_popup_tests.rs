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
        // the list is open and the whole pop-up is on the screen, finger sized; on the small phone the list has the
        // place of the rest
        let screen = egui::Rect::from_min_size(Pos2::ZERO, size).expand(0.5);
        // the page under the pop-up has a search box of its own
        let search = |h: &Harness<'static, State>| h.query_all_by_label("Search modes").count();
        let boxes = search(&h);
        let r = h.query_all_by_label("Search modes").find(|n| n.rect().height() >= 44.0).expect("the search box").rect();
        assert!(screen.contains_rect(r) && r.height() >= 44.0, "{size:?} the search box: {r:?}");
        assert_eq!(h.query_by_label("Play its sound").is_some(), size == PHONE);
        for l in ["Play its sound", "Run", "Off"].into_iter().filter(|_| size == PHONE) {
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

/// [`harness`] in a window whose sides the system bars of Android cover: the panels of `android::inset_panels` and the
/// safe area that egui gets from them.
fn barred(app: RustyAirSdrApp, size: egui::Vec2, bars: egui::epaint::MarginF32) -> Harness<'static, State> {
    let mut h = Harness::builder().with_size(size).with_max_steps(60).with_accessibility_check(false).build_ui_state(
        |ui, (app, frame): &mut State| {
            let b = ui.input(|i| i.safe_area_insets()).0;
            egui::Panel::top("bar-top").exact_size(b.top).show_separator_line(false).show(ui, |_| {});
            egui::Panel::bottom("bar-bottom").exact_size(b.bottom).show_separator_line(false).show(ui, |_| {});
            egui::Panel::right("bar-right").exact_size(b.right).resizable(false).show_separator_line(false).show(ui, |_| {});
            app.ui(ui, frame);
        },
        (app, eframe::Frame::_new_kittest()),
    );
    h.input_mut().safe_area_insets = Some(egui::SafeAreaInsets(bars));
    h.run();
    h
}

const fn bars(right: f32, top: f32, bottom: f32) -> egui::epaint::MarginF32 {
    egui::epaint::MarginF32 { left: 0.0, right, top, bottom }
}

/// The phone upright, a small one, and on its side with the buttons below and beside the page.
const BARRED: [(egui::Vec2, egui::epaint::MarginF32); 4] = [
    (PHONE, bars(0.0, 28.0, 48.0)),
    (SMALL, bars(0.0, 28.0, 48.0)),
    (vec2(800.0, 390.0), bars(0.0, 28.0, 24.0)),
    (vec2(800.0, 390.0), bars(48.0, 28.0, 0.0)),
];

fn second_mode_of(h: &mut Harness<'static, State>, mode: &'static str) {
    h.state_mut().0.s.second.mode = ModeId(mode);
    h.state_mut().0.show_phone_tab(PhoneTab::Radio);
    h.run();
    h.get_by_label("Second mode").scroll_to_me();
    h.run();
    h.get_by_label("Second mode").click();
    h.run();
}

/// The pop-up went under the buttons of Android, and on its side it was higher than the screen, with two rows.
#[test]
fn the_second_mode_pop_up_stays_between_the_system_bars() {
    let name = |id| rusty_air_sdr_modes::registry::name(ModeId(id));
    for (size, bar) in BARRED {
        let mut h = barred(new_app(), size, bar);
        second_mode_of(&mut h, "am");
        let free = (egui::Rect::from_min_size(Pos2::ZERO, size) - bar).expand(0.5);
        let popup = |h: &Harness<'static, State>| {
            h.ctx.memory(|m| m.areas().top_layer_id(egui::Order::Foreground).and_then(|l| m.area_rect(l.id))).expect("the pop-up is open")
        };
        let r = popup(&h);
        assert!(free.contains_rect(r), "{size:?} closed: {r:?}");
        for l in ["Play its sound", "Run"] {
            h.get_by_label(l).scroll_to_me();
            h.run();
            let r = h.get_by_label(l).rect();
            assert!(free.contains_rect(r) && r.height() >= 44.0, "{size:?} {l}: {r:?}");
        }
        combo(&h, name("am")).scroll_to_me();
        h.run();
        combo(&h, name("am")).click();
        h.run();
        let r = popup(&h);
        assert!(free.contains_rect(r), "{size:?} open: {r:?}");
        let list = h.query_all_by_label("Search modes").map(|n| n.rect()).find(|r| r.height() >= 44.0).expect("the search box");
        assert!(free.contains_rect(list), "{size:?} the search box: {list:?}");
        let rows = rusty_air_sdr_modes::registry::all().iter().filter(|d| {
            h.query_all_by_label(d.info.name).map(|n| n.rect()).any(|q| r.contains_rect(q) && q.top() > list.bottom() && q.height() >= 44.0)
        });
        assert!(rows.count() >= 3, "{size:?}: a usable number of rows");
        // a tap at the right end of a row picks it
        h.query_all_by_label("Search modes").find(|n| n.rect().height() >= 44.0).expect("the search box").click();
        h.run();
        // the screen keyboard takes a part of the page: the text field stays the active one
        if size.y > size.x {
            h.input_mut().safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { bottom: 0.4 * size.y, ..bar }));
            h.run();
            let r = popup(&h);
            assert!(r.bottom() <= 0.6 * size.y + 0.5, "{size:?} over the keyboard: {r:?}");
        }
        h.event(Event::Text("nbfm".to_owned()));
        h.run();
        let r = h.get_by_label(name("nfm")).rect();
        assert!(r.width() > 200.0 && r.bottom() <= popup(&h).bottom(), "{size:?} the whole row: {r:?}");
        tap(&mut h, pos2(r.right() - 6.0, r.center().y));
        assert_eq!(h.state().0.s.second.mode, ModeId("nfm"), "{size:?}");
        h.input_mut().safe_area_insets = Some(egui::SafeAreaInsets(bar));
        h.run();
        h.get_by_label("Run").scroll_to_me();
        h.run();
        assert!(free.contains_rect(h.get_by_label("Run").rect()), "{size:?} the rest is back");
    }
}

fn tap(h: &mut Harness<'static, State>, pos: Pos2) {
    for pressed in [true, false] {
        h.event(Event::PointerMoved(pos));
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() });
    }
    h.run();
}

/// Only the name of a mode or an antenna took the click, not the rest of its row.
#[test]
fn a_whole_row_of_a_list_takes_the_click() {
    let mut h = harness(new_app(), DESKTOP);
    h.run();
    h.get_by_label("SimTX game").click();
    h.run();
    h.get_by_label("SimTX settings").click();
    h.run();
    combo(&h, "Dipole").click();
    h.run();
    let r = h.get_by_label("Long wire").rect();
    let x = h.get_by_label("Antenna height").rect().left() + 200.0;
    tap(&mut h, pos2(x, r.center().y));
    assert_eq!(h.state().0.s.prefs.simtx.antenna, "LONGWIRE");

    let mut h = harness(new_app(), DESKTOP);
    second_mode_of(&mut h, "am");
    combo(&h, rusty_air_sdr_modes::registry::name(ModeId("am"))).click();
    h.run();
    h.event(Event::Text("nbfm".to_owned()));
    h.run();
    let name = rusty_air_sdr_modes::registry::name(ModeId("nfm"));
    let r = h.query_all_by_label(name).map(|n| n.rect()).max_by(|a, b| a.width().total_cmp(&b.width())).expect("the row");
    let x = h.get_by_label("Play its sound").rect().left() + 280.0;
    tap(&mut h, pos2(x, r.center().y));
    assert_eq!(h.state().0.s.second.mode, ModeId("nfm"));
}

fn back(h: &mut Harness<'static, State>) {
    h.event(Event::Key { key: egui::Key::BrowserBack, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() });
    h.run();
}

/// The "Settings for" list of Audio cleanup had the same two faults: only the name of a row took the tap, and Back
/// closed the whole pop-up.
#[test]
fn the_audio_cleanup_list_takes_the_whole_row_and_closes_first() {
    let mut h = harness(new_app(), PHONE);
    h.state_mut().0.s.mode = ModeId("dmr");
    h.run();
    h.get_by_label("Audio cleanup").click();
    h.run();
    let row = |h: &Harness<'static, State>| h.query_by_label("Generic").map(|n| n.rect());
    combo(&h, "Automatic (Digital voice)").click();
    h.run();
    let r = row(&h).expect("the list is open");
    assert!(r.width() > 200.0 && r.height() >= 44.0, "{r:?}");
    back(&mut h);
    assert!(row(&h).is_none(), "the list is closed");
    combo(&h, "Automatic (Digital voice)").click(); // the pop-up is not
    h.run();
    // Escape closed the list and the pop-up at once
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(row(&h).is_none(), "the list is closed");
    combo(&h, "Automatic (Digital voice)").click();
    h.run();
    let r = row(&h).expect("the list is open");
    tap(&mut h, pos2(r.right() - 24.0, r.center().y)); // beside the scroll bar
    assert_eq!(h.state().0.s.cleanup.profile_for("dmr"), (rusty_air_sdr_engine::AudioProfile::Generic, false));
    // the pop-up opens with the list closed
    combo(&h, "Generic").click();
    h.run();
    back(&mut h);
    back(&mut h);
    assert!(h.query_by_label("Advanced").is_none(), "then the pop-up");
    h.get_by_label("Audio cleanup").click();
    h.run();
    combo(&h, "Generic");
}

/// The keyboard stays on the Mode button while the list takes the place of the rest of the pop-up.
#[test]
fn the_mode_button_of_the_pop_up_keeps_the_focus() {
    let name = rusty_air_sdr_modes::registry::name(ModeId("am"));
    let mut h = harness(new_app(), SMALL);
    second_mode_of(&mut h, "am");
    combo(&h, name).focus();
    h.run();
    for open in [true, false] {
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(h.query_by_label("Play its sound").is_none(), open);
        assert!(combo(&h, name).is_focused(), "the list is open: {open}");
    }
}

/// Back closed the whole pop-up while its list was open.
#[test]
fn back_closes_the_list_before_the_pop_up() {
    let mut h = harness(new_app(), PHONE);
    second_mode_of(&mut h, "am");
    combo(&h, rusty_air_sdr_modes::registry::name(ModeId("am"))).click();
    h.run();
    let boxes = |h: &Harness<'static, State>| h.query_all_by_label("Search modes").count();
    let open = boxes(&h);
    back(&mut h);
    assert_eq!(boxes(&h), open - 1, "the list is closed");
    h.get_by_label("Play its sound");
    back(&mut h);
    assert!(h.query_by_label("Play its sound").is_none(), "then the pop-up");
    assert_eq!(h.state().0.mobile.tab, PhoneTab::Radio);
    back(&mut h);
    assert_eq!(h.state().0.mobile.tab, PhoneTab::Spectrum);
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
        let play = h.query_by_label("Play its sound").map_or(size.y, |n| n.rect().top());
        let open = combo(&h, last.name).rect();
        assert!(rows.iter().any(|r| r.top() > open.bottom() && r.bottom() < play), "{size:?} {open:?} {rows:?} {play:?}");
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

/// The picker named the chosen output while the sound played on another one.
#[test]
fn an_output_that_is_away_is_told_under_its_picker() {
    let dev = |id: &str, name: &str, default| rusty_air_sdr_engine::OutputDevice { id: id.into(), name: name.into(), host: "WASAPI".into(), default };
    let away = crate::widgets::sound_output::AWAY_TEXT;
    let list = |h: &Harness<'static, State>, there: bool| {
        let all = [dev("wasapi:spk", "Speakers", true), dev("wasapi:usb", "USB headset", false)];
        crate::widgets::sound_output::set_devices(&h.ctx, all[..if there { 2 } else { 1 }].to_vec());
    };
    for size in [DESKTOP, PHONE, SMALL] {
        let mut h = harness(new_app(), size);
        list(&h, true);
        h.state_mut().0.s.audio_device = "wasapi:usb".into();
        h.run();
        if size != DESKTOP {
            h.get_by_label("Radio").click();
            h.run();
        }
        assert!(h.query_by_label(away).is_none());
        // the engine says it before the list is read again
        crate::widgets::sound_output::set_away(&h.ctx, true);
        h.run();
        let r = h.get_by_label(away).rect();
        assert!(r.left() >= 0.0 && r.right() <= size.x, "{r:?}");
        crate::widgets::sound_output::set_away(&h.ctx, false);
        h.run();
        assert!(h.query_by_label(away).is_none(), "it is back");
        // the receiver is stopped, and the output is not in the list
        list(&h, false);
        h.run();
        assert!(h.query_by_label(away).is_some());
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
