// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The mode picker: a drop-down of every registered mode under its group
//! heading, with a search box (name, id, blurb, group and search words);
//! and the mode tree of the left panel (groups with counts, as the C++
//! app's mode browser).

use crate::widgets::decodes::group_color;
use crate::widgets::fav_modes;
use crate::widgets::inline_list::{inline_list, name_box};
use crate::widgets::phone_bar::{is_touch, touch_sized};
use crate::widgets::sheet;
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
    let touch = is_touch(ui) || sheet::area(ui.ctx()).is_some();
    let resp = egui::ComboBox::from_id_salt(salt)
        .selected_text(selected)
        .width(150.0)
        .height(LIST_HEIGHT + 40.0)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            ui.set_min_width(300.0);
            if touch {
                touch_sized(ui);
            }
            if mode_list(ui, salt, mode, search, need_generator, LIST_HEIGHT, touch, false) {
                ui.close();
            }
        })
        .response;
    name_box(ui, &resp, "Mode", selected);
    *mode != before
}

/// The search box and the modes that match, at most `height` high. `touch`: the phone layout, where a list that
/// opens does not take the focus: the keyboard of the screen would cover it.
/// `opened`: the list was opened now, so the selected mode comes into view (a list with favourites opens at them). True when the user picked a mode (also the one that was selected).
#[allow(clippy::too_many_arguments)]
fn mode_list(ui: &mut Ui, salt: &str, mode: &mut ModeId, search: &mut String, need_generator: bool, height: f32, touch: bool, opened: bool) -> bool {
    let dark = ui.visuals().dark_mode;
    let mut picked = false;
    let fav_id = egui::Id::unique(("mode-list-favourites", salt));
    let first = FavPart::opens(ui, fav_id);
    if first {
        search.clear();
    }
    let edit = egui::TextEdit::singleline(search).id_salt((salt, "search")).hint_text("Search modes").desired_width(f32::INFINITY);
    let r = ui.add(edit.min_size(egui::vec2(0.0, ui.spacing().interact_size.y)).align(egui::Align2::LEFT_CENTER));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search modes"));
    if first && !touch {
        r.request_focus();
    }
    ui.separator();
    let groups = matching(search, need_generator);
    let mut part = FavPart::new(ui, fav_id, search);
    part.rows.retain(|d| !need_generator || d.generator.is_some());
    egui::ScrollArea::vertical().id_salt((salt, "list")).max_height(height).auto_shrink([false, true]).show(ui, |ui| {
        if groups.is_empty() {
            ui.weak("No mode matches");
        }
        let at_favs = !part.rows.is_empty();
        let mut rows = |ui: &mut Ui, defs: Vec<&'static ModeDef>, fav: bool| {
            let mut starred = false;
            for d in defs {
                let (r, s) = starred_row(ui, d, fav_id, fav, |ui| {
                    // the whole row takes the click
                    let b = egui::Button::selectable(*mode == d.info.id, d.info.name).right_text("");
                    let r = ui.add(b.min_size(egui::vec2(ui.available_width(), 0.0)));
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *mode == d.info.id, d.info.name));
                    r
                });
                starred |= s;
                let r = r.on_hover_text(format!("{}\nid: {}", d.info.blurb, d.info.id));
                if opened && *mode == d.info.id && !at_favs {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
                if r.clicked() {
                    *mode = d.info.id;
                    picked = true;
                }
            }
            starred
        };
        part.begin(ui, true);
        if at_favs {
            ui.label(RichText::new("FAVOURITES").small().strong());
            rows(ui, std::mem::take(&mut part.rows), true);
        }
        part.above(ui);
        let mut starred = false;
        for (group, defs) in groups {
            ui.label(RichText::new(group.to_uppercase()).small().strong().color(group_color(group, dark)));
            starred |= rows(ui, defs, false);
        }
        part.end(ui, starred, picked);
    });
    if picked {
        search.clear();
    }
    picked
}

/// The star of `d` and then its row. A favourite is in the list twice: `fav` is its row among the favourites. `list`: the
/// favourites of the list that it is in.
/// Returns the response of the row, and if the star was pressed.
fn starred_row(ui: &mut Ui, d: &ModeDef, list: egui::Id, fav: bool, row: impl FnOnce(&mut Ui) -> egui::Response) -> (egui::Response, bool) {
    ui.push_id((d.info.id.0, fav), |ui| {
        ui.horizontal(|ui| {
            // a long name wraps, as it does without the star
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            let starred = fav_modes::star(ui, d, list);
            (row(ui), starred)
        })
        .inner
    })
    .inner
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
        let touch = is_touch(ui);
        mode_list(ui, salt, mode, search, false, height, touch, opened)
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
/// has a match; the group of the selected mode is open at first. The
/// favourites are above the groups, and not there while a search lists them
/// with the others. Returns true when the user picked another mode.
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
    let fav_id = egui::Id::unique(("mode-tree-favourites", main));
    let row = |ui: &mut Ui, mode: &mut ModeId, d: &'static ModeDef, fav: bool, reveal: bool| -> bool {
        let (r, starred) = starred_row(ui, d, fav_id, fav, |ui| {
            // without a right text the name would be in the middle
            let blurb = blurb_beside(ui, d).unwrap_or_default();
            let b = egui::Button::selectable(*mode == d.info.id, d.info.name).right_text(blurb).min_size(egui::vec2(ui.available_width(), 0.0));
            ui.add(b).on_hover_text(format!("{}\n{}\nid: {}", d.info.name, d.info.blurb, d.info.id))
        });
        if reveal && *mode == d.info.id {
            r.scroll_to_me(Some(egui::Align::Center));
        }
        if r.clicked() {
            *mode = d.info.id;
            ui.data_mut(|data| data.insert_temp(seen, *mode));
        }
        starred
    };
    let mut part = FavPart::new(ui, fav_id, search);
    part.begin(ui, main);
    // the mode has a row in the open favourites: no need to look for it in its group
    let mut in_favs = main && part.opened && !part.rows.is_empty();
    let reveal = reveal && !in_favs;
    if !searching {
        if part.rows.is_empty() {
            ui.weak("Press the star of a mode to keep it here, at the top.");
        } else {
            let count = part.rows.iter().filter(|d| fav_modes::is_favourite(ui.ctx(), d.info.id)).count();
            let title = if count > 0 { format!("Favourites  {count}") } else { "Favourites".to_owned() };
            egui::CollapsingHeader::new(RichText::new(title).strong()).id_salt("mode-tree-favourites").default_open(true).show(ui, |ui| {
                for d in std::mem::take(&mut part.rows) {
                    in_favs |= *mode == d.info.id;
                    row(ui, mode, d, true, reveal);
                }
            });
        }
    }
    part.above(ui);
    let mut starred = false;
    for (group, defs) in groups {
        let title = RichText::new(format!("{group}  {}", defs.len())).color(group_color(group, dark));
        let mut header = egui::CollapsingHeader::new(title).id_salt(("mode-tree-group", group)).default_open(selected_group == Some(group));
        if searching || (moved && !in_favs && selected_group == Some(group)) {
            header = header.open(Some(true));
        }
        header.show(ui, |ui| {
            for d in defs {
                starred |= row(ui, mode, d, false, reveal && !in_favs);
            }
        });
    }
    part.end(ui, starred, *mode != before);
    *mode != before
}

/// The favourites above the groups of a list of modes.
struct FavPart {
    id: egui::Id,
    /// The modes with a row there (none while a search lists them with the others).
    rows: Vec<&'static ModeDef>,
    /// The list was not on the screen in the last frame.
    opened: bool,
    searching: bool,
    top: f32,
}

/// What a [`FavPart`] knows of the last frame: its number, the height, and if a star pressed below changed the height.
type FavSeen = (u64, f32, bool);

impl FavPart {
    /// The list was not on the screen in the last frame.
    fn opens(ui: &Ui, id: egui::Id) -> bool {
        let now = ui.ctx().cumulative_frame_nr();
        ui.data(|d| d.get_temp::<FavSeen>(id)).is_none_or(|l| now > l.0 + 1)
    }

    fn new(ui: &Ui, id: egui::Id, search: &str) -> FavPart {
        let opened = Self::opens(ui, id);
        let searching = !search.trim().is_empty();
        if opened || searching {
            fav_modes::drop_removed(ui.ctx(), id);
        }
        let rows = if searching { Vec::new() } else { fav_modes::rows(ui.ctx(), Some(id)) };
        FavPart { id, rows, opened, searching, top: 0.0 }
    }

    /// Before the first row. `to_top`: a list that opens shows its favourites, not the place where it was left.
    fn begin(&mut self, ui: &mut Ui, to_top: bool) {
        self.top = ui.cursor().top();
        if to_top && self.opened && !self.rows.is_empty() {
            ui.scroll_with_delta_animation(egui::vec2(0.0, 1e6), egui::style::ScrollAnimation::none());
        }
    }

    /// After the favourites. A star pressed in a group makes them longer or shorter: the list scrolls by as much, so
    /// the next click or tap is on the row that is under the pointer.
    fn above(&mut self, ui: &mut Ui) {
        let height = ui.cursor().top() - self.top;
        let (_, old, changed) = ui.data(|d| d.get_temp::<FavSeen>(self.id)).unwrap_or_default();
        if changed && !self.searching && !self.opened && old != height {
            ui.scroll_with_delta_animation(egui::vec2(0.0, old - height), egui::style::ScrollAnimation::none());
            ui.ctx().request_discard("the favourite modes changed");
        }
        let now = ui.ctx().cumulative_frame_nr();
        ui.data_mut(|d| d.insert_temp::<FavSeen>(self.id, (now, height, false)));
    }

    /// After the last row. `starred`: a star in a group was pressed. `picked`: the user picked a mode, and needs the
    /// rows of the removed favourites no more. Until then they stay: rows that move under the pointer are clicked in
    /// error.
    fn end(self, ui: &Ui, starred: bool, picked: bool) {
        let gone = picked && fav_modes::drop_removed(ui.ctx(), self.id);
        if starred || gone {
            ui.data_mut(|d| d.get_temp_mut_or_default::<FavSeen>(self.id).2 = true);
            ui.ctx().request_repaint();
        }
    }
}

/// The blurb at the end of a row, as much of it as the whole name leaves room for.
fn blurb_beside(ui: &Ui, d: &ModeDef) -> Option<RichText> {
    let small = |t: &str| RichText::new(t).weak().small();
    let width = |t: RichText| egui::WidgetText::from(t).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button).size().x;
    let text = short(d.info.blurb, 34);
    let room = ui.available_width() - 2.0 * ui.spacing().button_padding.x - width(RichText::new(d.info.name)) - 16.0;
    let full = width(small(&text));
    if full <= room {
        return Some(small(&text));
    }
    let fits = (text.chars().count() as f32 * (room / full).max(0.0)) as usize;
    (fits >= 9).then(|| small(&short(d.info.blurb, fits - 1)))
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
