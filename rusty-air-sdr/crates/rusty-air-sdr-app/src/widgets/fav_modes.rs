// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The favourite modes: a star beside each mode in the lists of modes, and
//! the starred ones at the top of these lists. All receivers have the same
//! favourites, and a profile does not change them, so they are not a part of
//! [`crate::settings::Settings`]: the context of egui holds them while the
//! app runs, and [`crate::receivers`] loads and saves them.

use crate::widgets::toolbar::paint_star;
use egui::{Context, Id, Sense, Ui, WidgetInfo, vec2};
use rusty_air_sdr_core::ModeId;
use rusty_air_sdr_modes::{ModeDef, registry};
use std::sync::Arc;

/// The storage key.
const KEY: &str = "rusty-air-sdr-favourite-modes";

fn id() -> Id {
    Id::unique("favourite-modes")
}

/// The favourites, the oldest first: a new one does not move the others.
fn all(ctx: &Context) -> Arc<Vec<ModeId>> {
    ctx.data(|d| d.get_temp(id())).unwrap_or_default()
}

pub fn is_favourite(ctx: &Context, mode: ModeId) -> bool {
    all(ctx).contains(&mode)
}

pub fn set_favourite(ctx: &Context, mode: ModeId, on: bool) {
    let mut v = (*all(ctx)).clone();
    v.retain(|m| *m != mode);
    if on {
        v.push(mode);
    }
    ctx.data_mut(|d| d.insert_temp(id(), Arc::new(v)));
}

/// The favourites that this start of the app has. A mode of a plugin that is
/// not there now stays a favourite and comes back with the plugin.
pub fn favourites(ctx: &Context) -> Vec<&'static ModeDef> {
    all(ctx).iter().filter_map(|m| registry::get(*m)).collect()
}

pub fn load(ctx: &Context, storage: &dyn eframe::Storage) {
    for m in eframe::get_value::<Vec<ModeId>>(storage, KEY).unwrap_or_default() {
        // a mode can have a new id since the save
        set_favourite(ctx, registry::lookup(m.0).map_or(m, |d| d.info.id), true);
    }
}

pub fn save(ctx: &Context, storage: &mut dyn eframe::Storage) {
    eframe::set_value(storage, KEY, &*all(ctx));
}

/// The star before a mode in a list. True when the user pressed it.
pub fn star(ui: &mut Ui, def: &ModeDef) -> bool {
    let on = is_favourite(ui.ctx(), def.info.id);
    let h = ui.spacing().interact_size.y;
    let (rect, resp) = ui.allocate_exact_size(vec2(h.max(22.0), h), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, format!("Favourite: {}", def.info.name)));
    if ui.is_rect_visible(rect) {
        let v = ui.style().interact(&resp);
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(rect, v.corner_radius, v.weak_bg_fill);
        }
        let line = if resp.hovered() { v.fg_stroke.color } else { ui.visuals().weak_text_color() };
        paint_star(ui, rect.center(), (h * 0.36).min(10.0), on, line);
    }
    let clicked = resp.clicked();
    resp.on_hover_text(if on { "Remove from the favourites" } else { "Add to the favourites at the top of the list" });
    if clicked {
        set_favourite(ui.ctx(), def.info.id, !on);
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Mem(std::collections::HashMap<String, String>);
    impl eframe::Storage for Mem {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn favourites_keep_their_order_and_come_back_after_a_restart() {
        let (nfm, am) = (ModeId("nfm"), ModeId("am"));
        // a plugin that is not there now
        let gone = ModeId("no-such-plugin-mode");
        let ctx = Context::default();
        for m in [nfm, gone, am, nfm] {
            set_favourite(&ctx, m, true);
        }
        assert_eq!(*all(&ctx), [gone, am, nfm]);
        let mut mem = Mem::default();
        save(&ctx, &mut mem);
        let next = Context::default();
        assert!(favourites(&next).is_empty());
        load(&next, &mem);
        assert_eq!(*all(&next), [gone, am, nfm]);
        assert_eq!(favourites(&next).iter().map(|d| d.info.id).collect::<Vec<_>>(), [am, nfm]);
        set_favourite(&next, am, false);
        assert!(!is_favourite(&next, am) && is_favourite(&next, nfm));
    }
}
