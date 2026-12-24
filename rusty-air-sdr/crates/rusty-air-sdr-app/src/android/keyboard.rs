// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The screen keyboard.
//!
//! winit asks Android for the keyboard as a request that the keyboard may refuse, and on its side a keyboard refuses it
//! for an app that does not say that it draws its own text field: the keyboard would then cover the whole screen. So
//! here `MainActivity.keyboard` asks in the name of a view that says so. It does this upright too: winit asks in the
//! name of the window, and Android ignores that once another view has had the keyboard.

use super::usb::with_env;
use egui::Ui;
use jni::objects::JValue;
use jni::{jni_sig, jni_str};

/// Watches the text fields of egui.
#[derive(Default)]
pub(crate) struct Keyboard {
    /// `MainActivity.keyboard(true)` was the last call.
    shown: bool,
}

impl egui::Plugin for Keyboard {
    fn debug_name(&self) -> &'static str {
        "android keyboard"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        // the user closed the keyboard and left the app: the field is left too, else winit asks for the keyboard at the
        // return, and Android 10 shows it
        if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(_)))) && closed() {
            if let Some(field) = ui.memory(|m| m.focused()) {
                ui.memory_mut(|m| m.surrender_focus(field));
            }
            ui.output_mut(|o| o.ime = None);
        }
        let typing = ui.output(|o| o.ime.is_some());
        let now = ui.input(|i| i.time);
        if typing {
            ui.data_mut(|d| d.insert_temp(typing_id(), now));
        }
        // a tap into the field shows it again after the user has closed it
        let tap = ui.input(|i| i.pointer.any_click());
        if typing && (tap || !self.shown) {
            self.shown = true;
            call(true);
        } else if !typing && self.shown {
            self.shown = false;
            call(false);
        }
    }
}

fn typing_id() -> egui::Id {
    egui::Id::unique("android-typing")
}

/// The phone is upright and a text field has the keyboard, or had it a moment ago (it needs time to go away).
pub(super) fn upright_typing(ctx: &egui::Context) -> bool {
    let size = ctx.viewport_rect().size();
    let now = ctx.input(|i| i.time);
    size.y > size.x && ctx.data(|d| d.get_temp::<f64>(typing_id())).is_some_and(|t| now - t < 2.0)
}

/// `MainActivity.takeClosed()`: the user left the app without a keyboard while a field was active.
fn closed() -> bool {
    with_env(|env, activity| env.call_method(activity, jni_str!("takeClosed"), jni_sig!("()Z"), &[])?.z()).unwrap_or(false)
}

fn call(on: bool) {
    let r = with_env(|env, activity| env.call_method(activity, jni_str!("keyboard"), jni_sig!("(Z)V"), &[JValue::Bool(on)])?.v());
    if let Err(e) = r {
        log::warn!("keyboard: {e}");
    }
}
