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

/// A favourite, or (with the id of a list) one that was removed in the favourites of that list: its row stays there
/// with an empty star until a mode is picked or the list opens again, so a second press takes the removal back and
/// hits no other mode.
type Entry = (ModeId, Option<Id>);

/// The entries, the oldest first: a new one does not move the others.
fn all(ctx: &Context) -> Arc<Vec<Entry>> {
    ctx.data(|d| d.get_temp(id())).unwrap_or_default()
}

fn change(ctx: &Context, f: impl FnOnce(&mut Vec<Entry>)) {
    let mut v = (*all(ctx)).clone();
    f(&mut v);
    ctx.data_mut(|d| d.insert_temp(id(), Arc::new(v)));
}

pub fn is_favourite(ctx: &Context, mode: ModeId) -> bool {
    all(ctx).contains(&(mode, None))
}

/// `list`: the press was in the favourites of this list, where a removed mode keeps its row.
fn set(ctx: &Context, mode: ModeId, on: bool, list: Option<Id>) {
    change(ctx, |v| match v.iter().position(|e| e.0 == mode) {
        Some(i) if on || list.is_some() => v[i].1 = if on { None } else { list },
        Some(i) => drop(v.remove(i)),
        None if on => v.push((mode, None)),
        None => {}
    });
}

pub fn set_favourite(ctx: &Context, mode: ModeId, on: bool) {
    set(ctx, mode, on, None);
}

/// The favourites that this start of the app has. A mode of a plugin that is
/// not there now stays a favourite and comes back with the plugin.
pub fn favourites(ctx: &Context) -> Vec<&'static ModeDef> {
    rows(ctx, None)
}

/// The favourites, and the removed ones that still have a row in `list`.
pub fn rows(ctx: &Context, list: Option<Id>) -> Vec<&'static ModeDef> {
    all(ctx).iter().filter(|e| e.1.is_none() || e.1 == list).filter_map(|e| registry::get(e.0)).collect()
}

/// The rows of removed modes in `list` go. True when there were any.
pub fn drop_removed(ctx: &Context, list: Id) -> bool {
    let any = all(ctx).iter().any(|e| e.1 == Some(list));
    if any {
        change(ctx, |v| v.retain(|e| e.1 != Some(list)));
    }
    any
}

pub fn load(ctx: &Context, storage: &dyn eframe::Storage) {
    let Some(text) = storage.get_string(KEY) else { return };
    let values = ron::from_str::<Vec<ron::Value>>(&text).unwrap_or_else(|e| {
        log::warn!("the favourite modes did not read: {e}");
        Vec::new()
    });
    for v in values {
        match v {
            // a mode can have a new id since the save
            ron::Value::String(m) => set_favourite(ctx, registry::lookup(&m).map_or_else(|| ModeId::intern(&m), |d| d.info.id), true),
            v => log::warn!("a favourite mode did not read: {v:?}"),
        }
    }
}

pub fn save(ctx: &Context, storage: &mut dyn eframe::Storage) {
    let v: Vec<ModeId> = all(ctx).iter().filter(|e| e.1.is_none()).map(|e| e.0).collect();
    eframe::set_value(storage, KEY, &v);
}

/// The star before a mode. `list`: the row is among the favourites of this list. True when the user pressed it.
pub fn star(ui: &mut Ui, def: &ModeDef, list: Option<Id>) -> bool {
    let on = is_favourite(ui.ctx(), def.info.id);
    let h = ui.spacing().interact_size.y;
    let (rect, resp) = ui.allocate_exact_size(vec2(h.max(22.0), h), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, on, format!("Favourite: {}", def.info.name)));
    if ui.is_rect_visible(rect) {
        let v = ui.style().interact(&resp);
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(rect, v.corner_radius, v.weak_bg_fill);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(rect, v.corner_radius, v.bg_stroke, egui::StrokeKind::Inside);
        }
        let line = if resp.hovered() { v.fg_stroke.color } else { ui.visuals().weak_text_color() };
        paint_star(ui, rect.center(), (h * 0.36).min(10.0), on, line);
    }
    let clicked = resp.clicked();
    resp.on_hover_text(if on { "Remove from the favourites" } else { "Add to the favourites at the top of the list" });
    if clicked {
        set(ui.ctx(), def.info.id, !on, list);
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

    fn ids(ctx: &Context) -> Vec<&'static str> {
        all(ctx).iter().filter(|e| e.1.is_none()).map(|e| e.0.0).collect()
    }

    #[test]
    fn favourites_keep_their_order_and_come_back_after_a_restart() {
        let ctx = Context::default();
        // the second is of a plugin that is not there now
        for m in ["nfm", "no-such-plugin-mode", "am", "nfm"] {
            set_favourite(&ctx, ModeId(m), true);
        }
        assert_eq!(ids(&ctx), ["nfm", "no-such-plugin-mode", "am"]);
        let mut mem = Mem::default();
        save(&ctx, &mut mem);
        let next = Context::default();
        load(&next, &mem);
        assert_eq!(ids(&next), ["nfm", "no-such-plugin-mode", "am"]);
        assert_eq!(favourites(&next).iter().map(|d| d.info.id.0).collect::<Vec<_>>(), ["nfm", "am"]);
        set_favourite(&next, ModeId("nfm"), false);
        assert_eq!(ids(&next), ["no-such-plugin-mode", "am"]);
    }

    #[test]
    fn a_removed_favourite_keeps_its_row_only_in_the_list_where_it_was_removed() {
        let ctx = Context::default();
        let (here, there) = (Id::unique("here"), Id::unique("there"));
        for m in ["nfm", "am"] {
            set_favourite(&ctx, ModeId(m), true);
        }
        set(&ctx, ModeId("nfm"), false, Some(here));
        assert!(!is_favourite(&ctx, ModeId("nfm")));
        assert_eq!((rows(&ctx, Some(here)).len(), rows(&ctx, Some(there)).len(), favourites(&ctx).len()), (2, 1, 1));
        let mut mem = Mem::default();
        save(&ctx, &mut mem);
        assert!(!mem.0[KEY].contains("nfm"));
        // back in its old place
        set(&ctx, ModeId("nfm"), true, Some(here));
        assert_eq!(ids(&ctx), ["nfm", "am"]);
        set(&ctx, ModeId("nfm"), false, Some(here));
        assert!(!drop_removed(&ctx, there) && drop_removed(&ctx, here));
        assert_eq!(all(&ctx).len(), 1);
    }

    #[test]
    fn one_damaged_entry_costs_only_that_entry_and_an_old_id_is_found() {
        let mut mem = Mem::default();
        mem.0.insert(KEY.into(), r#"["NFM",5,"dmr"]"#.into());
        let ctx = Context::default();
        load(&ctx, &mem);
        assert_eq!(ids(&ctx), ["nfm", "dmr"]);
    }
}
