// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Real | SimTX switch beside the workspace tabs (port of OnAir's `app/simtx/simtx_ui.cpp`).
//! SimTX (<https://simtx.net>) is a free multiplayer radio simulator. In SimTX the receiver hears
//! what the SimTX game world hears at a place (the `simtx` driver of `rusty-air-sdr-sdr`), the "on
//! air" button lists who transmits there now (also marked on the spectrum; a click tunes to one),
//! and Transmit goes into the SimTX app on this computer (the TX panel follows by itself). Nothing
//! goes on the air and no radio is touched. Real puts the radio of before back.
//!
//! Not ported yet: OnAir's optional SimTX account sign-in (receiving at one's own SimTX stations).

use super::RustyAirSdrApp;
use super::central::Axis;
use crate::settings::{SourceForm, SourceType};
use crate::widgets::inline_list::choice_inline;
use crate::widgets::toolbar::workspace_tabs;
use egui::{Color32, Rect, Stroke, Ui, pos2};
use rusty_air_sdr_sdr::simtx::{ANTENNAS, proto, stations::StationPoller};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Where the receiver stands in the SimTX world (saved with the settings). The user's own location
/// and callsign are never taken from the station settings: only what is typed here goes to SimTX.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SimTxPrefs {
    /// The game server, "host:port".
    pub server: String,
    /// Shown to other SimTX players; empty: RustyAirSDR.
    pub callsign: String,
    /// Degrees; 0 and 0: the centre of Budapest.
    pub lat: f64,
    pub lon: f64,
    pub antenna: String,
    pub height_m: f64,
}

impl Default for SimTxPrefs {
    fn default() -> Self {
        SimTxPrefs {
            server: format!("{}:{}", proto::DEFAULT_HOST, proto::DEFAULT_PORT),
            callsign: String::new(),
            lat: 0.0,
            lon: 0.0,
            antenna: "DIPOLE".into(),
            height_m: 10.0,
        }
    }
}

impl SimTxPrefs {
    /// The host and port of `server` (the default port when none is typed).
    pub fn host_port(&self) -> (String, u16) {
        let t = self.server.trim();
        let t = if t.is_empty() { proto::DEFAULT_HOST } else { t };
        match t.rsplit_once(':') {
            Some((h, p)) if !h.is_empty() && !h.ends_with(':') => (h.trim_matches(['[', ']']).to_owned(), p.parse().unwrap_or(proto::DEFAULT_PORT)),
            _ => (t.trim_matches(['[', ']']).to_owned(), proto::DEFAULT_PORT),
        }
    }

    /// The driver arguments of the SimTX source, starting at `center_hz`.
    pub fn args(&self, center_hz: f64) -> String {
        let (h, p) = self.host_port();
        let host = if h.contains(':') { format!("[{h}]:{p}") } else { format!("{h}:{p}") };
        let call: String = self.callsign.chars().filter(|c| *c != ',' && *c != '=').collect();
        let mut a = format!("host={host},lat={},lon={},antenna={},height={}", self.lat, self.lon, self.antenna, self.height_m);
        if !call.trim().is_empty() {
            a += &format!(",call={}", call.trim());
        }
        if center_hz.is_finite() && center_hz > 0.0 {
            a += &format!(",freq={center_hz:.0}");
        }
        a
    }
}

/// What the switch keeps while the app runs.
#[derive(Default)]
pub(crate) struct SimTxState {
    poller: StationPoller,
    /// The source before SimTX, put back by Real.
    prev: Option<SourceForm>,
    /// The list of antennas in the settings is open.
    antennas: bool,
}

/// The colour of the marks of SimTX transmitters.
const MARK: Color32 = Color32::from_rgb(255, 176, 40);

impl RustyAirSdrApp {
    /// The workspace tabs, then the Real | SimTX switch.
    pub(super) fn top_tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            workspace_tabs(ui, &mut self.s);
            if !rusty_air_sdr_sdr::left_out("simtx") {
                self.simtx_switch(ui);
            }
        });
    }

    /// The receiver is in the SimTX world now.
    pub(super) fn simtx_on(&self) -> bool {
        self.s.source.kind == SourceType::Device && self.s.source.device_driver == "simtx"
    }

    fn simtx_turn_on(&mut self) {
        if !self.simtx_on() {
            self.extras.simtx.prev = Some(self.s.source.clone());
        }
        self.s.source.kind = SourceType::Device;
        self.s.source.device_driver = "simtx".into();
        self.s.source.device_args = self.s.prefs.simtx.args(self.s.center);
        self.apply_source();
        self.simtx_poll();
    }

    /// Ask the server who transmits, every 10 s (not in tests: the UI audit clicks the switch, and
    /// no test reaches out to the real SimTX servers).
    fn simtx_poll(&mut self) {
        if cfg!(test) {
            return;
        }
        // the server of the source (typed in the radio list, or from the SimTX settings)
        let a = rusty_air_sdr_sdr::args::Args::parse(&self.s.source.device_args);
        let (h, p) = a.host_port(proto::DEFAULT_PORT).unwrap_or_else(|_| self.s.prefs.simtx.host_port());
        // a development server on this computer (plain=1): no TLS either
        let plain = a.flag("plain").ok().flatten().unwrap_or(false);
        self.extras.simtx.poller.start(&h, p, Duration::from_secs(10), plain);
    }

    fn simtx_turn_off(&mut self) {
        self.extras.simtx.poller.stop();
        self.s.source = self.extras.simtx.prev.take().filter(|f| f.device_driver != "simtx" || f.kind != SourceType::Device).unwrap_or_default();
        self.apply_source();
    }

    /// Every frame, in either layout: the transmitter list runs while the source is SimTX.
    pub(super) fn simtx_tick(&mut self) {
        if rusty_air_sdr_sdr::left_out("simtx") {
            return; // the Android app has no SimTX
        }
        let on = self.simtx_on();
        if !on && self.extras.simtx.poller.running() {
            // another radio was picked by hand: back to Real
            self.extras.simtx.poller.stop();
            self.extras.simtx.prev = None;
        }
        if on && !self.extras.simtx.poller.running() {
            self.simtx_poll(); // SimTX from the saved settings, or chosen in the radio list
        }
    }

    fn simtx_switch(&mut self, ui: &mut Ui) {
        let on = self.simtx_on();
        ui.add_space(10.0);
        ui.separator();
        let h = 34.0;
        for (i, label) in ["Real radio", "SimTX game"].into_iter().enumerate() {
            let sel = (i == 1) == on;
            let tip = if i == 0 {
                "Real radio: your own radio, and Transmit goes where you set it."
            } else {
                "SimTX (simtx.net), a free multiplayer radio simulator: receive what the SimTX game world hears at your place \
                 in it, see who transmits there, and send Transmit into the SimTX app on this computer. Nothing goes on the air."
            };
            if ui.add(egui::Button::selectable(sel, label).min_size(egui::vec2(0.0, h))).on_hover_text(tip).clicked() && !sel {
                if i == 1 { self.simtx_turn_on() } else { self.simtx_turn_off() }
            }
        }
        if !on {
            return;
        }
        let n = self.extras.simtx.poller.marks().len();
        let list = ui.add(egui::Button::new(format!("{n} on air")).min_size(egui::vec2(0.0, h))).on_hover_text("Who transmits in SimTX now: click one to tune to it.");
        egui::Popup::from_toggle_button_response(&list).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| self.simtx_list_ui(ui));
        let set = ui.add(egui::Button::new("SimTX settings").min_size(egui::vec2(0.0, h))).on_hover_text("The SimTX server and where your receiver stands in the SimTX world.");
        let shown = egui::Popup::from_toggle_button_response(&set).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| self.simtx_settings_ui(ui));
        if shown.is_none() {
            self.extras.simtx.antennas = false; // the pop-up opens with the list closed
        }
    }

    /// The SimTX part of the phone layout's More tab: the switch as two big buttons, then (in SimTX)
    /// who transmits (a tap tunes and shows the spectrum) and the settings.
    pub(super) fn simtx_phone(&mut self, ui: &mut Ui) {
        use crate::widgets::phone_bar::{PhoneTab, TOUCH_H};
        let on = self.simtx_on();
        let w = ui.available_width();
        ui.horizontal(|ui| {
            for (i, label) in ["Real radio", "SimTX game"].into_iter().enumerate() {
                let sel = (i == 1) == on;
                let b = egui::Button::selectable(sel, egui::RichText::new(label).size(16.0)).min_size(egui::vec2((w - 8.0) / 2.0, TOUCH_H));
                if ui.add(b).clicked() && !sel {
                    if i == 1 { self.simtx_turn_on() } else { self.simtx_turn_off() }
                }
            }
        });
        if !self.simtx_on() {
            ui.weak("SimTX (simtx.net), a free multiplayer radio simulator: hear its game world, see who transmits there. Nothing goes on the air.");
            return;
        }
        ui.weak(self.extras.simtx.poller.status());
        for m in self.extras.simtx.poller.marks().iter().take(50) {
            let call = if m.callsign.is_empty() { "?" } else { &m.callsign };
            let text = egui::RichText::new(format!("{:.4} MHz  {call}  {}", m.frequency_hz / 1e6, m.modulation)).size(15.0);
            if ui.add(egui::Button::new(text).min_size(egui::vec2(w, TOUCH_H))).clicked() {
                self.tune_to(m.frequency_hz, false);
                self.show_phone_tab(PhoneTab::Spectrum);
            }
        }
        egui::CollapsingHeader::new("SimTX settings").id_salt("simtx-phone-settings").show(ui, |ui| {
            crate::widgets::phone_bar::touch_sized(ui);
            self.simtx_settings_ui(ui)
        });
    }

    fn simtx_list_ui(&mut self, ui: &mut Ui) {
        ui.weak(self.extras.simtx.poller.status());
        let marks = self.extras.simtx.poller.marks();
        if marks.is_empty() {
            ui.weak("Nobody transmits in SimTX right now.");
            return;
        }
        ui.separator();
        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            for m in marks.iter().take(200) {
                let call = if m.callsign.is_empty() { "?" } else { &m.callsign };
                let power = if m.power_w > 0.0 { format!("{:.0} W", m.power_w) } else { String::new() };
                let text = egui::RichText::new(format!("{:12.4} MHz  {call:<10} {:<8} {power}", m.frequency_hz / 1e6, m.modulation)).monospace();
                let r = ui.selectable_label(false, text);
                let r = if m.station.is_empty() { r } else { r.on_hover_text(&m.station) };
                if r.clicked() {
                    self.tune_to(m.frequency_hz, false);
                }
            }
        });
    }

    fn simtx_settings_ui(&mut self, ui: &mut Ui) {
        let p = &mut self.s.prefs.simtx;
        egui::Grid::new("simtx-settings").num_columns(2).show(ui, |ui| {
            ui.label("Server");
            ui.add(egui::TextEdit::singleline(&mut p.server).desired_width(220.0)).on_hover_text("The SimTX game server, host:port.");
            ui.end_row();
            ui.label("Callsign");
            ui.add(egui::TextEdit::singleline(&mut p.callsign).hint_text("RustyAirSDR").desired_width(220.0))
                .on_hover_text("Shown to other SimTX players for your receiver.");
            ui.end_row();
            ui.label("Latitude");
            ui.add(egui::DragValue::new(&mut p.lat).range(-90.0..=90.0).speed(0.01).suffix("°"));
            ui.end_row();
            ui.label("Longitude");
            ui.add(egui::DragValue::new(&mut p.lon).range(-180.0..=180.0).speed(0.01).suffix("°"));
            ui.end_row();
            ui.label("Antenna height");
            ui.add(egui::DragValue::new(&mut p.height_m).range(1.0..=300.0).suffix(" m"));
            ui.end_row();
        });
        ui.label("Antenna");
        choice_inline(ui, "Antenna", &mut p.antenna, &ANTENNAS, &mut self.extras.simtx.antennas);
        ui.weak("Where your receiver stands in the SimTX world. 0 and 0: the centre of Budapest.\nYour own location is never sent.");
        ui.separator();
        ui.weak("SimTX is made by the SimTX team. To transmit and run your own stations, get the SimTX app:");
        ui.hyperlink("https://simtx.net");
        ui.weak("SimTX's own receiver bridge (Start RX in its app) is an rtl_tcp server at 127.0.0.1:1234; the rtl_tcp source takes it too.");
        // a new place or server is a new session
        let pending = strip_freq(&self.s.prefs.simtx.args(0.0)) != strip_freq(&self.s.source.device_args);
        if ui.add_enabled(pending, egui::Button::new("Apply")).on_hover_text("Start the SimTX receiver again with these settings").clicked() {
            self.simtx_turn_on();
        }
    }

    /// The SimTX transmitters on the spectrum: a line and the callsign (with the labels on).
    pub(super) fn simtx_marks(&self, painter: &egui::Painter, rect: Rect, axis: Axis) {
        if !self.simtx_on() {
            return;
        }
        let marks = self.extras.simtx.poller.marks();
        let line = Stroke::new(1.5, MARK.gamma_multiply(if self.s.show_labels { 0.7 } else { 0.4 }));
        let font = egui::FontId::proportional(11.0);
        let mut row = 0;
        for m in marks.iter().filter(|m| m.frequency_hz >= axis.view.lo() && m.frequency_hz <= axis.view.hi()) {
            let x = axis.x(m.frequency_hz);
            painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], line);
            if self.s.show_labels {
                let t = format!("{} {}", if m.callsign.is_empty() { "?" } else { &m.callsign }, m.modulation);
                let y = rect.top() + 16.0 + (row % 3) as f32 * 13.0;
                painter.text(pos2(x + 3.0, y), egui::Align2::LEFT_TOP, t.trim_end(), font.clone(), MARK);
                row += 1;
            }
        }
    }
}

/// Driver arguments without the first centre (a retune is not a new session).
fn strip_freq(a: &str) -> String {
    a.split(',').filter(|p| !p.starts_with("freq=")).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_make_driver_arguments() {
        let mut p = SimTxPrefs::default();
        assert_eq!(p.host_port(), ("argon.simtx.net".to_owned(), 5556));
        assert_eq!(p.args(0.0), "host=argon.simtx.net:5556,lat=0,lon=0,antenna=DIPOLE,height=10");
        p.callsign = " LY1, ABC= ".into();
        p.server = "127.0.0.1".into();
        p.lat = 54.7;
        assert_eq!(p.args(7.1e6), "host=127.0.0.1:5556,lat=54.7,lon=0,antenna=DIPOLE,height=10,call=LY1 ABC,freq=7100000");
        p.server = "[::1]:7000".into();
        assert_eq!(p.host_port(), ("::1".to_owned(), 7000));
        assert!(p.args(0.0).starts_with("host=[::1]:7000,"));
        let a = rusty_air_sdr_sdr::args::Args::parse(&p.args(7.1e6));
        assert_eq!(a.host_port(1).unwrap(), ("::1".to_owned(), 7000));
        assert_eq!(a.get("call"), Some("LY1 ABC"));
        assert_eq!(strip_freq("host=a:1,freq=5,lat=1"), "host=a:1,lat=1");
    }
}
