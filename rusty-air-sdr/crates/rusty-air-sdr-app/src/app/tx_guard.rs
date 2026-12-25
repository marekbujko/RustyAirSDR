// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A transmitter that is armed or on the air is shown on every page, with the button that stops it: it goes on while
//! its own page is not on the screen. At the bottom, so that nothing above it moves (a held push-to-talk button).

use super::RustyAirSdrApp;
use crate::settings::Workspace;
use crate::widgets::phone_bar::TOUCH_H;
use egui::{Color32, Panel, RichText, Ui, vec2};

impl RustyAirSdrApp {
    /// What is armed or on the air ("ARMED: FT8 to dummy load").
    pub(crate) fn transmitting(&self) -> Option<String> {
        self.panels.iter().find_map(|p| p.transmit_state())
    }

    pub(super) fn tx_guard(&mut self, ui: &mut Ui) {
        // the Ham page has its own row, always on the screen
        let own = if self.s.workspace == Workspace::Ham { "ham_operate" } else { "" };
        self.tx_guard_bar(ui, own, "");
    }

    /// The same for a receiver that is not on the screen: its station goes on there too.
    pub(crate) fn tx_guard_hidden(&mut self, ui: &mut Ui) {
        let name = format!("RX {}: ", self.rx_id);
        self.tx_guard_bar(ui, "", &name);
    }

    fn tx_guard_bar(&mut self, ui: &mut Ui, own: &str, name: &str) {
        let list: Vec<(usize, String)> =
            self.panels.iter().enumerate().filter(|(_, p)| p.id() != own).filter_map(|(i, p)| Some((i, p.transmit_state()?))).collect();
        if list.is_empty() {
            // the widgets below keep their ids when the bar comes: a new id lets go of a held button
            ui.skip_ahead_auto_ids(1);
            return;
        }
        // the end of a transmission must show without a touch
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        let height = if self.phone(ui.ctx()) { TOUCH_H } else { 24.0 };
        let mut halt = None;
        Panel::bottom(egui::Id::unique(("tx-guard", self.rx_id))).show(ui, |ui| {
            for (i, text) in &list {
                ui.horizontal_wrapped(|ui| {
                    let b = egui::Button::new(RichText::new("Halt TX").strong().color(Color32::WHITE)).fill(Color32::from_rgb(190, 25, 25));
                    if ui.add(b.min_size(vec2(72.0, height))).on_hover_text("Stops at once and disarms").clicked() {
                        halt = Some(*i);
                    }
                    ui.label(RichText::new(format!("{name}{text}")).strong().color(ui.visuals().error_fg_color));
                });
            }
        });
        if let Some(i) = halt {
            self.panels[i].transmit_halt();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Options;
    use crate::panels::{Panel as AppPanel, PanelCtx, PanelGroup};
    use egui::{Event, Key, Modifiers};

    /// A transmitter: what it has armed, and what it sends (a held push-to-talk is only the second).
    struct Tx(Option<String>, Option<String>);

    impl AppPanel for Tx {
        fn id(&self) -> &'static str {
            "test_tx"
        }
        fn title(&self) -> &str {
            "Test TX"
        }
        fn group(&self) -> PanelGroup {
            PanelGroup::Radio
        }
        fn ui(&mut self, _: &mut Ui, _: &mut PanelCtx<'_>) {}
        fn transmit_state(&self) -> Option<String> {
            self.0.clone()
        }
        fn transmitting(&self) -> Option<String> {
            self.1.clone()
        }
    }

    /// Escape with a list open in a pop-up: it closes the list, but it never keeps the key from a transmitter.
    #[test]
    fn escape_is_left_for_an_armed_transmitter_and_a_held_push_to_talk() {
        let on = || Some("145.500 MHz".to_owned());
        for (armed, sends) in [(None, None), (on(), None), (None, on())] {
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut app = RustyAirSdrApp::new(&cc, Options { no_engine: true, ..Options::default() });
            let quiet = armed.is_none() && sends.is_none();
            app.panels.push(Box::new(Tx(armed.clone(), sends.clone())));
            crate::widgets::inline_list::open_for_test(&ctx);
            let key = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
            let mut left = false;
            let mut out = ctx.run_ui(egui::RawInput { events: vec![key], ..Default::default() }, |ui| {
                app.shortcuts(ui.ctx());
                left = ui.input(|i| i.key_pressed(Key::Escape));
            });
            out.textures_delta.clear();
            assert_eq!(left, !quiet, "armed {armed:?}, sends {sends:?}");
        }
    }
}
