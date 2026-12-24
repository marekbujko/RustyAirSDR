// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The right panel of the mode, as in the C++ app: the state line with
//! Start, "Reset this mode", the mode's settings as widgets (with the Simple /
//! Advanced view when the mode has more settings than Simple shows), its
//! outputs (decodes, text, images, tables) and "Save results".

use super::RustyAirSdrApp;
use crate::widgets::aircraft;
use crate::widgets::band_scan::{self, Action, Input, UiAction};
use crate::widgets::outputs::tables_csv;
use crate::widgets::receiver::{self, ReceiverCtx};
use rusty_air_sdr_core::TableOut;
use rusty_air_sdr_core::quality::QUALITY_KEY;
use egui::{Color32, RichText, Ui};
use rusty_air_sdr_modes::registry;
use std::sync::Arc;

#[path = "right_tabs.rs"]
pub(super) mod right_tabs;

/// The tabs of the right panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Tab {
    #[default]
    Params,
    Calls,
    Receiver,
    Decodes,
    Text,
    Images,
    Tables,
    /// The aircraft of the aviation modes: table and map.
    Aircraft,
    /// DAB and DVB-T: step through the channels of a band and list the multiplexes.
    BandScan,
}

/// Settings shown in the Simple view.
pub const SIMPLE_PARAMS: usize = 6;

impl RustyAirSdrApp {
    /// Forget the settings the user changed for the mode and build its
    /// receiver again.
    pub(super) fn reset_mode(&mut self) {
        self.s.params.remove(self.s.mode.0);
        self.sent.mode = None; // sync sends SetMode again: a new receiver
        self.params = Default::default();
        self.text.clear();
    }

    /// `--show settings:<mode>`, `calls:<mode>`, `receiver:<mode>`, `bandscan:<mode>`, `aircraft:<mode>` or `aircraft-window:<mode>` (for
    /// screenshots): open that tab of the right panel in that mode.
    pub(super) fn show_tab(&mut self, show: Option<&str>) {
        let Some((tab, mode)) = show.and_then(|s| s.split_once(':')) else {
            return;
        };
        self.tab = match tab {
            "settings" => Tab::Params,
            "calls" => Tab::Calls,
            "receiver" => Tab::Receiver,
            "aircraft" => Tab::Aircraft,
            "bandscan" => Tab::BandScan,
            "aircraft-window" => {
                self.aircraft.popped = true;
                Tab::Aircraft
            }
            _ => return,
        };
        // on a phone the right panel is the Decodes tab
        self.mobile.tab = crate::widgets::phone_bar::PhoneTab::Decodes;
        if let Some(def) = registry::lookup(mode) {
            self.s.mode = def.info.id;
            self.s.center = def.info.default_frequency;
            self.s.simple = false;
        }
    }

    /// Save the decodes (JSON lines) or the tables (CSV) to a file.
    fn save_tables(&mut self) {
        let tables: Vec<Arc<TableOut>> = self.snap.tables.iter().filter(|t| t.key != QUALITY_KEY).cloned().collect();
        if tables.is_empty() {
            self.save_message = Some(("No tables to save".to_owned(), true));
            return;
        }
        let Some(path) = crate::filedlg::FileDialog::new()
            .set_title("Save the tables")
            .set_file_name(format!("rusty-air-sdr-{}-tables.csv", self.s.mode))
            .add_filter("CSV", &["csv"])
            .save_file()
        else {
            return;
        };
        self.save_message = Some(match std::fs::write(&path, tables_csv(&tables)) {
            Ok(()) => (format!("Saved {} tables to {}", tables.len(), path.display()), false),
            Err(e) => (format!("Save failed: {e}"), true),
        });
    }

    /// The Aircraft tab in a window of its own ("Own window").
    pub(super) fn aircraft_window(&mut self, ctx: &egui::Context) {
        if !self.aircraft.popped {
            return;
        }
        let mut open = true;
        let station = self.s.station.position;
        egui::Window::new("Aircraft").open(&mut open).default_size([1000.0, 700.0]).resizable(true).show(ctx, |ui| {
            self.aircraft.ui(ui, &mut self.s.aircraft, station, true);
        });
        if std::mem::take(&mut self.aircraft.want_station) {
            self.station_open = true;
        }
        if !open {
            self.aircraft.popped = false;
        }
    }

    pub(super) fn right_panel(&mut self, ui: &mut Ui) {
        let snap = Arc::clone(&self.snap);
        // the state line and Start
        let failed = self.stopped_plugin_line(ui);
        ui.horizontal(|ui| {
            let ok = Color32::from_rgb(110, 200, 120);
            if snap.running {
                ui.colored_label(ok, "ON");
                // `status` has the lock of the whole-span bank too: say whose lock it is
                ui.label(match (snap.receiver_status.locked, snap.status.locked) {
                    _ if failed => "The source runs.",
                    (true, _) => "Receiving. Locked.",
                    (false, true) => "Receiving. Locked on another channel of the whole span.",
                    (false, false) => "Receiving. Looking for a signal.",
                });
                if ui.button("Stop").clicked() {
                    self.stop();
                }
            } else {
                ui.weak("OFF");
                ui.label("Stopped. Press Start to listen.");
                if ui.button("Start").clicked() {
                    self.start();
                }
            }
        });
        ui.horizontal(|ui| {
            if ui
                .button("Reset this mode")
                .on_hover_text("Put the settings of this mode back to their defaults and start its receiver again")
                .clicked()
            {
                self.reset_mode();
            }
        });
        let mode = snap.mode.unwrap_or(self.s.mode);
        if let Some(info) = registry::info(mode) {
            ui.label(RichText::new(info.name).strong()).on_hover_text(format!("id: {}", info.id));
            ui.add(egui::Label::new(RichText::new(info.blurb).weak().small()).wrap());
        }
        // the quality table belongs to the Receiver tab, not to the tables
        let quality = if snap.mode == Some(mode) { receiver::quality_of(&snap.tables) } else { None };
        let tables: Vec<Arc<TableOut>> = snap.tables.iter().filter(|t| t.key != QUALITY_KEY).cloned().collect();
        let voice = receiver::voice_codec(mode).is_some() || quality.is_some();
        if voice {
            self.calls.tick(std::time::SystemTime::now());
            let enc = self.calls.active_encrypted().map(|c| c.name());
            receiver::badges(ui, mode, snap.running, &snap.status, enc.as_deref());
        }
        ui.separator();

        let count = |n: usize| if n > 0 { format!(" ({n})") } else { String::new() };
        // the aviation modes have the Aircraft tab, and open on it (as the C++ app opens on the mode's own tab)
        let aviation = aircraft::is_aviation(mode.0);
        if self.tab_mode != Some(mode) {
            if aviation {
                self.tab = Tab::Aircraft;
            }
            self.tab_mode = Some(mode);
        }
        if !aviation && self.tab == Tab::Aircraft {
            self.tab = Tab::Decodes;
        }
        let scan = band_scan::supports(mode.0);
        if !scan && self.tab == Tab::BandScan {
            self.tab = Tab::Decodes;
        }
        // only the tabs that the mode fills (finding 9 of the review): the others would stay empty
        let here = snap.mode == Some(mode);
        let has = self.extras.right_tabs.tabs(
            mode,
            right_tabs::Outputs {
                calls: self.calls.calls().any(|c| c.mode == mode),
                text: !self.text.is_empty(),
                images: here && !snap.images.is_empty(),
                tables: here && !tables.is_empty(),
            },
        );
        let shown = |t: Tab| match t {
            Tab::Calls => has.calls,
            Tab::Text => has.text,
            Tab::Images => has.images,
            Tab::Tables => has.tables,
            Tab::Aircraft => aviation,
            Tab::BandScan => scan,
            Tab::Params | Tab::Receiver | Tab::Decodes => true,
        };
        if !shown(self.tab) {
            self.tab = Tab::Decodes;
        }
        ui.horizontal_wrapped(|ui| {
            if aviation {
                ui.selectable_value(&mut self.tab, Tab::Aircraft, format!("Aircraft{}", count(self.aircraft.store.len())));
            }
            if scan {
                let source = source_key(&self.s.source);
                let n = self.extras.band_scan.results(mode.0, &source).map_or(0, <[_]>::len);
                let running = if self.extras.band_scan.running() { " *" } else { "" };
                ui.selectable_value(&mut self.tab, Tab::BandScan, format!("Band scan{}{running}", count(n)))
                    .on_hover_text("Band scan: step through the channels of the band to find the multiplexes");
            }
            let tabs = [
                (Tab::Params, format!("Settings{}", count(snap.params.len()))),
                (Tab::Calls, format!("Calls{}", count(self.calls.len()))),
                (Tab::Receiver, "Receiver".to_owned()),
                (Tab::Decodes, format!("Decodes{}", count(self.decodes.log.len()))),
                (Tab::Text, format!("Text{}", if self.text.is_empty() { "" } else { " *" })),
                (Tab::Images, format!("Images{}", count(snap.images.len()))),
                (Tab::Tables, format!("Tables{}", count(tables.len()))),
            ];
            for (t, label) in tabs.into_iter().filter(|(t, _)| shown(*t)) {
                ui.selectable_value(&mut self.tab, t, label);
            }
        });
        ui.horizontal(|ui| {
            ui.menu_button("Save results…", |ui| {
                if ui.button("Decodes (JSON lines)…").clicked() {
                    ui.close();
                    self.decodes.export();
                    self.save_message = self.decodes.message.clone();
                }
                if ui.button("Tables (CSV)…").clicked() {
                    ui.close();
                    self.save_tables();
                }
            });
            if let Some((m, err)) = &self.save_message {
                if *err {
                    ui.colored_label(ui.visuals().error_fg_color, m);
                } else {
                    ui.weak(m);
                }
            }
        });
        ui.separator();
        match self.tab {
            Tab::Decodes => {
                self.decodes.ui(ui);
                if std::mem::take(&mut self.decodes.open_history) {
                    self.open_panel("store_history");
                }
            }
            Tab::Params => {
                if scan
                    && ui
                        .add(egui::Button::new("Band scan: find multiplexes…").min_size(egui::vec2(0.0, if self.mobile.on { 44.0 } else { 0.0 })))
                        .on_hover_text("Open the Band scan tab")
                        .clicked()
                {
                    self.tab = Tab::BandScan;
                }
                // Simple / Advanced: only where the choice changes what is shown
                if snap.params.len() > SIMPLE_PARAMS {
                    ui.horizontal(|ui| {
                        if ui.selectable_label(self.s.simple, "Simple").on_hover_text("Show only the main settings").clicked() {
                            self.s.simple = true;
                        }
                        if ui.selectable_label(!self.s.simple, "Advanced").on_hover_text("Show all the settings of the mode").clicked() {
                            self.s.simple = false;
                        }
                    });
                }
                let limit = self.s.simple.then_some(SIMPLE_PARAMS);
                for (k, v) in self.params.ui(ui, mode, &snap.params, limit) {
                    self.set_param(k, v);
                }
            }
            Tab::Text => self.text.ui(ui),
            Tab::Images => self.images.ui(ui, &snap.images),
            Tab::Tables => self.tables.ui(ui, &tables),
            Tab::Aircraft => {
                let station = self.s.station.position;
                self.aircraft.phone = self.mobile.on;
                self.aircraft.ui(ui, &mut self.s.aircraft, station, false);
                if std::mem::take(&mut self.aircraft.want_station) {
                    self.station_open = true;
                }
            }
            Tab::BandScan => {
                self.extras.band_scan.phone = self.mobile.on;
                let can = (!self.can_retune()).then_some("A file or the test signal cannot be retuned: open a radio");
                let source = source_key(&self.s.source);
                if let Some(a) = self.extras.band_scan.ui(ui, mode.0, &source, can) {
                    self.band_scan_action(a);
                }
            }
            Tab::Calls => {
                let caps = crate::widgets::calls::ListenCaps::from_params(snap.mode.filter(|_| snap.running), &snap.params);
                self.calls.ui(ui, &caps);
            }
            Tab::Receiver => {
                if snap.running {
                    crate::widgets::margin::section(ui, snap.margin.as_ref(), mode);
                }
                let band = self.band();
                let (lo, hi) = self.channel_band();
                let cx = ReceiverCtx {
                    spectrum: &snap.spectrum,
                    seq: snap.spectrum_seq,
                    center: band.center,
                    rate: band.rate,
                    channel: band.center + self.s.offset + 0.5 * (lo + hi),
                    channel_width: hi - lo,
                    running: snap.running,
                    status: &snap.status,
                    quality,
                };
                if let Some(f) = self.receiver.ui(ui, &cx) {
                    self.set_offset(f - band.center);
                }
            }
        }
        // the Calls tab's Listen / Hold picks (and the end of a Listen, which comes on any tab)
        for p in self.calls.take_params() {
            if p.save {
                self.set_param(p.key, p.value);
            } else {
                self.send(rusty_air_sdr_engine::Command::SetParam { key: p.key, value: p.value });
            }
        }
    }
}

impl RustyAirSdrApp {
    /// A tap in the Band scan tab.
    fn band_scan_action(&mut self, a: UiAction) {
        match a {
            UiAction::Start => {
                let mode = self.s.mode.0;
                let scan = &mut self.extras.band_scan;
                let pick = scan.band;
                let width = scan.bands(mode).get(pick).map_or(0.0, |b| b.width_hz);
                if mode == "dvb" && [6e6, 7e6, 8e6].contains(&width) {
                    // the DVB receiver takes the channel width from its setting
                    self.set_param("bandwidth".into(), format!("{} MHz", (width / 1e6).round()));
                }
                let (source, tuning) = (source_key(&self.s.source), (self.s.center, self.s.offset));
                let a = self.extras.band_scan.start(mode, &source, tuning, band_scan::clock());
                if !self.snap.running {
                    self.start();
                }
                self.band_scan_tune(a);
            }
            UiAction::Stop => {
                let a = self.extras.band_scan.stop("Stopped.");
                self.band_scan_tune(a);
            }
            UiAction::Tune(hz) => self.band_scan_tune(Some(Action::Tune(hz))),
            UiAction::Play(hz, id) => {
                self.band_scan_tune(Some(Action::Tune(hz)));
                self.set_param("service".into(), id);
            }
        }
    }

    /// The radio goes to the channel (centre on it, no offset), or back to the tuning of before the scan.
    fn band_scan_tune(&mut self, a: Option<Action>) {
        let (center, offset) = match a {
            Some(Action::Tune(hz) | Action::Done(hz)) => (hz, 0.0),
            Some(Action::Restore { center, offset }) => (center, offset),
            None => return,
        };
        if center.is_finite() && center > 0.0 && offset.is_finite() && self.can_retune() {
            self.s.center = center;
            self.s.offset = offset;
        }
    }

    /// One frame of a running band scan (from `poll`, on any tab).
    pub(super) fn band_scan_tick(&mut self, decodes: &[rusty_air_sdr_core::Decode]) {
        if !self.extras.band_scan.running() {
            return;
        }
        let snap = Arc::clone(&self.snap);
        let source = source_key(&self.s.source);
        let inp = Input {
            mode: snap.mode.map_or("", |m| m.0),
            source: &source,
            running: snap.running,
            center: snap.center,
            offset: snap.offset,
            want_center: self.s.center,
            want_offset: self.s.offset,
            status: &snap.receiver_status,
            decodes,
            now: band_scan::clock(),
        };
        let a = self.extras.band_scan.step(&inp);
        self.band_scan_tune(a);
        // the next frame comes without a mouse move
        self.poke();
    }
}

/// The radio of the source form, for the Band scan's [`band_scan::Scope`]: its kind and the fields that pick the
/// device (not the driver of the same dongle, nor the saved servers).
fn source_key(f: &crate::settings::SourceForm) -> String {
    format!(
        "{:?}|{}:{}|{}|{}|{}",
        f.kind, f.rtl_host, f.rtl_port, f.rtl_usb_index, f.device_driver, f.device_args
    )
}
