// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The row of the receivers at the bottom of the window.

use super::{MAX_RECEIVERS, Receivers};
use crate::app::RustyAirSdrApp;
use crate::widgets::icons::{Icon, icon_button};
use crate::widgets::phone_bar::TOUCH_H;
use crate::widgets::rx_state::RxState;
use egui::scroll_area::ScrollBarVisibility;
use egui::{Color32, RichText, Sense, Ui, Vec2, vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    Select(u8),
    Hear(u8),
    Close(u8),
    Add,
}

/// The dot, the buttons and the space of one receiver beside its text.
const REST_W: f32 = 90.0;
/// Under this height of the window (a phone on its side) the buttons of the short row are lower.
const LOW_SCREEN: f32 = 480.0;
const LOW_H: f32 = 34.0;

fn dot(ui: &mut Ui, state: RxState, h: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, h), Sense::hover());
    let color = match state {
        RxState::Receiving => Color32::from_rgb(110, 200, 120),
        RxState::Starting | RxState::Searching | RxState::Elsewhere => Color32::from_rgb(200, 200, 200),
        RxState::Error => Color32::from_rgb(255, 90, 80),
        RxState::Stopped | RxState::EndOfFile => Color32::from_gray(110),
    };
    // not by the colour alone: full while it runs, a ring when it does not, a "!" for an error
    match state {
        RxState::Error => {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(14.0), color);
        }
        _ if state.ended() => {
            ui.painter().circle_stroke(rect.center(), 3.0, egui::Stroke::new(1.5, color));
        }
        _ => {
            ui.painter().circle_filled(rect.center(), 3.5, color);
        }
    }
}

impl Receivers {
    pub(super) fn row(&self, ui: &mut Ui, touch: bool) -> Option<Act> {
        if touch {
            return self.short_row(ui);
        }
        let mut act = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for a in &self.apps {
                let (state, what) = a.rx_summary();
                let text = format!("RX {}  {what}", a.rx_id);
                // a receiver goes to the next line whole
                let font = egui::TextStyle::Button.resolve(ui.style());
                let wide = ui.painter().layout_no_wrap(text.clone(), font, Color32::PLACEHOLDER).size().x + REST_W;
                if ui.available_size_before_wrap().x < wide && ui.cursor().left() > ui.max_rect().left() + 1.0 {
                    ui.end_row();
                }
                dot(ui, state, 22.0);
                self.chip(ui, a, RichText::new(text), Vec2::ZERO, &mut act);
                self.hear(ui, a.rx_id, vec2(26.0, 22.0), &mut act);
                self.close_button(ui, a.rx_id, vec2(22.0, 22.0), &mut act);
                ui.separator();
            }
            self.add_button(ui, vec2(26.0, 22.0), &mut act);
        });
        act
    }

    /// The receivers with their number and frequency only. The buttons at the right are for the one that is shown, and
    /// they are always on the screen: only the receivers move sideways.
    fn short_row(&self, ui: &mut Ui) -> Option<Act> {
        let mut act = None;
        let h = if ui.ctx().content_rect().height() < LOW_SCREEN { LOW_H } else { TOUCH_H };
        let button = vec2(TOUCH_H, h);
        // the shown receiver comes into sight when it is another one, and after a turn of the phone
        let place = (self.shown, ui.available_width() as i32);
        let id = egui::Id::unique("receiver-row-shown");
        let moved = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<(u8, i32)>(id), place)) != place;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), h), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            self.add_button(ui, button, &mut act);
            self.close_button(ui, self.shown, button, &mut act);
            self.hear(ui, self.shown, button, &mut act);
            ui.separator();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                // a finger moves the chips themselves, and a bar under them would take a third of the row; a mouse needs it
                let bar = if cfg!(target_os = "android") || ui.input(|i| i.has_touch_screen()) { ScrollBarVisibility::AlwaysHidden } else { ScrollBarVisibility::VisibleWhenNeeded };
                egui::ScrollArea::horizontal().id_salt("receiver-chips").scroll_bar_visibility(bar).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for a in &self.apps {
                        dot(ui, a.rx_summary().0, h);
                        // the one that plays its sound, also while another is shown
                        let heard = if self.heard == a.rx_id && self.shown != a.rx_id { " (heard)" } else { "" };
                        let text = format!("RX {}{heard}\n{:.3} MHz", a.rx_id, a.rx_hz() / 1e6);
                        let r = self.chip(ui, a, RichText::new(text).size(12.0), vec2(0.0, h), &mut act);
                        if moved && self.shown == a.rx_id {
                            r.scroll_to_me(None);
                        }
                    }
                });
            });
        });
        act
    }

    fn chip(&self, ui: &mut Ui, a: &RustyAirSdrApp, text: RichText, min: Vec2, act: &mut Option<Act>) -> egui::Response {
        let (state, what) = a.rx_summary();
        let chip = egui::Button::selectable(self.shown == a.rx_id, text).min_size(min);
        let tip = format!("{what}. {}. Select to show this receiver.", state.word());
        let r = ui.add(chip).on_hover_text(tip);
        if r.clicked() {
            *act = Some(Act::Select(a.rx_id));
        }
        r
    }

    fn hear(&self, ui: &mut Ui, id: u8, size: Vec2, act: &mut Option<Act>) {
        let heard = self.heard == id;
        let icon = if heard { Icon::Speaker } else { Icon::SpeakerOff };
        if icon_button(ui, icon, &format!("Hear RX {id}"), false, heard, size, None)
            .on_hover_text("Only one receiver plays its sound at a time: select to hear this one")
            .clicked()
        {
            *act = Some(Act::Hear(id));
        }
    }

    /// The first receiver has none.
    fn close_button(&self, ui: &mut Ui, id: u8, size: Vec2, act: &mut Option<Act>) {
        if id > 1
            && icon_button(ui, Icon::Close, &format!("Close RX {id}"), false, false, size, None)
                .on_hover_text("Close this receiver: it stops and lets its radio go")
                .clicked()
        {
            *act = Some(Act::Close(id));
        }
    }

    fn add_button(&self, ui: &mut Ui, size: Vec2, act: &mut Option<Act>) {
        let room = self.apps.len() < usize::from(MAX_RECEIVERS) && !self.shot;
        let add = ui.add_enabled_ui(room, |ui| icon_button(ui, Icon::Plus, "Add a receiver", false, false, size, None)).inner;
        let tip = if room { "Add a receiver: another radio with its own mode. Each receiver uses more CPU." } else { "The most receivers are open" };
        if add.on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
            *act = Some(Act::Add);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Options;
    use eframe::App as _;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    type State = (Receivers, eframe::Frame);

    fn harness(size: Vec2) -> Harness<'static, State> {
        let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        let rx = Receivers::new(&cc, Options { no_engine: true, ..Options::default() });
        let mut h = Harness::builder().with_size(size).with_max_steps(60).with_accessibility_check(false).build_ui_state(|ui, (rx, frame): &mut State| rx.ui(ui, frame), (rx, eframe::Frame::_new_kittest()));
        h.run_steps(4);
        h
    }

    /// With all receivers open, each control is on the screen and as large as a finger needs.
    #[test]
    fn the_whole_row_is_on_a_phone_screen() {
        for size in [vec2(390.0, 800.0), vec2(360.0, 700.0), vec2(320.0, 640.0), vec2(800.0, 390.0)] {
            let mut h = harness(size);
            for _ in 1..MAX_RECEIVERS {
                h.state_mut().0.add();
                h.run_steps(4);
            }
            // three receivers: one more fits
            h.get_by_label("Close RX 4").click();
            h.run_steps(4);
            assert_eq!(h.state().0.shown, 1);
            let chip = h.get_by_label_contains("RX 3");
            chip.scroll_to_me();
            h.run_steps(8);
            h.get_by_label_contains("RX 3").click();
            h.run_steps(8);
            assert_eq!(h.state().0.shown, 3, "{size}");
            for label in ["Add a receiver", "Close RX 3", "Hear RX 3"] {
                let r = h.get_by_label(label).rect();
                assert!(r.left() >= 0.0 && r.right() <= size.x && r.bottom() <= size.y, "{size} {label}: {r:?}");
                assert!(r.width() >= 40.0 && r.height() >= 34.0, "{size} {label}: {r:?}");
            }
            h.get_by_label("Hear RX 3").click();
            h.run_steps(4);
            h.get_by_label("Add a receiver").click();
            h.run_steps(4);
            assert_eq!((h.state().0.heard, h.state().0.shown), (3, 4), "{size}");
        }
    }

    /// A phone shows no row for one receiver, so the More tab has the button for the second one.
    #[test]
    fn the_more_tab_of_a_phone_adds_the_second_receiver() {
        let mut h = harness(vec2(390.0, 800.0));
        assert!(h.query_by_label("Add a receiver").is_none());
        h.get_by_label("More").click();
        h.run_steps(4);
        h.get_by_label("Add a receiver").scroll_to_me();
        h.run_steps(4);
        h.get_by_label("Add a receiver").click();
        h.run_steps(4);
        assert_eq!((h.state().0.apps.len(), h.state().0.shown), (2, 2));
        assert!(h.query_by_label("Close RX 2").is_some());
    }

    /// Another receiver with another mode: the mode tree under the Radio tab must not scroll to that mode.
    #[test]
    fn another_receiver_does_not_move_the_radio_tab() {
        let mut h = harness(vec2(390.0, 800.0));
        h.state_mut().0.add();
        for (a, mode) in h.state_mut().0.apps.iter_mut().zip(["fm", "tetra"]) {
            a.set_mode_for_test(mode);
        }
        h.run_steps(4);
        let mut place = Vec::new();
        for rx in ["RX 1", "RX 2", "RX 1"] {
            h.get_by_label_contains(rx).click();
            h.run_steps(20);
            place.push(h.get_by_label("Record").rect().top());
        }
        assert!(place.iter().all(|y| *y == place[0] && *y > 0.0), "{place:?}");
    }

    /// After a turn of the phone the shown receiver is still in sight.
    #[test]
    fn a_turn_of_the_phone_keeps_the_shown_receiver_in_sight() {
        let mut h = harness(vec2(800.0, 390.0));
        for _ in 1..MAX_RECEIVERS {
            h.state_mut().0.add();
            h.run_steps(4);
        }
        h.set_size(vec2(390.0, 800.0));
        h.run_steps(20);
        let chip = h.get_by_label_contains("RX 4\n").rect();
        assert!(chip.right() <= h.get_by_label("Hear RX 4").rect().left(), "{chip:?}");
    }

    /// A desktop window: each receiver has its buttons, and what does not fit goes to the next line.
    #[test]
    fn a_long_mode_name_wraps_the_row_of_a_desktop_window() {
        for size in [vec2(1400.0, 860.0), vec2(1024.0, 700.0), vec2(640.0, 520.0)] {
            let mut h = harness(size);
            for _ in 1..MAX_RECEIVERS {
                h.state_mut().0.add();
            }
            for a in &mut h.state_mut().0.apps {
                a.set_mode_for_test("fsk_modem");
            }
            h.run_steps(8);
            for id in 2..=MAX_RECEIVERS {
                let (hear, close) = (h.get_by_label(&format!("Hear RX {id}")).rect(), h.get_by_label(&format!("Close RX {id}")).rect());
                assert!(close.right() <= size.x && close.bottom() <= size.y && hear.left() > 0.0, "{size} RX {id}: {close:?}");
                assert!((hear.center().y - close.center().y).abs() < 2.0, "one receiver on two lines");
            }
            assert!(h.get_by_label("Add a receiver").rect().right() <= size.x);
        }
    }

    /// The Modes tab is the tree: there the mode of the other receiver comes into sight.
    #[test]
    fn the_modes_tab_shows_the_mode_of_the_other_receiver() {
        let mut h = harness(vec2(390.0, 800.0));
        h.state_mut().0.add();
        for (a, mode) in h.state_mut().0.apps.iter_mut().zip(["fm", "tetra"]) {
            a.set_mode_for_test(mode);
        }
        h.run_steps(4);
        for rx in ["RX 1", "RX 2"] {
            h.get_by_label_contains(rx).click();
            h.run_steps(4);
            h.get_by_label("Modes").click();
            h.run_steps(30);
        }
        assert!(h.query_all_by_label_contains("TETRA").any(|n| (100.0..700.0).contains(&n.rect().top())));
    }
}
