// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The mode picker: a drop-down of every registered mode under its group
//! heading, with a search box (name, id, blurb, group and search words);
//! and the mode tree of the left panel (groups with counts, as the C++
//! app's mode browser).

use crate::widgets::decodes::group_color;
use crate::widgets::inline_list::{inline_list, name_box, rows};
use crate::widgets::phone_bar::is_touch;
use egui::{PopupCloseBehavior, RichText, Ui};
use rusty_air_sdr_core::ModeId;
use rusty_air_sdr_modes::{ModeDef, registry};

/// Most rows shown at once (the list scrolls).
const LIST_HEIGHT: f32 = 420.0;

/// The modes that match `query`, grouped, in group order. With
/// `need_generator`, only modes with a test signal.
pub fn matching(query: &str, need_generator: bool) -> Vec<(&'static str, Vec<&'static ModeDef>)> {
    registry::by_group()
        .into_iter()
        .filter_map(|(g, v)| {
            let v: Vec<_> = v.into_iter().filter(|d| (!need_generator || d.generator.is_some()) && d.info.matches(query)).collect();
            (!v.is_empty()).then_some((g, v))
        })
        .collect()
}

/// A drop-down that sets `mode`. `search` is the text of the search box (kept
/// by the caller between frames). Returns true when the mode changed.
pub fn mode_picker(ui: &mut Ui, salt: &str, mode: &mut ModeId, search: &mut String, need_generator: bool) -> bool {
    let before = *mode;
    let selected = registry::name(*mode);
    let resp = egui::ComboBox::from_id_salt(salt)
        .selected_text(selected)
        .width(150.0)
        .height(LIST_HEIGHT + 40.0)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.set_min_width(300.0);
            let focus = search.is_empty();
            if mode_list(ui, salt, mode, search, need_generator, LIST_HEIGHT, focus, false) {
                ui.close();
            }
        })
        .response;
    name_box(ui, &resp, "Mode", selected);
    *mode != before
}

/// The search box and the modes that match, at most `height` high. `focus`: the search box takes the keyboard.
/// `opened`: the list was opened now, so the selected mode comes into view. True when the user picked a mode (also the one that was selected).
#[allow(clippy::too_many_arguments)]
fn mode_list(ui: &mut Ui, salt: &str, mode: &mut ModeId, search: &mut String, need_generator: bool, height: f32, focus: bool, opened: bool) -> bool {
    let dark = ui.visuals().dark_mode;
    let mut picked = false;
    let edit = egui::TextEdit::singleline(search).id_salt((salt, "search")).hint_text("Search modes").desired_width(f32::INFINITY);
    let r = ui.add(edit.min_size(egui::vec2(0.0, ui.spacing().interact_size.y)).align(egui::Align2::LEFT_CENTER));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search modes"));
    if focus && !r.has_focus() {
        r.request_focus();
    }
    ui.separator();
    let groups = matching(search, need_generator);
    egui::ScrollArea::vertical().id_salt((salt, "list")).max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        rows(ui, |ui| {
            if groups.is_empty() {
                ui.weak("No mode matches");
            }
            for (group, defs) in groups {
                ui.label(RichText::new(group.to_uppercase()).small().strong().color(group_color(group, dark)));
                for d in defs {
                    let r =
                        ui.selectable_label(*mode == d.info.id, d.info.name).on_hover_text(format!("{}\nid: {}", d.info.blurb, d.info.id));
                    if opened && *mode == d.info.id {
                        r.scroll_to_me(Some(egui::Align::Center));
                    }
                    if r.clicked() {
                        *mode = d.info.id;
                        picked = true;
                    }
                }
            }
        });
    });
    if picked {
        search.clear();
    }
    picked
}

/// The height that [`mode_picker_inline`] adds around its list of modes: the frame, the search box and the line.
pub fn around_inline(ui: &Ui) -> f32 {
    let s = ui.spacing();
    egui::Frame::group(ui.style()).total_margin().sum().y + s.interact_size.y + 6.0 + 3.0 * s.item_spacing.y
}

/// [`mode_picker`] for use inside a pop-up ([`super::inline_list`]), with a list of at most `height`. `open` is kept by
/// the caller between frames.
pub fn mode_picker_inline(ui: &mut Ui, salt: &str, mode: &mut ModeId, search: &mut String, open: &mut bool, height: f32) -> bool {
    let before = *mode;
    let selected = registry::name(*mode);
    inline_list(ui, "Mode", selected, open, |ui, opened| {
        if opened {
            search.clear();
        }
        let touch = is_touch(ui);
        // no focus on a phone: the keyboard of the screen would cover the list
        mode_list(ui, salt, mode, search, false, height, opened && !touch, opened)
    });
    *mode != before
}

/// The switch over the mode tree: does picking a mode tune the radio to the
/// usual frequency of the mode?
pub fn tune_toggle(ui: &mut Ui, on: &mut bool) {
    ui.checkbox(on, "Tune to the mode's frequency").on_hover_text(
        "On: picking a mode tunes the radio to the usual frequency of that mode.\n\
         Off: the frequency stays where it is.\n\
         Hold Shift while you pick a mode to do the opposite once.\n\
         A file and the test signal keep their own frequency.",
    );
}

/// The searchable tree of modes: one collapsible row per group with its
/// count, and the modes with their blurbs. A search opens every group that
/// has a match; the group of the selected mode is open at first. Returns
/// true when the user picked another mode.
/// `main`: the tree is what the user opened, not a part of a longer panel.
pub fn mode_tree(ui: &mut Ui, mode: &mut ModeId, search: &mut String, main: bool) -> bool {
    let before = *mode;
    let dark = ui.visuals().dark_mode;
    ui.add(
        egui::TextEdit::singleline(search)
            .id_salt("mode-tree-search")
            .hint_text("search modes (FT8, LoRa, APRS, TETRA...)")
            .desired_width(f32::INFINITY),
    )
    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search modes"));
    let groups = matching(search, false);
    if groups.is_empty() {
        ui.weak("No mode matches");
    }
    let searching = !search.trim().is_empty();
    let selected_group = registry::info(*mode).map(|i| i.group);
    // the mode changed at another place (a scan, a memory, the menu): open
    // its group and bring its row into view
    let seen = egui::Id::unique(("mode-tree-seen", main));
    let moved = ui.data_mut(|d| {
        let old = d.get_temp::<ModeId>(seen);
        d.insert_temp(seen, *mode);
        old.is_some_and(|old| old != *mode)
    });
    let reveal = moved && (main || !ui.data_mut(|d| d.remove_temp::<bool>(other_receiver_id())).is_some_and(|b| b));
    for (group, defs) in groups {
        let title = RichText::new(format!("{group}  {}", defs.len())).color(group_color(group, dark));
        let mut header = egui::CollapsingHeader::new(title).id_salt(("mode-tree-group", group)).default_open(selected_group == Some(group));
        if searching || (moved && selected_group == Some(group)) {
            header = header.open(Some(true));
        }
        header.show(ui, |ui| {
            for d in defs {
                let b = egui::Button::selectable(*mode == d.info.id, d.info.name)
                    .right_text(RichText::new(short(d.info.blurb, 34)).weak().small())
                    .min_size(egui::vec2(ui.available_width(), 0.0));
                let r = ui.add(b).on_hover_text(format!("{}\n{}\nid: {}", d.info.name, d.info.blurb, d.info.id));
                if reveal && *mode == d.info.id {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
                if r.clicked() {
                    *mode = d.info.id;
                    ui.data_mut(|data| data.insert_temp(seen, *mode));
                }
            }
        });
    }
    *mode != before
}

fn other_receiver_id() -> egui::Id {
    egui::Id::unique("mode-tree-other-receiver")
}

/// Another receiver is shown now. Its mode is no change of the mode: a panel with the tree in it does not scroll to it.
pub fn other_receiver(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(other_receiver_id(), true));
}

/// The first `max` characters of `text`, with "..." when it was cut.
fn short(text: &str, max: usize) -> String {
    let first_line = text.lines().next().unwrap_or("");
    if first_line.chars().count() <= max {
        first_line.to_owned()
    } else {
        let mut t: String = first_line.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tetra_is_in_two_way_radio() {
        let groups = matching("", false);
        let (_, radio) = groups.iter().find(|(g, _)| *g == "Two-way Radio").expect("the Two-way Radio group");
        assert!(radio.iter().any(|d| d.info.id.0 == "tetra"));
        // the group is listed once (the registry is sorted by group)
        assert_eq!(groups.iter().filter(|(g, _)| *g == "Two-way Radio").count(), 1);
        let found = matching("tetra", false);
        assert!(found.iter().any(|(g, v)| *g == "Two-way Radio" && v.iter().any(|d| d.info.id.0 == "tetra")));
    }

    #[test]
    fn short_blurbs() {
        assert_eq!(short("abc", 5), "abc");
        assert_eq!(short("abcdef", 4), "abc…");
        assert_eq!(short("one\ntwo", 10), "one");
    }

    #[test]
    fn search_finds_by_name_id_blurb_and_keys() {
        let ids = |q: &str| -> Vec<&str> { matching(q, false).into_iter().flat_map(|(_, v)| v.into_iter().map(|d| d.info.id.0)).collect() };
        assert_eq!(ids("").len(), registry::all().len());
        assert!(ids("ads-b").contains(&"adsb"));
        assert!(ids("pocsag").contains(&"pocsag"));
        assert!(ids("ship").contains(&"ais"));
        assert!(ids("ssb").contains(&"usb") && ids("ssb").contains(&"lsb"));
        assert!(ids("zzzz-nothing").is_empty());
    }

    #[test]
    fn the_names_of_other_programs_find_the_fm_modes() {
        let ids = |q: &str| -> Vec<&str> { matching(q, false).into_iter().flat_map(|(_, v)| v.into_iter().map(|d| d.info.id.0)).collect() };
        assert!(ids("WBFM").contains(&"fm") && ids(" wfm ").contains(&"fm"), "{:?}", ids("WBFM"));
        assert!(ids("NBFM").contains(&"nfm"));
    }

    #[test]
    #[cfg(feature = "all")]
    fn dvb_t_and_t2_are_named_and_found() {
        // the TV group opens with DVB-T / DVB-T2, named so it is not lost among DVB-C, DVB-S and DVB-SH
        let groups = matching("", false);
        let (_, tv) = groups.iter().find(|(g, _)| *g == "TV").expect("the TV group");
        assert_eq!(tv[0].info.id.0, "dvb");
        assert!(tv[0].info.name.contains("DVB-T") && tv[0].info.name.contains("DVB-T2"));
        for q in ["dvb-t", "DVB-T2", "dvbt", "dvb t2", "terrestrial", "t2"] {
            let found: Vec<&str> = matching(q, false).into_iter().flat_map(|(_, v)| v.into_iter().map(|d| d.info.id.0)).collect();
            assert!(found.contains(&"dvb"), "{q:?} finds DVB-T / DVB-T2, got {found:?}");
        }
    }
}
