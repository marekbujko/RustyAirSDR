// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tests of the panel API: the ids, and what a panel may ask for.

use super::*;
use std::collections::HashSet;

#[test]
fn ids_are_unique_and_well_formed() {
    let mut seen = HashSet::new();
    for p in all() {
        let id = p.id();
        assert!(!id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'), "bad panel id {id:?}");
        assert!(seen.insert(id), "panel id {id} twice");
        assert!(!p.title().is_empty());
    }
}

/// A panel that uses the whole API, as a package would.
struct Demo {
    tap: Option<TapId>,
    injector: Option<DecodeInjector>,
    seen: usize,
    drawn: bool,
}

impl Panel for Demo {
    fn id(&self) -> &'static str {
        "demo_panel"
    }
    fn title(&self) -> &str {
        "Demo"
    }
    fn group(&self) -> PanelGroup {
        PanelGroup::Tools
    }
    fn attach(&mut self, engine: &mut EngineHost<'_>) {
        let (tap, _rx) = rusty_air_sdr_engine::DecodeTap::new("demo", 16);
        self.tap = engine.add_tap(Box::new(tap));
        self.injector = engine.decode_injector();
    }
    fn tick(&mut self, cx: &mut PanelCtx<'_>) {
        self.seen += cx.new_decodes.len();
    }
    fn ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>) {
        ui.label(format!("{} decodes", self.seen));
        self.drawn = true;
        cx.tune(None, Some(200_000.0));
    }
    fn save(&self) -> Option<String> {
        Some(self.seen.to_string())
    }
    fn load(&mut self, saved: &str) {
        self.seen = saved.parse().unwrap_or(0);
    }
}

#[test]
fn a_panel_in_the_app() {
    use crate::app::{RustyAirSdrApp, Options};
    use eframe::App as _;
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut app = RustyAirSdrApp::new(&cc, Options { no_engine: true, ..Options::default() });
    let demo = Demo { tap: None, injector: None, seen: 0, drawn: false };
    app.test_add_panel(Box::new(demo), true);
    let mut frame = eframe::Frame::_new_kittest();
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 840.0))),
        ..Default::default()
    };
    for i in 0..5 {
        if i == 2 {
            app.test_push_decodes(vec![Decode::new(ModeId("ais"), "x"); 3]);
        }
        let mut out = ctx.run_ui(input(), |ui| app.ui(ui, &mut frame));
        out.textures_delta.clear();
    }
    let (offset, saved) = app.test_panel_state();
    assert_eq!(offset, 200_000.0);
    assert_eq!(saved.as_deref(), Some("3"));
}

#[test]
fn ctx_refuses_tuning_commands_and_bad_values() {
    let snap = Snapshot::default();
    let st = Station::default();
    let mut r = Requests::default();
    let mut cx = PanelCtx {
        snapshot: &snap,
        new_decodes: &[],
        new_text: &[],
        mode: ModeId("fm"),
        center: 100e6,
        offset: 0.0,
        station: &st,
        identify: None,
        identify_all: None,
        whole_span: false,
        follow_calls: false,
        muted: false,
        source: None,
        new_memories: &[],
        requests: &mut r,
    };
    assert!(!cx.send(Command::SetCenter(1.0)));
    assert!(!cx.send(Command::Shutdown));
    assert!(cx.send(Command::SetGain(None)));
    cx.tune(Some(f64::NAN), Some(5.0));
    cx.set_mode(ModeId("ais"));
    assert_eq!(r.center, None);
    assert_eq!(r.offset, Some(5.0));
    assert_eq!(r.mode, Some(ModeId("ais")));
    assert_eq!(r.commands.len(), 1);
}

/// Goes to a call in its first frame, and saves where it was told that a follower went.
struct Calls(Option<Hz>, bool);

impl Panel for Calls {
    fn id(&self) -> &'static str {
        "demo_calls"
    }
    fn title(&self) -> &str {
        "Calls"
    }
    fn group(&self) -> PanelGroup {
        PanelGroup::Tools
    }
    fn tick(&mut self, cx: &mut PanelCtx<'_>) {
        if !std::mem::replace(&mut self.1, true) {
            cx.follow_tune(Some(428e6), Some(200_000.0));
        } else if self.0.is_none() {
            cx.tune(None, Some(0.0)); // not a follower
        }
    }
    fn follower_moved(&mut self, freq: Hz) {
        assert_eq!(self.0.replace(freq), None, "told once");
    }
    fn ui(&mut self, _ui: &mut Ui, _cx: &mut PanelCtx<'_>) {}
    fn save(&self) -> Option<String> {
        self.0.map(|f| f.to_string())
    }
}

#[test]
fn the_panels_hear_where_a_follower_of_calls_tuned() {
    use crate::app::{Options, RustyAirSdrApp};
    use eframe::App as _;
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut app = RustyAirSdrApp::new(&cc, Options { no_engine: true, ..Options::default() });
    app.test_add_panel(Box::new(Calls(None, false)), false);
    let mut frame = eframe::Frame::_new_kittest();
    for _ in 0..3 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| app.ui(ui, &mut frame));
        out.textures_delta.clear();
    }
    assert_eq!(app.test_panel_state().1.as_deref(), Some("428200000"));
}
