// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The pop-ups of the phone when there is little room: the screen keyboard, a phone on its side; and the narrow top bar.

use super::*;

/// A finger that taps: the touch and the pointer that winit makes of it.
fn finger(h: &mut Harness<'static, State>, pos: Pos2) {
    use egui::{TouchDeviceId, TouchId, TouchPhase};
    for (phase, pressed) in [(TouchPhase::Start, true), (TouchPhase::End, false)] {
        h.event(Event::Touch { device_id: TouchDeviceId(1), id: TouchId::from(1u64), phase, pos, force: None });
        h.event(Event::PointerMoved(pos));
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() });
        if !pressed {
            h.event(Event::PointerGone);
        }
        h.step();
    }
}

/// On its side the screen keyboard leaves the page no height: the pop-up was gone with its button.
#[test]
fn the_keyboard_on_its_side_keeps_the_second_mode_pop_up() {
    for (size, bar) in [(vec2(800.0, 390.0), bars(0.0, 28.0, 24.0)), (vec2(800.0, 360.0), bars(48.0, 28.0, 0.0))] {
        for bottom in [96.0, 0.5 * size.y, 0.6 * size.y] {
            let mut h = barred(new_app(), size, bar);
            second_mode_of(&mut h, "am");
            let am = combo(&h, rusty_air_sdr_modes::registry::name(ModeId("am"))).rect().center();
            finger(&mut h, am);
            h.run();
            let open = |h: &Harness<'static, State>| h.query_all_by_label("Search modes").map(|n| n.rect()).find(|r| r.height() >= 44.0);
            let at = open(&h).expect("the list is open").center();
            finger(&mut h, at);
            h.run();
            assert!(open(&h).is_some(), "{size:?} the tap");
            h.input_mut().safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { bottom, ..bar }));
            h.run();
            let r = open(&h).unwrap_or_else(|| panic!("{size:?} {bottom}: the keyboard closed the pop-up"));
            assert!(r.bottom() <= size.y - bottom, "{size:?} {bottom} {r:?}");
        }
    }
}

/// A phone on its side did not reach most of Advanced, and with the list open the lower part was under the buttons of
/// Android.
#[test]
fn the_audio_cleanup_pop_up_stays_between_the_system_bars_and_scrolls() {
    for (size, bar) in BARRED {
        let mut app = new_app();
        app.s.mode = ModeId("dmr");
        app.s.cleanup_advanced = true;
        let mut h = barred(app, size, bar);
        h.get_by_label("Audio cleanup").click();
        h.run();
        let free = (egui::Rect::from_min_size(Pos2::ZERO, size) - bar).expand(0.5);
        let popup = |h: &Harness<'static, State>| {
            h.ctx.memory(|m| m.areas().top_layer_id(egui::Order::Foreground).and_then(|l| m.area_rect(l.id))).expect("the pop-up is open")
        };
        for open in [false, true] {
            assert!(free.contains_rect(popup(&h)), "{size:?} {open}: {:?}", popup(&h));
            for l in ["De-esser", "Reset to the preset", "Basic"] {
                h.get_by_label(l).scroll_to_me();
                h.run();
                let r = h.get_by_label(l).rect();
                assert!(popup(&h).contains_rect(r) && r.height() >= 44.0, "{size:?} {open} {l}: {r:?}");
            }
            if !open {
                combo(&h, "Automatic (Digital voice)").click();
                h.run();
            }
        }
    }
}

/// Upright, with Advanced open, the pop-up covered its own button and only Back closed it.
#[test]
fn the_audio_cleanup_pop_up_has_a_close_that_does_not_scroll_away() {
    for size in [PHONE, SMALL, vec2(800.0, 390.0)] {
        for advanced in [false, true] {
            let mut app = new_app();
            app.s.cleanup_advanced = advanced;
            let mut h = harness(app, size);
            h.run();
            h.get_by_label("Audio cleanup").click();
            h.run();
            if advanced {
                h.get_by_label("Reset to the preset").scroll_to_me();
                h.run();
            }
            let r = h.get_by_label("Close").rect();
            assert!(egui::Rect::from_min_size(Pos2::ZERO, size).contains_rect(r) && r.height() >= 44.0 && r.width() >= 44.0, "{size:?} {r:?}");
            finger(&mut h, r.center());
            h.run();
            assert!(h.query_by_label("Close").is_none() && h.query_by_label("Basic").is_none(), "{size:?} {advanced}: closed");
        }
    }
}

/// A panel that records.
struct Records;

impl crate::panels::Panel for Records {
    fn id(&self) -> &'static str {
        "records"
    }
    fn title(&self) -> &str {
        "Records"
    }
    fn group(&self) -> crate::panels::PanelGroup {
        crate::panels::PanelGroup::Radio
    }
    fn in_menu(&self) -> bool {
        false
    }
    fn recording(&self) -> bool {
        true
    }
    fn ui(&mut self, _ui: &mut egui::Ui, _cx: &mut crate::panels::PanelCtx<'_>) {}
}

#[test]
fn phone_rec_uses_the_recording_colours_in_both_themes() {
    fn recorded(s: &egui::Shape) -> bool {
        match s {
            egui::Shape::Text(t) if t.galley.text() == "REC" => t.galley.job.sections.iter().any(|section| {
                section.format.color == egui::Color32::WHITE && section.format.background == crate::colors::RECORDING
            }),
            egui::Shape::Vec(v) => v.iter().any(recorded),
            _ => false,
        }
    }
    for visuals in [egui::Visuals::dark(), egui::Visuals::light()] {
        let mut app = new_app();
        app.panels.push(Box::new(Records));
        let mut h = harness(app, PHONE);
        h.ctx.set_visuals(visuals);
        h.run();
        h.get_by_label("REC");
        assert!(h.output().shapes.iter().any(|s| recorded(&s.shape)));
    }
}

/// The speaker button covered "REC" on a narrow phone.
#[test]
fn the_top_bar_of_a_narrow_phone_has_nothing_over_rec() {
    use rusty_air_sdr_engine::Snapshot;
    for mode in ["nfm", "p25_phase_2", "yaesu_fusion"] {
        for locked in [0, 1, 2] {
            let mut app = new_app();
            app.s.mode = ModeId(mode);
            let mut snap = Snapshot { running: true, mode: Some(ModeId(mode)), ..Default::default() };
            (snap.status.locked, snap.receiver_status.locked) = (locked > 0, locked > 1);
            app.snap = std::sync::Arc::new(snap);
            app.panels.push(Box::new(Records));
            let mut h = harness(app, SMALL);
            h.run();
            let state = h.query_all_by_label(if locked > 1 { "Receiving" } else { "Searching" }).map(|n| n.rect()).next().expect("the state");
            let row = [h.get_by_label("REC").rect(), h.get_by_label("Mute").rect(), h.get_by_label("Audio cleanup").rect()];
            assert!(state.right() <= row[0].left(), "{mode} {locked}: {state:?} {row:?}");
            let volume = h.get_all_by_role(Role::Slider).map(|n| n.rect()).find(|r| r.top() < 100.0).expect("the volume");
            assert!(volume.width() >= 40.0 && row[1].right() <= volume.left(), "{mode} {locked}: {volume:?} {row:?}");
            assert!(row.windows(2).all(|w| w[0].right() <= w[1].left()) && row[2].right() <= SMALL.x, "{mode} {locked}: {row:?}");
        }
    }
}
