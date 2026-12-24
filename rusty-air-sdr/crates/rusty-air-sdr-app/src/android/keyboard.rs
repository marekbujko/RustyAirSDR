// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The screen keyboard of a phone on its side.
//!
//! winit asks Android for the keyboard as a request that the keyboard may refuse, and on its side a keyboard refuses it
//! for an app that does not say that it draws its own text field: the keyboard would then cover the whole screen. So
//! here `MainActivity.keyboard` asks in the name of a view that says so. Upright, winit's request is enough.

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
        let typing = ui.output(|o| o.ime.is_some());
        ui.data_mut(|d| d.insert_temp(typing_id(), typing));
        let size = ui.ctx().viewport_rect().size();
        // a tap into the field shows it again after the user has closed it
        let tap = ui.input(|i| i.pointer.any_click());
        if typing && size.x > size.y && (tap || !self.shown) {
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

/// A text field had the keyboard in the last frame, and the phone is upright.
pub(super) fn upright_typing(ctx: &egui::Context) -> bool {
    let size = ctx.viewport_rect().size();
    size.y > size.x && ctx.data(|d| d.get_temp(typing_id())).unwrap_or(false)
}

fn call(on: bool) {
    let r = with_env(|env, activity| env.call_method(activity, jni_str!("keyboard"), jni_sig!("(Z)V"), &[JValue::Bool(on)])?.v());
    if let Err(e) = r {
        log::warn!("keyboard: {e}");
    }
}
