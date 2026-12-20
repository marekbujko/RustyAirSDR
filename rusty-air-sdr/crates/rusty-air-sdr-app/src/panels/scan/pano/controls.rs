// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The controls of the Panorama tab, laid out as SigDigger's Panoramic
//! spectrum window: Start / Stop and Reset, the range (or Full device
//! range), the hopping (sample rate, settling time, relative bandwidth,
//! walk strategy, partitioning, resolution, dwell), the LNB / converter,
//! the device gains, and the picture row (Export as, palette, band plan,
//! trace, levels, and the Selected / Bandwidth / Frames readouts).

use super::{PanoPanel, Trace, auto_res_khz};
use crate::colormap::ColorMap;
use crate::panels::PanelCtx;
use crate::widgets::phone_bar::TOUCH_H;
use crate::widgets::tuner::{COMMON_RATES, msps};
use egui::{Color32, RichText, Ui, vec2};
use rusty_air_sdr_engine::Command;
use rusty_air_sdr_scan::fastscan::{FastScanCmd, NO_DB, ScanPhase};

const AMBER: Color32 = Color32::from_rgb(230, 170, 60);

/// Bin widths offered (kHz; 0: automatic).
const RESOLUTIONS: [f64; 10] = [0.0, 0.5, 1.0, 2.5, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0];

/// Wider than this (points): the options in two columns with the gains
/// beside them, as SigDigger's window.
const WIDE: f32 = 980.0;

const HELP: &[&str] = &[
    "The radio hops over the range step by step; each step is one capture of the radio's sample rate. The steps are put side by side into one spectrum and one waterfall line.",
    "A range narrower than one capture needs no hop: the panorama then shows it at the resolution you pick.",
    "Click or tap the spectrum or the waterfall to put a marker there: its frequency and level show, and Tune here stops the panorama and tunes the receiver to it. Wheel or pinch: zoom, drag: pan, Panorama of this view: start again on the part on the screen.",
    "Walk strategy. Stochastic: the steps of each pass in a new random order, so the whole range fills at once. Progressive: low to high, a moving edge, each line in time order.",
    "Partitioning. Continuous: each visit tunes the step to a new random point that still holds the whole step, so the radio's filter edges and its centre spike fall somewhere else every pass and average out. Discrete: each step always at the same centre (a steady pattern of steps, but the step shape is learned and taken out on wide ranges).",
    "Relative BW: the middle part of each capture that is used. Less keeps only the flattest part of the radio's filter, but needs more steps (and leaves more room for Continuous).",
    "Sample rate: a higher rate covers more per step, so a pass is faster. It is the radio's rate for the mode on the RX tab too.",
    "LNB / converter: the same setting as Settings > Radio. The panorama then shows and scans the antenna frequencies.",
    "The gains are the radio's own (the same as in the left panel). The RF amplifier stays on the Radio tab: the panorama never switches it.",
];

/// True in the phone layout (a sheet area exists).
pub(super) fn phone(ui: &Ui) -> bool {
    crate::widgets::sheet::area(ui.ctx()).is_some()
}

impl PanoPanel {
    pub(super) fn controls_ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>) {
        let run = self.running();
        let phone = phone(ui);
        let h = if phone { TOUCH_H } else { 0.0 };
        ui.horizontal_wrapped(|ui| {
            let label = if run { "Stop" } else { "Start panorama" };
            if ui.add(egui::Button::new(label).min_size(vec2(0.0, h))).clicked() {
                if run {
                    self.stop();
                } else {
                    self.start(cx, self.saved.full_range);
                }
            }
            if ui
                .add(egui::Button::new("Reset").min_size(vec2(0.0, h)))
                .on_hover_text("Clear the waterfall, the average and the peak hold")
                .clicked()
            {
                self.clear_waterfall();
                self.send(FastScanCmd::ResetTraces);
            }
            if ui
                .add_enabled(!run, egui::Button::new("Around tuned").min_size(vec2(0.0, h)))
                .on_hover_text("Start on 5 MHz each side of the frequency the receiver is on")
                .clicked()
            {
                let c = (cx.center + cx.offset) / 1e6;
                self.saved.bands = format!("{:.3}-{:.3}", (c - 5.0).max(0.001), c + 5.0);
                self.saved.full_range = false;
                self.start(cx, false);
            }
            let name = ui.label("Scan range MHz");
            ui.add_enabled(
                !run && !self.saved.full_range,
                egui::TextEdit::singleline(&mut self.saved.bands).desired_width(if phone { 150.0 } else { 180.0 }).min_size(vec2(0.0, h)),
            )
            .on_hover_text("From-to in MHz: 430-440. Several ranges are joined into one view: 144-146, 430-440.")
            .labelled_by(name.id);
            ui.add_enabled(!run, egui::Checkbox::new(&mut self.saved.full_range, "Full device range"))
                .on_hover_text("Everything this radio can tune (RTL-SDR 24-1766 MHz, HackRF 1-6000 MHz ...)");
            ui.menu_button("?", |ui| {
                ui.set_max_width(460.0);
                for l in HELP {
                    ui.label(format!("- {l}"));
                }
            });
        });
        if phone {
            ui.spacing_mut().interact_size.y = TOUCH_H;
        }
        egui::CollapsingHeader::new("Options")
            .id_salt("pano-options")
            .default_open(!phone)
            .show(ui, |ui| self.options_ui(ui, cx, run, phone));
        self.picture_row(ui, cx, phone);
        if !self.msg.is_empty() {
            ui.colored_label(AMBER, &self.msg);
        }
        if !self.snap.note.is_empty() {
            ui.colored_label(AMBER, &self.snap.note);
        }
        self.status_ui(ui);
    }

    fn options_ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, run: bool, phone: bool) {
        ui.spacing_mut().slider_width = if phone { 150.0 } else { 170.0 };
        if phone {
            ui.spacing_mut().interact_size.y = TOUCH_H;
        }
        if !phone && ui.available_width() >= WIDE {
            ui.horizontal_top(|ui| {
                // framed columns (a separator here would take the whole height)
                let frame = egui::Frame::group(ui.style());
                frame.show(ui, |ui| {
                    egui::Grid::new("pano-hop-a").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| self.hop_rows_a(ui, cx, run))
                });
                frame.show(ui, |ui| {
                    egui::Grid::new("pano-hop-b").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| self.hop_rows_b(ui, cx, run, phone))
                });
                frame.show(ui, |ui| ui.vertical(|ui| self.gains_ui(ui, cx, phone)));
            });
        } else {
            egui::Grid::new("pano-hop").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                self.hop_rows_a(ui, cx, run);
                self.hop_rows_b(ui, cx, run, phone);
            });
            ui.separator();
            self.gains_ui(ui, cx, phone);
        }
        if run {
            ui.label(RichText::new("The hopping options apply at the next start.").weak());
        }
    }

    /// Sample rate, settling time, relative bandwidth, walk strategy and
    /// partitioning: the first column of SigDigger's window.
    fn hop_rows_a(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, run: bool) {
        let snap = cx.snapshot;
        let name = ui.label("Sample rate");
        let rates: &[f64] = if snap.rates.is_empty() { &COMMON_RATES } else { &snap.rates };
        let now = if snap.sample_rate > 0.0 { msps(snap.sample_rate) } else { "Auto".to_owned() };
        let asked = snap.rate_request;
        let mut pick = None;
        ui.add_enabled_ui(!run, |ui| {
            egui::ComboBox::from_id_salt("pano-rate")
                .selected_text(now)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(asked.is_none(), "Auto (the mode's rate)").clicked() {
                        pick = Some(None);
                    }
                    for &r in rates {
                        if ui.selectable_label(asked.is_some_and(|a| (a - r).abs() <= 1.0), msps(r)).clicked() {
                            pick = Some(Some(r));
                        }
                    }
                })
                .response
                .on_hover_text("The radio's sample rate: a higher one covers more per step, so a pass is faster. It is the rate of this mode on the RX tab too.")
                .on_disabled_hover_text("Stop the panorama to change the rate")
                .labelled_by(name.id);
        });
        if let Some(p) = pick {
            cx.send(Command::SetSampleRate(p));
        }
        ui.end_row();

        let s = &mut self.saved;
        let name = ui.label("Settling time");
        ui.add_enabled(
            !run,
            egui::Slider::new(&mut s.settle_ms, 0.0..=100.0)
                .suffix(" ms")
                .custom_formatter(|v, _| if v <= 0.0 { "radio".into() } else { format!("{v:.0}") }),
        )
        .on_hover_text("Samples dropped after each retune. Raise it if steps show the signals of the step before. Leftmost: the radio's own.")
        .labelled_by(name.id);
        ui.end_row();

        let name = ui.label("Relative BW");
        // 25 on the slider is "the radio's own", 30 to 90 % a part of one's own
        let mut keep = if s.keep_pct > 0.0 { s.keep_pct } else { 25.0 };
        ui.add_enabled(
            !run,
            egui::Slider::new(&mut keep, 25.0..=90.0)
                .step_by(5.0)
                .suffix(" %")
                .custom_formatter(|v, _| if v < 30.0 { "radio".into() } else { format!("{v:.0}") }),
        )
        .on_hover_text("The middle part of each capture that is used. Leftmost: the radio's own (75-85 %). Less keeps the flat middle of the radio's filter, but needs more steps. Over the radio's own shows its filter edges.")
        .labelled_by(name.id);
        s.keep_pct = if keep < 30.0 { 0.0 } else { keep };
        ui.end_row();

        let name = ui.label("Walk strategy");
        let walk = |r: bool| if r { "Stochastic" } else { "Progressive" };
        ui.add_enabled_ui(!run, |ui| {
            egui::ComboBox::from_id_salt("pano-walk")
                .selected_text(walk(s.random))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.random, true, walk(true));
                    ui.selectable_value(&mut s.random, false, walk(false));
                })
                .response
                .on_hover_text("Stochastic: the steps in a new random order every pass, so the whole range fills at once. Progressive: low to high, a moving edge.")
                .labelled_by(name.id);
        });
        ui.end_row();

        let name = ui.label("Partitioning");
        let part = |c: bool| if c { "Continuous" } else { "Discrete" };
        ui.add_enabled_ui(!run, |ui| {
            egui::ComboBox::from_id_salt("pano-part")
                .selected_text(part(s.continuous))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.continuous, true, part(true));
                    ui.selectable_value(&mut s.continuous, false, part(false));
                })
                .response
                .on_hover_text("Continuous: each visit tunes the step to a new random point that still holds it, so the filter edges and the centre spike average out. Discrete: every step always at the same centre.")
                .labelled_by(name.id);
        });
        ui.end_row();
    }

    /// Resolution, dwell and the LNB / converter.
    fn hop_rows_b(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, run: bool, phone: bool) {
        let s = &mut self.saved;
        let res = |k: f64| if k > 0.0 { format!("{k} kHz") } else { "Automatic".to_owned() };
        let name = ui.label("Resolution");
        ui.add_enabled_ui(!run, |ui| {
            egui::ComboBox::from_id_salt("pano-res")
                .selected_text(res(s.res_khz))
                .show_ui(ui, |ui| {
                    for k in RESOLUTIONS {
                        ui.selectable_value(&mut s.res_khz, k, res(k));
                    }
                })
                .response
                .on_hover_text("The width of one bin. Automatic: about 4000 bins over the range, so a 3 MHz range gets bins under 1 kHz.")
                .labelled_by(name.id);
        });
        ui.end_row();

        let name = ui.label("Dwell");
        ui.add_enabled(
            !run,
            egui::Slider::new(&mut s.dwell_ms, 0.0..=100.0)
                .suffix(" ms")
                .custom_formatter(|v, _| if v <= 0.0 { "auto".into() } else { format!("{v:.0}") }),
        )
        .on_hover_text("Samples per step: longer averages more and shows weaker signals, but a pass takes longer. Auto: about a quarter second a pass, so small ranges average several FFTs a step.")
        .labelled_by(name.id);
        ui.end_row();

        // the rows label their own controls (Converter ..., LO, ppm)
        ui.label("LNB / converter");
        // the converter of the radio settings; a change goes to the app's settings
        let seen = cx.snapshot.radio.converter.clone();
        if self.conv_seen.as_ref() != Some(&seen) {
            self.conv = seen.clone();
            self.conv_seen = Some(seen);
        }
        let before = self.conv.clone();
        let rf = cx.center + cx.offset;
        ui.add_enabled_ui(!run, |ui| {
            ui.push_id("pano-conv", |ui| {
                ui.vertical(|ui| {
                    if !phone {
                        ui.set_max_width(280.0);
                    }
                    crate::widgets::radio_settings::converter_part(ui, &mut self.conv, rf);
                })
            })
        });
        if self.conv != before {
            cx.set_converter(self.conv.clone());
        }
        ui.end_row();
    }

    /// The radio's gains (one slider, or one for each stage) and its
    /// automatic gain; the same values as the left panel's Gain section.
    /// The RF amplifier is not here: only the Radio tab switches it.
    fn gains_ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>, phone: bool) {
        ui.label(RichText::new("Device gains").strong());
        let snap = cx.snapshot;
        let auto = snap.gain.is_none();
        let mut agc = auto;
        let h = if phone { TOUCH_H } else { 0.0 };
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(&mut agc, "Radio AGC")
                .on_hover_text("On: the radio sets its own gain. Off: the gains below.")
                .changed()
            {
                let manual = self.gain_manual.unwrap_or(30.0);
                cx.send(Command::SetGain(if agc { None } else { Some(manual) }));
            }
            if !snap.gain_stages.is_empty()
                && ui
                    .add_enabled(!auto, egui::Button::new("Reset").min_size(vec2(0.0, h)))
                    .on_hover_text("Each stage follows the one gain again")
                    .clicked()
            {
                for st in &snap.gain_stages {
                    cx.send(Command::SetGainStage { key: st.key.clone(), value: None });
                }
            }
        });
        if let Some(g) = snap.gain {
            self.gain_manual = Some(g);
        }
        egui::Grid::new("pano-gains").num_columns(2).show(ui, |ui| {
            if snap.gain_stages.is_empty() {
                let name = ui.label("Gain");
                let mut v = match &self.gain_drag {
                    Some((k, v)) if k.is_empty() => *v,
                    _ => snap.gain.unwrap_or(self.gain_manual.unwrap_or(30.0)),
                };
                let r = ui
                    .add_enabled(!auto, egui::Slider::new(&mut v, 0.0..=50.0).suffix(" dB").step_by(0.5))
                    .on_disabled_hover_text("Turn Radio AGC off to set the gain")
                    .labelled_by(name.id);
                self.gain_drag = if r.dragged() { Some((String::new(), v)) } else { self.gain_drag.take().filter(|(k, _)| !k.is_empty()) };
                // sent when let go (a drag would send a gain each frame)
                if (r.changed() && !r.dragged()) || r.drag_stopped() {
                    cx.send(Command::SetGain(Some(v)));
                }
                ui.end_row();
                return;
            }
            for st in &snap.gain_stages {
                let name = ui.label(&st.label);
                let mut v = match &self.gain_drag {
                    Some((k, v)) if *k == st.key => *v,
                    _ => st.value,
                };
                let unit = if st.unit.is_empty() { String::new() } else { format!(" {}", st.unit) };
                let r = ui
                    .add_enabled(!auto, egui::Slider::new(&mut v, st.min..=st.max).step_by(f64::from(st.step)).suffix(unit))
                    .on_disabled_hover_text("Turn Radio AGC off to set this stage")
                    .labelled_by(name.id);
                if r.dragged() {
                    self.gain_drag = Some((st.key.clone(), v));
                } else if self.gain_drag.as_ref().is_some_and(|(k, _)| *k == st.key) {
                    self.gain_drag = None;
                }
                if (r.changed() && !r.dragged()) || r.drag_stopped() {
                    cx.send(Command::SetGainStage { key: st.key.clone(), value: Some(st.snap(v)) });
                }
                ui.end_row();
            }
        });
        if !snap.running {
            ui.label(RichText::new("Start the radio to see its gain stages.").weak());
        }
    }

    /// Export as, the palette, the band plan, the trace, the waterfall
    /// levels, and the Selected / Bandwidth / Frames readouts.
    fn picture_row(&mut self, ui: &mut Ui, _cx: &mut PanelCtx<'_>, phone: bool) {
        let h = if phone { TOUCH_H } else { 0.0 };
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(self.snap.traces.is_some(), |ui| {
                ui.menu_button("Export as…", |ui| {
                    if ui.add(egui::Button::new("Spectrum as CSV…").min_size(vec2(0.0, h))).clicked() {
                        ui.close();
                        self.save_csv();
                    }
                    if ui.add(egui::Button::new("Waterfall as PNG…").min_size(vec2(0.0, h))).clicked() {
                        ui.close();
                        self.save_png();
                    }
                })
                .response
                .on_hover_text("The spectrum of the range (MHz, live, average and peak dBFS) or a picture of the waterfall")
                .on_disabled_hover_text("Start the panorama first");
            });
            let plans = self.plans();
            let s = &mut self.saved;
            let name = ui.label("Palette");
            egui::ComboBox::from_id_salt("pano-colors")
                .selected_text(s.colors.name())
                .show_ui(ui, |ui| {
                    for m in ColorMap::ALL {
                        ui.selectable_value(&mut s.colors, m, m.name());
                    }
                })
                .response
                .labelled_by(name.id);
            let shown = plans.iter().find(|p| p.id == s.bandplan).map_or("(No band plan)".to_owned(), |p| p.name.clone());
            let name = ui.label("Band plan");
            egui::ComboBox::from_id_salt("pano-bandplan")
                .selected_text(shown)
                .width(if phone { 150.0 } else { 180.0 })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.bandplan, String::new(), "(No band plan)");
                    for p in plans.iter() {
                        ui.selectable_value(&mut s.bandplan, p.id.clone(), &p.name);
                    }
                })
                .response
                .on_hover_text("The bands of a plan over the spectrum (Data > Band plans has them, and your own)")
                .labelled_by(name.id);
            let name = ui.label("Show");
            egui::ComboBox::from_id_salt("pano-trace")
                .selected_text(s.trace.name())
                .show_ui(ui, |ui| {
                    for t in Trace::ALL {
                        ui.selectable_value(&mut s.trace, t, t.name());
                    }
                })
                .response
                .labelled_by(name.id);
            ui.menu_button("Levels…", |ui| {
                ui.spacing_mut().slider_width = 160.0;
                ui.add(egui::Slider::new(&mut s.below_db, -20.0..=30.0).text("noise brightness dB"))
                    .on_hover_text("Where black sits, in dB under the noise floor of each line: more shows the noise (and weak signals) brighter, less hides it.");
                ui.add(egui::Slider::new(&mut s.span_db, 10.0..=100.0).text("contrast dB"))
                    .on_hover_text("The dB from the darkest to the brightest colour");
                ui.add(
                    egui::Slider::new(&mut s.line_s, 0.0..=5.0)
                        .logarithmic(true)
                        .smallest_positive(0.05)
                        .text("s per line")
                        .custom_formatter(|v, _| if v <= 0.0 { "auto".into() } else { format!("{v:.2}") }),
                )
                .on_hover_text("Time between two waterfall lines. Auto: a quarter of a pass (0.1 to 5 s). A line never repeats a pass with nothing new.");
            })
            .response
            .on_hover_text("Waterfall brightness, contrast and line time");
            if !phone {
                ui.separator();
                self.readouts_ui(ui);
            }
        });
        if phone {
            // a row of their own: a readout never breaks in the middle
            ui.horizontal_wrapped(|ui| self.readouts_ui(ui));
        }
    }

    fn readouts_ui(&self, ui: &mut Ui) {
        let (sel, bw, frames) = self.readouts();
        ui.label(RichText::new(format!("Selected {sel}")).monospace()).on_hover_text("The marker's frequency");
        ui.label(RichText::new(format!("Bandwidth {bw}")).monospace()).on_hover_text("The width of the spectrum on the screen");
        ui.label(RichText::new(format!("Frames {frames}")).monospace()).on_hover_text("Steps measured since the start");
    }

    /// The readouts: the marker's frequency, the width on the screen and
    /// the steps measured.
    pub(super) fn readouts(&self) -> (String, String, u64) {
        let sel = self.marker.map_or_else(|| "--".to_owned(), |m| format!("{:.4} MHz", m / 1e6));
        let width = match (self.view, self.snap.traces.as_ref()) {
            (Some((a, b)), _) => Some(b - a),
            (None, Some(t)) if t.bins() > 1 => {
                let (a, b) = super::draw::full_range(t);
                Some(b - a)
            }
            _ => None,
        };
        let bw = width.map_or_else(|| "--".to_owned(), |w| format!("{w:.5} MHz"));
        (sel, bw, self.snap.stats.steps)
    }

    fn status_ui(&self, ui: &mut Ui) {
        let s = &self.snap;
        let Some(p) = s.plan else {
            if !self.running() {
                let span = rusty_air_sdr_scan::fastscan::span_of(&rusty_air_sdr_scan::fastscan::parse_ranges(&self.saved.bands, 6.25))
                    .map_or(0.0, |r| r.width());
                let text = if self.saved.full_range {
                    "Stopped. Full device range: the bins follow its width.".to_owned()
                } else {
                    format!("Stopped. Bins will be {:.2} kHz wide.", auto_res_khz(self.saved.res_khz, span))
                };
                ui.label(RichText::new(text).weak());
            }
            return;
        };
        let state = match (s.running, s.phase) {
            (false, _) => "Stopped",
            (true, ScanPhase::WaitingForSource) => "Waiting for the radio",
            (true, _) => "Running",
        };
        let pass = if s.stats.pass_s > 0.0 {
            format!("{:.2} s a pass ({:.0} MHz/s)", s.stats.pass_s, s.stats.mhz_per_s)
        } else {
            format!("about {:.2} s a pass", p.est_pass_s)
        };
        ui.label(
            RichText::new(format!(
                "{state}: {} | {:.3}-{:.3} MHz | {} steps of {:.2} MHz | {:.2} kHz bins | {pass}",
                s.radio,
                p.start_hz / 1e6,
                p.stop_hz / 1e6,
                p.hops,
                p.step_hz / 1e6,
                p.bin_hz / 1e3,
            ))
            .weak(),
        );
    }

    fn save_csv(&mut self) {
        let Some(t) = self.snap.traces.clone() else {
            self.msg = "Nothing to save yet: start the panorama first.".into();
            return;
        };
        let Some(p) = crate::filedlg::FileDialog::new()
            .set_title("Save the panorama")
            .set_file_name("panorama.csv")
            .add_filter("CSV", &["csv"])
            .save_file()
        else {
            return;
        };
        let db = |v: f32| if v <= NO_DB { String::new() } else { format!("{v:.1}") };
        let mut csv = String::from("freq_mhz,live_dbfs,average_dbfs,peak_dbfs\n");
        for i in (0..t.bins()).filter(|&i| !t.mask.get(i).copied().unwrap_or(false)) {
            csv.push_str(&format!("{:.6},{},{},{}\n", t.freq_of(i) / 1e6, db(t.cur[i]), db(t.avg[i]), db(t.max[i])));
        }
        self.msg = match std::fs::write(&p, csv) {
            Ok(()) => format!("Saved {}", p.display()),
            Err(e) => format!("Cannot write {}: {e}", p.display()),
        };
    }

    fn save_png(&mut self) {
        let Some(img) = self.waterfall_image() else {
            self.msg = "No waterfall yet: let the panorama run a few passes first.".into();
            return;
        };
        let Some(p) = crate::filedlg::FileDialog::new()
            .set_title("Save the panorama waterfall")
            .set_file_name("panorama.png")
            .add_filter("PNG", &["png"])
            .save_file()
        else {
            return;
        };
        self.msg = match crate::shot::save_png(&p, &img) {
            Ok(()) => format!("Saved {} ({} x {}, newest line on top)", p.display(), img.width(), img.height()),
            Err(e) => format!("Cannot write {e}"),
        };
    }
}
