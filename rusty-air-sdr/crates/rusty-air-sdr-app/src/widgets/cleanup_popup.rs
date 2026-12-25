// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! "Audio cleanup" (port of the C++ `audio_cleanup_ui.cpp`): one small
//! button next to the volume opens a pop-up with the clean-up chain for
//! listening. Each kind of mode keeps its own settings in the
//! [`CleanupBank`] of the app settings. Basic: a switch and one strength
//! slider. Advanced: each stage. The pop-up only edits the bank; the app
//! sends the bank to the engine.

use crate::widgets::inline_list::{inline_list, rows};
use crate::widgets::popup_room;
use egui::{Color32, Response, RichText, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};
use rusty_air_sdr_core::ModeId;
use rusty_air_sdr_engine::{AudioProfile, CleanupBank, CleanupChoice, CleanupSettings, CleanupStats};

const TIP_ON: &str = "Clean the sound you hear. The decoders always get the untouched sound.";
const TIP_NR: &str = "Takes down the steady hiss and rumble between and under the speech. More strength cleans more and costs some naturalness.";
const TIP_NEURAL: &str = "Removes steady background noise from speech with a small neural network (RNNoise). For voice only: it treats music and data tones as noise, so leave it off for those. Adds about 20 ms of delay.";
const TIP_AUTO_NOTCH: &str = "Finds a steady whistle, carrier or heterodyne in the sound and cuts it out narrowly, following it as it drifts. Lets go again when it stops.";
const TIP_NOTCH: &str = "Cuts one frequency out of the sound, for a tone you can see in the audio spectrum.";
const TIP_SUB: &str = "Cuts the sub-audible tone (CTCSS 67 to 254 Hz, DCS) that two-way radios send under the voice, with a steep 300 Hz high-pass like the radios use. Leave it off for music.";
const TIP_LEVEL: &str = "Brings quiet and loud stations to the same loudness, with a soft limiter against peaks.";
const TIP_GATE: &str = "Mutes the sound when only noise is left, like a squelch that follows the noise level by itself.";
const TIP_VOICE: &str = "Cuts the rumble below the voice and lifts the presence, so a weak voice is easier to understand.";
const TIP_REC: &str = "Record audio saves the sound as you hear it now, cleaned, instead of the raw sound.";

/// The text of the "Settings for" box: "Automatic (Digital voice)" or the
/// name of the kind that the user chose.
pub fn choice_text(profile: AudioProfile, automatic: bool) -> String {
    if automatic { format!("Automatic ({})", profile.name()) } else { profile.name().to_owned() }
}

/// The stages that are on, for the line of the Basic tab.
pub fn stages_text(s: &CleanupSettings) -> String {
    let all = [
        (s.nr, "noise reduction"),
        (s.auto_notch, "auto notch"),
        (s.level, "leveller"),
        (s.gate, "silence gate"),
        (s.voice, "voice emphasis"),
        (s.neural, "voice noise remover"),
    ];
    let on: Vec<&str> = all.iter().filter(|x| x.0).map(|x| x.1).collect();
    if on.is_empty() { "Nothing is on for this kind of mode. See Advanced.".to_owned() } else { on.join(", ") }
}

/// The kinds of sound that are speech: the Basic tab shows the neural
/// noise remover for these only (not for music or data).
fn is_speech(p: AudioProfile) -> bool {
    matches!(p, AudioProfile::Nfm | AudioProfile::Am | AudioProfile::Ssb | AudioProfile::DigitalVoice | AudioProfile::Generic)
}

/// The button (three small sliders) and its pop-up. True when the bank
/// changed. `stats` is the live state of the chain in the engine.
pub fn cleanup_button(ui: &mut Ui, bank: &mut CleanupBank, advanced: &mut bool, mode: ModeId, stats: &CleanupStats) -> bool {
    let active = bank.settings_for(mode.0).master;
    let resp = icon_button(ui, active).on_hover_text("Audio cleanup: noise reduction, notch, leveller ...");
    let mut changed = false;
    let width = popup_room::width(ui, if *advanced { 400.0 } else { 330.0 });
    let shown = egui::Popup::from_toggle_button_response(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).width(width).show(|ui| {
        let phone = crate::widgets::sheet::phone(ui);
        ui.set_max_width(width);
        if phone {
            close_row(ui);
        }
        popup_room::scrolled(ui, "audio-cleanup", |ui, _| {
            ui.set_min_width(ui.available_width()); // without the scroll bar
            changed = popup_ui(ui, bank, advanced, mode, stats);
        });
    });
    if shown.is_none() {
        ui.data_mut(|d| d.remove::<bool>(list_open())); // the pop-up opens with the list closed
    }
    changed
}

/// The title and Close. On the phone the pop-up can cover its own button; this row does not scroll.
fn close_row(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.label("Audio cleanup");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Close").clicked() {
                ui.close();
            }
        });
    });
}

/// Where the pop-up keeps that its "Settings for" list is open.
fn list_open() -> egui::Id {
    egui::Id::unique("cleanup-profile-open")
}

/// A flat button with the "sliders" icon, lit while the clean-up is on.
fn icon_button(ui: &mut Ui, active: bool) -> Response {
    let size = vec2(26.0, ui.spacing().interact_size.y.max(20.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, active, "Audio cleanup"));
    if ui.is_rect_visible(rect) {
        let v = ui.style().interact_selectable(&resp, active);
        ui.painter().rect_filled(rect, v.corner_radius, v.weak_bg_fill);
        let color = if active { Color32::WHITE } else { v.fg_stroke.color };
        let stroke = Stroke::new(1.5, color);
        let (l, r) = (rect.left() + 6.0, rect.right() - 6.0);
        for (i, knob) in [0.7f32, 0.3, 0.55].iter().enumerate() {
            let y = rect.center().y + (i as f32 - 1.0) * 5.0;
            ui.painter().line_segment([pos2(l, y), pos2(r, y)], stroke);
            ui.painter().circle_filled(pos2(l + (r - l) * knob, y), 2.2, color);
        }
    }
    resp
}

/// The contents of the pop-up (also used by the tests). True when the bank
/// changed.
pub fn popup_ui(ui: &mut Ui, bank: &mut CleanupBank, advanced: &mut bool, mode: ModeId, stats: &CleanupStats) -> bool {
    let before = bank.clone();
    ui.horizontal(|ui| {
        if crate::widgets::sheet::area(ui.ctx()).is_none() {
            ui.label("Audio cleanup"); // on the phone it is beside Close
            ui.add_space(8.0);
        }
        ui.selectable_value(advanced, false, "Basic");
        ui.selectable_value(advanced, true, "Advanced");
    });
    ui.separator();
    let (profile, automatic) = bank.profile_for(mode.0);
    ui.weak("Settings for");
    let mut open = ui.data(|d| d.get_temp::<bool>(list_open())).unwrap_or(false);
    ui.scope(|ui| {
        crate::widgets::sheet::phone(ui);
        inline_list(ui, "Settings for", &choice_text(profile, automatic), &mut open, |ui, _| {
            let mut pick = None;
            egui::ScrollArea::vertical().id_salt("cleanup_profile_list").max_height(180.0).show(ui, |ui| {
                rows(ui, |ui| {
                    if ui.selectable_label(automatic, "Automatic").clicked() {
                        pick = Some(CleanupChoice::Automatic);
                    }
                    for p in AudioProfile::ALL {
                        if ui.selectable_label(!automatic && p == profile, p.name()).clicked() {
                            pick = Some(CleanupChoice::Profile(p));
                        }
                    }
                });
            });
            pick.map(|c| bank.choose(mode.0, c)).is_some()
        });
    });
    ui.data_mut(|d| d.insert_temp(list_open(), open));
    if *bank != before {
        // the kind changed: the next frame shows its settings
        return true;
    }
    if profile == AudioProfile::Off {
        ui.label("A data mode: its sound is left as it is. Pick another kind above to clean it up anyway.");
    }
    let mut s = bank.get(profile);
    let mut reset = false;
    if *advanced {
        reset = advanced_ui(ui, &mut s, stats);
    } else {
        basic_ui(ui, &mut s, profile, stats);
    }
    if reset {
        bank.reset(profile);
    } else if s != bank.get(profile) {
        bank.set(profile, s);
    }
    *bank != before
}

/// A slider with its value as text after it ("balance 50 %"). `name` is
/// the widget that names it for screen readers.
fn slider(ui: &mut Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, name: egui::Id, text: impl Fn(f32) -> String) -> Response {
    let value = |v: f32| egui::Label::new(RichText::new(text(v)).weak()).extend();
    let font = egui::TextStyle::Body.resolve(ui.style());
    // the widest value: a drag from 99 to 100 % must not move the slider to the next line
    let width = |v: f32| ui.painter().layout_no_wrap(text(v), font.clone(), Color32::WHITE).size().x;
    let w = width(*range.start()).max(width(*range.end()));
    crate::widgets::phone_bar::keep_together(ui, ui.spacing().slider_width + ui.spacing().item_spacing.x + w);
    let r = ui.add(egui::Slider::new(v, range).show_value(false)).labelled_by(name);
    let short = w - ui.add(value(*v)).rect.width();
    if short > 0.0 {
        ui.add_space(short); // what comes after it stays too
    }
    r
}

/// A 0..1 amount shown as 0 to 100 %.
fn percent(ui: &mut Ui, v: &mut f32, prefix: &str, name: egui::Id) -> Response {
    let mut p = *v * 100.0;
    let r = slider(ui, &mut p, 0.0..=100.0, name, |p| format!("{prefix}{p:.0} %"));
    if r.changed() {
        *v = (p / 100.0).clamp(0.0, 1.0);
    }
    r
}

/// A weak text after a control that comes, goes and changes with the sound ("muted"). Its place is as wide as `widest` and
/// always there: at 320 points it took a line of its own, and all below it moved, also under a finger on a slider.
fn live_text(ui: &mut Ui, text: Option<String>, widest: &str) -> Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let size = ui.painter().layout_no_wrap(widest.to_owned(), font, Color32::WHITE).size();
    let (rect, place) = ui.allocate_exact_size(size, Sense::hover());
    let Some(text) = text else {
        return place;
    };
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)))
        .add(egui::Label::new(RichText::new(text).weak()).extend())
}

fn basic_ui(ui: &mut Ui, s: &mut CleanupSettings, profile: AudioProfile, stats: &CleanupStats) {
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut s.master, "On").on_hover_text(TIP_ON);
        if s.nr {
            ui.add_enabled_ui(s.master, |ui| {
                let name = ui.weak("Noise reduction").id;
                percent(ui, &mut s.nr_strength, "", name);
            });
        }
    });
    if is_speech(profile) {
        let mut enabled = s.master && s.neural;
        if ui.checkbox(&mut enabled, "AI voice cleanup").on_hover_text(TIP_NEURAL).changed() {
            s.neural = enabled;
            s.master |= enabled;
        }
        if enabled {
            if stats.active && !stats.neural_ok {
                ui.weak("AI unavailable at this audio rate. Try 48 kHz.");
            } else {
                ui.horizontal_wrapped(|ui| {
                    let name = ui.weak("AI strength").id;
                    percent(ui, &mut s.neural_strength, "", name);
                });
                ui.weak("RNNoise runs locally on playback audio.");
            }
        }
    }
    ui.weak(stages_text(s));
}

/// Each stage of the chain. True when the user asks for the preset.
fn advanced_ui(ui: &mut Ui, s: &mut CleanupSettings, stats: &CleanupStats) -> bool {
    ui.checkbox(&mut s.master, "On").on_hover_text(TIP_ON);
    let live = s.master && stats.active;
    ui.add_enabled_ui(s.master, |ui| {
        ui.horizontal_wrapped(|ui| {
            let name = ui.checkbox(&mut s.nr, "Noise reduction").on_hover_text(TIP_NR).id;
            if s.nr {
                percent(ui, &mut s.nr_strength, "", name);
                live_text(ui, (live && stats.nr_gain_db < -0.5).then(|| format!("{:.0} dB", stats.nr_gain_db)), "-88 dB");
            }
        });
        ui.horizontal_wrapped(|ui| {
            let name = ui.checkbox(&mut s.neural, "Voice noise remover (neural)").on_hover_text(TIP_NEURAL).id;
            if s.neural {
                percent(ui, &mut s.neural_strength, "", name);
                const RATE: &str = "not at this sound rate";
                let r = live_text(ui, (live && !stats.neural_ok).then(|| RATE.to_owned()), RATE);
                if live && !stats.neural_ok {
                    r.on_hover_text("The neural noise remover works at sound rates that divide 48 kHz.");
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut s.auto_notch, "Auto notch").on_hover_text(TIP_AUTO_NOTCH);
            if s.auto_notch {
                let hz = stats.notch_hz.iter().find(|h| live && **h > 0.0);
                live_text(ui, hz.map(|hz| format!("cutting {hz:.0} Hz")), "cutting 88888 Hz");
            }
        });
        ui.horizontal_wrapped(|ui| {
            let name = ui.checkbox(&mut s.notch, "Manual notch").on_hover_text(TIP_NOTCH).id;
            if s.notch {
                ui.add(egui::DragValue::new(&mut s.notch_hz).range(20.0..=20000.0).speed(5.0).fixed_decimals(0).suffix(" Hz"))
                    .on_hover_text("Drag, or type the exact frequency in Hz (20 to 20000).")
                    .labelled_by(name);
                percent(ui, &mut s.notch_width, "width ", name);
            }
        });
        ui.checkbox(&mut s.sub_hp, "Remove CTCSS/DCS tone").on_hover_text(TIP_SUB);
        ui.horizontal_wrapped(|ui| {
            let name = ui.checkbox(&mut s.level, "Leveller").on_hover_text(TIP_LEVEL).id;
            if s.level {
                ui.spacing_mut().slider_width = 60.0;
                percent(ui, &mut s.level_amount, "balance ", name);
                slider(ui, &mut s.level_target_db, -30.0..=-10.0, name, |v| format!("target {v:.0} dB"));
            }
        });
        if s.level {
            ui.indent("cleanup_level_hold", |ui| {
                ui.checkbox(&mut s.level_hold, "Do not boost the noise between transmissions");
            });
        }
        ui.horizontal_wrapped(|ui| {
            let name = ui.checkbox(&mut s.gate, "Silence gate").on_hover_text(TIP_GATE).id;
            if s.gate {
                slider(ui, &mut s.gate_offset_db, 3.0..=24.0, name, |v| format!("opens {v:.0} dB above noise"));
                live_text(ui, (live && !stats.gate_open).then(|| "muted".to_owned()), "muted");
            }
        });
        ui.horizontal_wrapped(|ui| {
            let name = ui.checkbox(&mut s.voice, "Voice emphasis").on_hover_text(TIP_VOICE).id;
            if s.voice {
                percent(ui, &mut s.voice_amount, "", name);
            }
        });
        ui.horizontal_wrapped(|ui| {
            let name = ui.checkbox(&mut s.deess, "De-esser").on_hover_text("Softens sharp S sounds.").id;
            if s.deess {
                percent(ui, &mut s.deess_amount, "", name);
            }
        });
    });
    ui.separator();
    ui.checkbox(&mut s.rec_cleaned, "Record the cleaned sound").on_hover_text(TIP_REC);
    if s.rec_cleaned {
        ui.indent("cleanup_skip_silence", |ui| {
            ui.checkbox(&mut s.skip_silence, "Skip silence in the recording")
                .on_hover_text("Nothing is recorded while the silence gate holds the sound off.");
        });
    }
    crate::widgets::phone_bar::small_button(ui, "Reset to the preset").on_hover_text("The preset of this kind of mode. The On switch stays as it is.").clicked()
}
