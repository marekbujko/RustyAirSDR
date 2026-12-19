// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Band scan tab itself: band list, Scan / Stop, progress and the multiplexes found.

use super::{BandScan, ScanBand};
use egui::{RichText, Ui};

/// What a tap in the tab asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum UiAction {
    Start,
    Stop,
    Tune(f64),
    /// Tune and play this service (the mode's "service" setting).
    Play(f64, String),
}

impl BandScan {
    /// The tab of `mode` with the radio `source` (see [`super::Scope`]). `can`: None when a scan can start, else why
    /// not.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        mode: &str,
        source: &str,
        can: Option<&str>,
    ) -> Option<UiAction> {
        let mut act = None;
        let h = if self.phone { 44.0 } else { 0.0 };
        let button = |ui: &mut Ui, text: &str, on: bool, why: &str| {
            ui.add_enabled(on, egui::Button::new(text).min_size(egui::vec2(0.0, h)))
                .on_disabled_hover_text(why)
        };
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Steps the radio through the standard channels of a band and lists every multiplex it finds. \
                     Each channel takes a few seconds; one with a signal takes longer.",
                )
                .weak(),
            )
            .wrap(),
        );
        let running = self.running();
        let bands: Vec<String> = self.bands(mode).iter().map(ScanBand::title).collect();
        let mut pick = self.band.min(bands.len().saturating_sub(1));
        ui.add_enabled_ui(!running, |ui| {
            egui::ComboBox::from_id_salt("band-scan-band")
                .width(ui.available_width().min(380.0))
                .selected_text(bands.get(pick).cloned().unwrap_or_else(|| "No band".into()))
                .show_ui(ui, |ui| {
                    for (i, b) in bands.iter().enumerate() {
                        ui.selectable_value(&mut pick, i, b);
                    }
                });
        });
        self.band = pick;
        ui.horizontal_wrapped(|ui| {
            if running {
                if button(ui, "Stop band scan", true, "").clicked() {
                    act = Some(UiAction::Stop);
                }
            } else if button(
                ui,
                "Start band scan",
                can.is_none() && !bands.is_empty(),
                can.unwrap_or("No band for this mode"),
            )
            .clicked()
            {
                act = Some(UiAction::Start);
            }
        });
        if let Some(why) = can.filter(|_| !running) {
            // a phone has no hover: say it
            ui.add(egui::Label::new(RichText::new(why).weak()).wrap());
        }
        if let Some((i, label, hz, n)) = self.progress() {
            ui.add(
                egui::ProgressBar::new(i as f32 / n.max(1) as f32).text(format!(
                    "Channel {label} ({:.3} MHz), {} of {n}",
                    hz / 1e6,
                    i + 1
                )),
            );
        }
        if !self.note.is_empty() {
            ui.label(&self.note);
        }
        ui.separator();
        let found = match self.results(mode, source) {
            Ok(f) => f.to_vec(),
            Err(scope) => {
                // the results of another mode, radio or band: their Play / Tune would be wrong here
                let why = if scope.mode != mode {
                    format!(
                        "The last band scan was in {}: its results are not shown here.",
                        scope.mode.to_uppercase()
                    )
                } else if scope.source != source {
                    "The last band scan was with another radio: its results are not shown here."
                        .to_owned()
                } else {
                    format!(
                        "The last band scan was of {}: pick that band to see its results.",
                        scope.band
                    )
                };
                ui.add(egui::Label::new(RichText::new(why).weak()).wrap());
                return act;
            }
        };
        if found.is_empty() {
            ui.weak(if running {
                "Nothing found yet."
            } else {
                "No band scan results yet."
            });
            return act;
        }
        let play = mode == "dab";
        egui::ScrollArea::vertical()
            .id_salt("band-scan-found")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (k, f) in found.iter().enumerate() {
                    ui.push_id(k, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("{} {:.3} MHz", f.label, f.hz / 1e6))
                                    .strong(),
                            );
                            ui.label(if f.name.is_empty() {
                                "signal found, no name decoded".to_owned()
                            } else {
                                f.name.clone()
                            });
                            if let Some(s) = f.snr_db {
                                ui.weak(format!("SNR {s:.0} dB"));
                            }
                            if button(ui, "Tune", !running, "Stop the band scan first").clicked() {
                                act = Some(UiAction::Tune(f.hz));
                            }
                        });
                        if f.name.is_empty() && !f.status.is_empty() {
                            ui.add(
                                egui::Label::new(RichText::new(&f.status).weak().small()).wrap(),
                            );
                        }
                        for s in &f.services {
                            ui.horizontal_wrapped(|ui| {
                                ui.add_space(12.0);
                                if play {
                                    let r = button(
                                        ui,
                                        &format!("Play {}", s.name),
                                        !running && !s.id.is_empty(),
                                        if running {
                                            "Stop the band scan first"
                                        } else {
                                            "No service id was heard in the band scan: Tune to the multiplex and pick the service there"
                                        },
                                    );
                                    if r.clicked() {
                                        act = Some(UiAction::Play(f.hz, s.id.clone()));
                                    }
                                } else {
                                    ui.label(&s.name);
                                }
                                if !s.info.is_empty() {
                                    ui.weak(&s.info);
                                }
                            });
                        }
                        ui.separator();
                    });
                }
            });
        act
    }
}
