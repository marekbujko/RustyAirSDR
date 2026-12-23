// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The decode table: a bounded log (oldest rows drop first), a text filter,
//! the detail view of the selected row and the JSON-lines export.
//!
//! The table is the view of the newest decodes only. Every decode also goes
//! to the decode history on disk (Data > History, `rusty_air_sdr_store`),
//! which has no row limit; a row that leaves the table is not lost there.

use crate::format::{iso_utc, time_of_day_utc};
use egui::{Align2, Color32, FontId, Rect, Sense, TextStyle, Ui, pos2, vec2};
use crate::widgets::empty::Empty;
use rusty_air_sdr_core::{Decode, ModeId};
use std::collections::{HashMap, VecDeque};

mod colors;
mod export;
#[cfg(test)]
mod tests;

pub use colors::{group_color, mode_color};

/// Rows the table keeps by default (Settings > Decoding sets it).
pub const MAX_ROWS: usize = 50_000;

/// The choices of the row limit. A row takes roughly 1 kB of memory.
pub const ROW_CHOICES: [usize; 4] = [5_000, 50_000, 200_000, 1_000_000];

/// One row of the table. `id` stays the same while the row lives, so the
/// selection survives rows dropping off the front.
#[derive(Debug, Clone)]
pub struct DecodeRow {
    pub id: u64,
    pub decode: Decode,
    pub time: String,
    /// The mode the receiver was in when the decode came: a decode of another mode belongs to it too (the second
    /// mode, Monitor all, a mode that runs several receivers).
    pub heard_in: ModeId,
    /// Lower-case text that the filter searches.
    search: String,
}

#[derive(Debug)]
pub struct DecodeLog {
    rows: VecDeque<DecodeRow>,
    cap: usize,
    next_id: u64,
    /// Rows dropped because the log was full.
    pub dropped: u64,
    /// Rows per `heard_in`.
    counts: HashMap<&'static str, usize>,
}

impl DecodeLog {
    pub fn new(cap: usize) -> Self {
        DecodeLog {
            rows: VecDeque::new(),
            cap: cap.max(1),
            next_id: 1,
            dropped: 0,
            counts: HashMap::new(),
        }
    }

    pub fn cap(&self) -> usize {
        self.cap
    }

    /// A new row limit; the oldest rows go when there are more.
    pub fn set_cap(&mut self, cap: usize) {
        self.cap = cap.max(1);
        if self.rows.len() > self.cap {
            let extra = self.rows.len() - self.cap;
            (0..extra).for_each(|_| self.pop());
        }
    }

    /// The oldest row goes.
    fn pop(&mut self) {
        if let Some(r) = self.rows.pop_front() {
            self.dropped += 1;
            if let Some(n) = self.counts.get_mut(r.heard_in.0) {
                *n -= 1;
            }
        }
    }

    /// The rows that came while the receiver was in `mode`.
    pub fn count_in(&self, mode: ModeId) -> usize {
        self.counts.get(mode.0).copied().unwrap_or(0)
    }

    #[cfg(test)]
    pub fn push(&mut self, decode: Decode) {
        let mode = decode.mode;
        self.push_in(decode, mode);
    }

    /// Add a decode that came while the receiver was in `heard_in`.
    pub fn push_in(&mut self, decode: Decode, heard_in: ModeId) {
        if self.rows.len() >= self.cap {
            self.pop();
        }
        *self.counts.entry(heard_in.0).or_default() += 1;
        let mut search = format!(
            "{} {}",
            rusty_air_sdr_modes::registry::name(decode.mode),
            decode.summary
        );
        for (k, v) in &decode.fields {
            search.push(' ');
            search.push_str(k);
            search.push('=');
            search.push_str(v);
        }
        let row = DecodeRow {
            id: self.next_id,
            time: time_of_day_utc(decode.time),
            heard_in,
            search: search.to_lowercase(),
            decode,
        };
        self.next_id += 1;
        self.rows.push_back(row);
    }

    #[cfg(test)]
    pub fn extend(&mut self, decodes: impl IntoIterator<Item = Decode>) {
        for d in decodes {
            self.push(d);
        }
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.counts.clear();
        self.dropped = 0;
    }

    fn clear_mode(&mut self, mode: ModeId) {
        self.rows.retain(|r| r.heard_in != mode);
        self.counts.remove(mode.0);
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    #[cfg(test)]
    pub fn row(&self, index: usize) -> Option<&DecodeRow> {
        self.rows.get(index)
    }

    pub fn find(&self, id: u64) -> Option<&DecodeRow> {
        // the ids grow, with gaps where the rows of a mode were cleared
        self.rows.get(self.rows.binary_search_by_key(&id, |r| r.id).ok()?)
    }

    /// Indices of the rows that match `filter`, oldest first.
    #[cfg(test)]
    pub fn filtered(&self, filter: &str) -> Vec<usize> {
        let tokens = filter_tokens(filter);
        (0..self.rows.len())
            .filter(|&i| matches(&self.rows[i].search, &tokens))
            .collect()
    }
}

/// Split a filter into lower-case words; every word must match.
pub fn filter_tokens(filter: &str) -> Vec<String> {
    filter.split_whitespace().map(str::to_lowercase).collect()
}

pub fn matches(search: &str, tokens: &[String]) -> bool {
    tokens.iter().all(|t| search.contains(t.as_str()))
}

/// The ids of the rows that match a filter and a mode, kept up to date one new row at
/// a time (a full scan only when the filter changes or the log is cleared).
#[derive(Debug, Default)]
struct Matches {
    filter: String,
    mode: Option<ModeId>,
    /// The id of the next row to look at.
    next: u64,
    ids: VecDeque<u64>,
}

impl Matches {
    fn update(&mut self, log: &DecodeLog, filter: &str, mode: Option<ModeId>) {
        // ids only grow (also over a clear): rows that left are at the front
        if self.filter != filter || self.mode != mode {
            self.filter = filter.to_owned();
            self.mode = mode;
            self.next = 0;
            self.ids.clear();
        }
        let first = log.rows.front().map_or(log.next_id, |r| r.id);
        while self.ids.front().is_some_and(|&id| id < first) {
            self.ids.pop_front();
        }
        let tokens = filter_tokens(filter);
        for r in log.rows.range(log.rows.partition_point(|r| r.id < self.next)..) {
            if mode.is_none_or(|m| r.heard_in == m) && matches(&r.search, &tokens) {
                self.ids.push_back(r.id);
            }
        }
        self.next = log.next_id;
    }
}

/// The panel state: the log, the filter and the selection.
pub struct DecodePanel {
    pub log: DecodeLog,
    pub filter: String,
    pub selected: Option<u64>,
    cache: Matches,
    /// Last export result, shown under the buttons.
    pub message: Option<(String, bool)>,
    /// Set when the user asks to open the decode history (the app opens it).
    pub open_history: bool,
    /// The mode whose rows are shown (None: every row).
    pub mode: Option<ModeId>,
    /// The user's switch "All modes": also the rows of the modes before.
    pub all_modes: bool,
}

impl Default for DecodePanel {
    fn default() -> Self {
        DecodePanel {
            log: DecodeLog::new(MAX_ROWS),
            filter: String::new(),
            selected: None,
            cache: Matches::default(),
            message: None,
            open_history: false,
            mode: None,
            all_modes: false,
        }
    }
}

impl DecodePanel {
    /// The ids of the rows that the filter shows, oldest first.
    fn visible(&mut self) -> &VecDeque<u64> {
        let mode = self.mode.filter(|_| !self.all_modes);
        self.cache.update(&self.log, &self.filter, mode);
        &self.cache.ids
    }

    /// How many rows the tab shows without a filter: the number in its name.
    pub fn count(&self) -> usize {
        match self.mode.filter(|_| !self.all_modes) {
            Some(m) => self.log.count_in(m),
            None => self.log.len(),
        }
    }

    /// Empties the table of every mode ("Clear all").
    pub fn clear_all(&mut self) {
        self.log.clear();
        self.clear();
    }

    /// Empties the list that is shown: the rows of the mode, or every row with "All modes".
    pub fn clear(&mut self) {
        match self.mode.filter(|_| !self.all_modes) {
            Some(m) => self.log.clear_mode(m),
            None => self.log.clear(),
        }
        // rows may have left from the middle
        self.cache = Matches::default();
        self.selected = None;
        self.message = None;
    }

    /// Draw the tab. `empty`: what to say while there is no row.
    pub fn ui(&mut self, ui: &mut Ui, empty: &Empty) {
        let rows = self.count();
        let others = self.log.len() - self.mode.map_or(self.log.len(), |m| self.log.count_in(m));
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.filter).id_salt("decode-filter").hint_text("Filter").desired_width(140.0))
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Filter decodes"));
            if ui.add_enabled(rows > 0, egui::Button::new("Clear")).on_hover_text("Empty this list: the rows shown, not those of other modes. History keeps every decode.").clicked() {
                self.clear();
            }
            ui.add_enabled_ui(rows > 0, |ui| {
                ui.menu_button("Export…", |ui| {
                    ui.weak("The rows shown, as JSON lines");
                    for (text, raw) in [("Decodes", false), ("Decodes with their raw bytes (hex)", true)] {
                        if ui.button(text).clicked() {
                            ui.close();
                            self.export(raw);
                        }
                    }
                });
            });
            if ui.button("History…").on_hover_text("Every decode of every mode, kept on disk: search, sessions and export").clicked() {
                self.open_history = true;
            }
            if others > 0 || self.all_modes {
                ui.checkbox(&mut self.all_modes, "All modes").on_hover_text(format!("Also show the {others} decodes that came in other modes"));
            }
        });
        if self.log.dropped > 0 {
            ui.weak(format!("The newest {} rows. Older ones are in History.", self.log.cap()));
        }
        if let Some((m, err)) = &self.message {
            let c = if *err {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().weak_text_color()
            };
            ui.colored_label(c, m);
        }
        if rows == 0 {
            empty.show(ui);
            return;
        }
        ui.separator();

        let detail_h = if self.selected.is_some() {
            (ui.available_height() * 0.4).max(120.0)
        } else {
            0.0
        };
        let table_h = (ui.available_height() - detail_h).max(60.0);
        let selected = self.selected;
        let mut clicked = None;
        {
            self.visible();
            let (log, ids) = (&self.log, &self.cache.ids);
            ui.allocate_ui(vec2(ui.available_width(), table_h), |ui| {
                table(ui, log, ids, selected, &mut clicked)
            });
        }
        if let Some(id) = clicked {
            self.selected = if self.selected == Some(id) {
                None
            } else {
                Some(id)
            };
        }

        if let Some(id) = self.selected {
            ui.separator();
            match self.log.find(id) {
                Some(row) => details(ui, row),
                None => {
                    ui.weak("The selected row has dropped off the log.");
                }
            }
        }
    }
}

const COL_TIME: f32 = 92.0;
const COL_MODE: f32 = 100.0;

fn table(
    ui: &mut Ui,
    log: &DecodeLog,
    idx: &VecDeque<u64>,
    selected: Option<u64>,
    clicked: &mut Option<u64>,
) {
    let font = TextStyle::Monospace.resolve(ui.style());
    let row_h = ui.text_style_height(&TextStyle::Monospace) + 4.0;
    let header = ui.visuals().strong_text_color();
    let text = ui.visuals().text_color();
    let weak = ui.visuals().weak_text_color();
    let dark = ui.visuals().dark_mode;

    let (hrect, _) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
    let p = ui.painter();
    for (x, t) in [
        (0.0, "time (UTC)"),
        (COL_TIME, "mode"),
        (COL_TIME + COL_MODE, "summary"),
    ] {
        p.text(
            pos2(hrect.left() + x + 2.0, hrect.center().y),
            Align2::LEFT_CENTER,
            t,
            font.clone(),
            header,
        );
    }

    if idx.is_empty() {
        ui.weak("No row matches the filter.");
        return;
    }
    let n = idx.len();
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("decode-table")
        .auto_shrink([false, false])
        .show_rows(ui, row_h, n, |ui, range| {
            for k in range {
                // newest first
                let Some(row) = log.find(idx[n - 1 - k]) else {
                    continue;
                };
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
                let resp = ui.interact(
                    rect,
                    ui.make_persistent_id(("decode-row", row.id)),
                    Sense::click(),
                );
                let p = ui.painter_at(rect);
                if selected == Some(row.id) {
                    p.rect_filled(rect, 2.0, ui.visuals().selection.bg_fill);
                } else if resp.hovered() {
                    p.rect_filled(rect, 2.0, ui.visuals().widgets.hovered.weak_bg_fill);
                } else if k % 2 == 1 {
                    p.rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
                }
                cell(&p, rect, 0.0, COL_TIME, &row.time, &font, weak);
                cell(
                    &p,
                    rect,
                    COL_TIME,
                    COL_MODE,
                    rusty_air_sdr_modes::registry::name(row.decode.mode),
                    &font,
                    mode_color(row.decode.mode, dark),
                );
                cell(
                    &p,
                    rect,
                    COL_TIME + COL_MODE,
                    rect.width(),
                    &row.decode.summary,
                    &font,
                    text,
                );
                if resp.clicked() {
                    *clicked = Some(row.id);
                }
            }
        });
    ui.spacing_mut().item_spacing.y = spacing;
}

fn cell(p: &egui::Painter, row: Rect, x: f32, w: f32, t: &str, font: &FontId, c: Color32) {
    let r = Rect::from_min_size(pos2(row.left() + x, row.top()), vec2(w - 4.0, row.height()));
    p.with_clip_rect(r).text(
        pos2(r.left() + 2.0, r.center().y),
        Align2::LEFT_CENTER,
        t,
        font.clone(),
        c,
    );
}

fn details(ui: &mut Ui, row: &DecodeRow) {
    let d = &row.decode;
    egui::ScrollArea::vertical()
        .id_salt("decode-details")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(egui::RichText::new(&d.summary).strong());
            egui::Grid::new(("decode-fields", row.id))
                .num_columns(2)
                .striped(true)
                .show(ui, |ui| {
                    ui.weak("time");
                    ui.monospace(iso_utc(d.time));
                    ui.end_row();
                    ui.weak("mode");
                    ui.label(rusty_air_sdr_modes::registry::name(d.mode));
                    ui.end_row();
                    if let Some((lat, lon)) = d.position {
                        ui.weak("position");
                        ui.monospace(format!("{lat:.5}, {lon:.5}"));
                        ui.end_row();
                    }
                    for (k, v) in &d.fields {
                        ui.weak(k);
                        ui.add(egui::Label::new(egui::RichText::new(v).monospace()).wrap());
                        ui.end_row();
                    }
                });
            if let Some(raw) = d.raw_bytes() {
                crate::widgets::hexview::show(ui, "decodes", &raw);
            }
        });
}
