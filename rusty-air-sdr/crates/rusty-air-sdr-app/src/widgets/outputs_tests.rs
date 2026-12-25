// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The controls of the settings of a mode, with an engine that answers some frames later.

use super::outputs::ParamsPanel;
use egui::accesskit::Role;
use egui::{Key, Pos2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use rusty_air_sdr_core::{ModeId, Param};
use std::collections::VecDeque;

/// Frames until the engine reports a value.
const LATE: usize = 3;

struct Rig {
    panel: ParamsPanel,
    params: Vec<Param>,
    /// What was sent, in the order of the frames.
    sent: Vec<(String, String)>,
    on_the_way: VecDeque<Option<(String, String)>>,
}

fn rig(params: Vec<Param>) -> Harness<'static, Rig> {
    let state = Rig { panel: ParamsPanel::default(), params, sent: Vec::new(), on_the_way: VecDeque::new() };
    let mut h = Harness::builder().with_size(vec2(500.0, 200.0)).build_ui_state(
        |ui, r: &mut Rig| {
            if r.on_the_way.len() >= LATE
                && let Some(Some((k, v))) = r.on_the_way.pop_front()
            {
                r.params.iter_mut().find(|p| p.key == k).unwrap().value = v;
            }
            let new = r.panel.ui(ui, ModeId("am"), &r.params, true, None);
            assert!(new.len() <= 1);
            r.sent.extend(new.clone());
            r.on_the_way.push_back(new.into_iter().next());
        },
        state,
    );
    h.step();
    h
}

/// The slider of the setting `label`: where its handle can go.
fn slider(h: &Harness<'static, Rig>) -> egui::Rect {
    h.get_all_by_role(Role::Slider).next().unwrap().rect()
}

fn button(h: &mut Harness<'static, Rig>, p: Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
    h.step();
}

/// The number that the control shows.
fn shown(h: &Harness<'static, Rig>) -> f64 {
    h.get_all_by_role(Role::Slider).next().unwrap().accesskit_node().numeric_value().unwrap()
}

/// Holds the slider at 30 % and moves it to 80 % of its way. Returns what the control showed in each frame, and the
/// number of values sent before it was let go.
fn drag(h: &mut Harness<'static, Rig>) -> (Vec<f64>, usize) {
    let r = slider(h);
    let at = |k: f32| pos2(egui::lerp(r.left()..=r.right(), k), r.center().y);
    h.event(egui::Event::PointerMoved(at(0.3)));
    h.step();
    button(h, at(0.3), true);
    let mut seen = vec![];
    for k in 1..=20 {
        h.event(egui::Event::PointerMoved(at(0.3 + 0.025 * k as f32)));
        h.step();
        seen.push(shown(h));
    }
    // held without a move, while the last answers come
    for _ in 0..2 * LATE {
        h.step();
        seen.push(shown(h));
    }
    let held = h.state().sent.len();
    button(h, at(0.8), false);
    for _ in 0..2 * LATE {
        h.step();
        seen.push(shown(h));
    }
    (seen, held)
}

#[test]
fn a_filter_width_is_sent_while_it_is_held() {
    let mut h = rig(vec![Param::float("bandwidth_khz", "Bandwidth (kHz)", 10.0, 1.0, 40.0)]);
    let (seen, held) = drag(&mut h);
    let sent: Vec<f64> = h.state().sent.iter().map(|s| s.1.parse().unwrap()).collect();
    assert!(held > 15, "sent while held: {held}");
    assert!(sent.windows(2).all(|w| w[1] > w[0]), "each value once, none of them older: {sent:?}");
    assert!(seen.windows(2).all(|w| w[1] >= w[0]), "the control never goes back: {seen:?}");
    // the value on the screen is the last one sent, and the one of the engine
    assert_eq!(sent.last(), seen.last());
    assert_eq!(h.state().params[0].value.parse::<f64>().ok(), sent.last().copied());
    // a click on a place sends too, once
    let r = slider(&h);
    let p = pos2(r.left() + 4.0, r.center().y);
    let before = h.state().sent.len();
    h.event(egui::Event::PointerMoved(p));
    button(&mut h, p, true);
    button(&mut h, p, false);
    h.step();
    assert_eq!(h.state().sent.len(), before + 1);
}

#[test]
fn another_setting_is_sent_when_it_is_let_go() {
    let mut h = rig(vec![Param::float("squelch_db", "Squelch level (dBFS)", -60.0, -120.0, 0.0)]);
    let (seen, held) = drag(&mut h);
    assert_eq!((held, h.state().sent.len()), (0, 1));
    assert_eq!(h.state().sent[0].1.parse::<f64>().ok(), seen.last().copied());
}

/// A decimal comma and a unit are read in the field itself.
#[test]
fn a_typed_width_can_have_a_comma_and_a_unit() {
    for (typed, want) in [("6,5", "6.5"), ("7.5kHz", "7.5"), ("8200 Hz", "8.2")] {
        let mut h = rig(vec![Param::float("bandwidth_khz", "Bandwidth (kHz)", 10.0, 1.0, 40.0)]);
        let field = h.get_by_role(Role::SpinButton).rect().center();
        h.event(egui::Event::PointerMoved(field));
        button(&mut h, field, true);
        button(&mut h, field, false);
        h.step();
        h.event(egui::Event::Text(typed.into()));
        h.step();
        h.key_press(Key::Enter);
        for _ in 0..2 * LATE {
            h.step();
        }
        assert_eq!(h.state().sent, [("bandwidth_khz".to_owned(), want.to_owned())], "{typed}");
    }
}

#[test]
fn a_typed_width_counts_when_it_is_complete() {
    let mut h = rig(vec![Param::float("bandwidth_khz", "Bandwidth (kHz)", 10.0, 1.0, 40.0)]);
    let field = h.get_by_role(Role::SpinButton).rect().center();
    h.event(egui::Event::PointerMoved(field));
    button(&mut h, field, true);
    button(&mut h, field, false);
    h.step();
    for t in ["1", "2", ".", "5"] {
        h.event(egui::Event::Text(t.into()));
        h.step();
        h.step();
        assert!(h.state().sent.is_empty(), "\"{t}\" went to the engine: {:?}", h.state().sent);
    }
    h.key_press(Key::Enter);
    for _ in 0..2 * LATE {
        h.step();
    }
    assert_eq!(h.state().sent, [("bandwidth_khz".to_owned(), "12.5".to_owned())]);
    assert_eq!(shown(&h), 12.5);
}
