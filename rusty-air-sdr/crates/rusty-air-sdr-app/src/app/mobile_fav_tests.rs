// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The favourite modes: the stars in the lists of modes, and the starred modes at the top of them.

use super::*;
use crate::widgets::fav_modes::{is_favourite, set_favourite};
use egui::accesskit::Role;
use rusty_air_sdr_core::ModeId;

const DESKTOP: egui::Vec2 = vec2(1400.0, 860.0);
const NFM: ModeId = ModeId("nfm");
/// In the same group as NFM, which is open with it.
const DMR: ModeId = ModeId("dmr");

fn name(id: ModeId) -> &'static str {
    rusty_air_sdr_modes::registry::name(id)
}

fn star(id: ModeId) -> String {
    format!("Favourite: {}", name(id))
}

/// The buttons that begin with `label`, the upper first (not the mode button of the top bar). A row of the mode tree
/// is the name and then the blurb.
fn rows(h: &Harness<'static, State>, label: &str) -> Vec<egui::Rect> {
    let all = h.query_all_by(|n| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with(label)));
    let mut v: Vec<_> = all.map(|n| n.rect()).filter(|r| r.top() > 100.0).collect();
    v.sort_by(|a, b| a.top().total_cmp(&b.top()));
    v
}

fn click(h: &mut Harness<'static, State>, at: Pos2) {
    h.hover_at(at);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() });
    }
    h.run();
}

#[test]
fn a_starred_mode_is_at_the_top_of_the_modes_tab_and_a_tap_picks_it() {
    let mut h = harness(new_app(), PHONE);
    h.state_mut().0.s.mode = DMR;
    h.run();
    h.get_by_label("Modes").click();
    h.run();
    h.get_by_label_contains("Press the star");
    h.get_by_label(&star(NFM)).scroll_to_me();
    h.run();
    let r = rows(&h, &star(NFM))[0];
    assert!(r.height() >= 44.0 && r.width() >= 44.0, "{r:?}");
    let row = rows(&h, name(NFM))[0];
    assert!(row.height() >= 44.0 && row.left() >= r.right() && row.right() <= PHONE.x, "{row:?}");
    click(&mut h, r.center());
    // it stars and does nothing else
    assert!(is_favourite(&h.ctx, NFM));
    assert!(h.state().0.s.mode == DMR && h.state().0.mobile.tab == PhoneTab::Modes);
    h.get_by_label("Favourites  1").scroll_to_me();
    h.run();
    let both = rows(&h, name(NFM));
    assert_eq!(both.len(), 2);
    click(&mut h, both[0].center());
    assert!(h.state().0.s.mode == NFM && h.state().0.mobile.tab == PhoneTab::Spectrum);
}

/// The star of the row under the pointer moved up or down with the first click: a second one hit another mode.
#[test]
fn a_second_click_on_a_star_takes_it_back() {
    for size in [PHONE, DESKTOP] {
        let mut h = harness(new_app(), size);
        // enough above and below to scroll
        for m in ["am", "usb", "lsb", "fm", "dmr", "tetra", "adsb", "pocsag"] {
            set_favourite(&h.ctx, ModeId(m), true);
        }
        h.state_mut().0.s.mode = NFM;
        h.run();
        h.get_by_label("Modes").click();
        h.run();
        h.get_all_by_label(&star(NFM)).last().unwrap().scroll_to_me();
        h.run();
        let at = h.get_all_by_label(&star(NFM)).last().unwrap().rect();
        click(&mut h, at.center());
        assert!(is_favourite(&h.ctx, NFM), "{size:?}");
        let now = *rows(&h, &star(NFM)).last().unwrap();
        assert!((now.top() - at.top()).abs() < 1.0, "{size:?} {at:?} {now:?}");
        click(&mut h, at.center());
        assert!(!is_favourite(&h.ctx, NFM), "{size:?}");
        let now = *rows(&h, &star(NFM)).last().unwrap();
        assert!((now.top() - at.top()).abs() < 1.0, "{size:?} {at:?} {now:?}");
    }
}

#[test]
fn a_second_click_on_a_star_in_the_second_mode_list_takes_it_back() {
    for size in [PHONE, DESKTOP] {
        let mut h = harness(new_app(), size);
        h.state_mut().0.s.second.mode = NFM;
        h.run();
        if size == PHONE {
            h.get_by_label("Radio").click();
            h.run();
        }
        h.get_by_label("Second mode").scroll_to_me();
        h.run();
        h.get_by_label("Second mode").click();
        h.run();
        h.get_by(|n| n.role() == Role::ComboBox && n.value().is_some_and(|v| v == name(NFM))).click();
        h.run();
        // the list opened at the selected mode
        let play = h.get_by_label("Play its sound").rect();
        // the tree of the left panel is beside the pop-up
        let left = if size == PHONE { 0.0 } else { 100.0 };
        let inside = |h: &Harness<'static, State>| rows(h, &star(NFM)).into_iter().filter(|r| r.left() > left && r.bottom() < play.top()).max_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
        let at = inside(&h);
        for on in [true, false] {
            click(&mut h, at.center());
            assert_eq!(is_favourite(&h.ctx, NFM), on, "{size:?}");
            assert_eq!(crate::widgets::fav_modes::favourites(&h.ctx).len(), usize::from(on), "{size:?}");
            let now = inside(&h);
            assert!((now.top() - at.top()).abs() < 1.0, "{size:?} {at:?} {now:?}");
        }
    }
}

#[test]
fn a_search_lists_a_favourite_once() {
    let mut h = harness(new_app(), PHONE);
    set_favourite(&h.ctx, NFM, true);
    h.state_mut().0.mode_search = "nbfm".into();
    h.run();
    h.get_by_label("Modes").click();
    h.run();
    assert_eq!(rows(&h, name(NFM)).len(), 1);
    assert!(h.query_by_label_contains("Favourites").is_none());
}

/// The list of the second mode opens at the selected mode, but the favourites are what the user wants to reach.
#[test]
fn the_second_mode_list_opens_at_the_favourites() {
    let last = rusty_air_sdr_modes::registry::by_group().last().unwrap().1.last().unwrap().info;
    for size in [PHONE, DESKTOP] {
        let mut h = harness(new_app(), size);
        set_favourite(&h.ctx, NFM, true);
        h.state_mut().0.s.second.mode = last.id;
        h.run();
        if size == PHONE {
            h.get_by_label("Radio").click();
            h.run();
        }
        h.get_by_label("Second mode").scroll_to_me();
        h.run();
        h.get_by_label("Second mode").click();
        h.run();
        h.get_by(|n| n.role() == Role::ComboBox && n.value().is_some_and(|v| v == last.name)).click();
        h.run();
        let title = h.get_by_label("FAVOURITES").rect();
        let play = h.get_by_label("Play its sound").rect();
        assert!(title.bottom() < play.top(), "{size:?} {title:?} {play:?}");
        let row = rows(&h, name(NFM)).into_iter().find(|r| r.top() >= title.bottom() - 1.0 && r.bottom() < play.top()).expect("the favourite");
        if size == PHONE {
            assert!(row.height() >= 44.0, "{row:?}");
        }
        // the whole row takes the click, not only the name
        click(&mut h, row.right_center() - vec2(20.0, 0.0));
        assert_eq!(h.state().0.s.second.mode, NFM, "{size:?}");
    }
}

/// Two presses at one place in the favourites removed two modes: the next row moved up under the pointer.
#[test]
fn a_second_click_in_the_favourites_takes_the_removal_back() {
    let mut h = harness(new_app(), PHONE);
    for m in ["dmr", "nfm", "am"] {
        set_favourite(&h.ctx, ModeId(m), true);
    }
    h.run();
    h.get_by_label("Modes").click();
    h.run();
    let at = rows(&h, &star(NFM))[0].center();
    click(&mut h, at);
    assert!(!is_favourite(&h.ctx, NFM) && is_favourite(&h.ctx, ModeId("am")));
    h.get_by_label("Favourites  2");
    click(&mut h, at);
    h.get_by_label("Favourites  3");
    // the row stays while the pointer goes to another row, and is gone when the page opens again
    click(&mut h, at);
    let below = |h: &Harness<'static, State>| rows(h, &star(ModeId("am")))[0];
    let was = below(&h);
    h.hover_at(pos2(200.0, 700.0));
    h.run();
    assert_eq!(below(&h), was);
    for tab in ["Spectrum", "Modes"] {
        h.get_by_label(tab).click();
        h.run();
    }
    let am = below(&h);
    assert!(am.contains(at), "{am:?} {at:?}");
}

/// At the top of the list nothing can scroll to make up for a row that goes: the second press hit another mode.
#[test]
fn a_favourite_removed_in_its_group_at_the_top_of_the_list_moves_no_row() {
    let drm = ModeId("drm");
    for size in [PHONE, DESKTOP] {
        let mut h = harness(new_app(), size);
        h.state_mut().0.s.mode = drm;
        // the only favourite, in a group near the top
        set_favourite(&h.ctx, drm, true);
        h.run();
        h.get_by_label("Modes").click();
        h.run();
        let group = |h: &Harness<'static, State>| h.get_all_by_label_contains("Broadcast Radio  ").last().unwrap().rect().top();
        let at = *rows(&h, &star(drm)).last().unwrap();
        let was = group(&h);
        for on in [false, true, false] {
            click(&mut h, at.center());
            let favs = crate::widgets::fav_modes::favourites(&h.ctx);
            assert_eq!(favs.iter().map(|d| d.info.id).collect::<Vec<_>>(), if on { vec![drm] } else { vec![] }, "{size:?}");
            assert_eq!(group(&h), was, "{size:?}");
        }
    }
}

/// The page kept its place far down, where the user had left it.
#[test]
fn the_modes_tab_opens_at_the_favourites() {
    let mut h = harness(new_app(), PHONE);
    set_favourite(&h.ctx, NFM, true);
    h.state_mut().0.s.mode = NFM;
    h.run();
    h.get_by_label("Modes").click();
    h.run();
    let last = rusty_air_sdr_modes::registry::by_group().last().unwrap().0;
    h.get_by_label_contains(&format!("{last}  ")).scroll_to_me();
    h.run();
    assert!(h.get_by_label("Favourites  1").rect().bottom() < 60.0);
    h.get_by_label("Spectrum").click();
    h.run();
    // the mode changed elsewhere, to a favourite: its row at the top shows it
    h.state_mut().0.s.mode = DMR;
    set_favourite(&h.ctx, DMR, true);
    h.run();
    h.get_by_label("Modes").click();
    h.run();
    let r = h.get_by_label("Favourites  2").rect();
    assert!(r.top() > 80.0 && r.bottom() < 400.0, "{r:?}");
}

#[test]
fn the_palette_has_the_favourites_before_the_other_modes() {
    let mut h = harness(new_app(), DESKTOP);
    h.run();
    let last = rusty_air_sdr_modes::registry::all().last().unwrap().info.id;
    set_favourite(&h.ctx, last, true);
    let items = h.state().0.palette_items(&h.ctx);
    assert_eq!(items.iter().find(|i| i.kind == "Mode").unwrap().name, name(last));
}
