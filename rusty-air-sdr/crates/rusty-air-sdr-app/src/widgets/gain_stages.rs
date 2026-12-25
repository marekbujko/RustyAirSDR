// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The gain of the open radio, one slider for each of its stages (LNA,
//! mixer, VGA ...) or one Gain slider when it reports none. Drawn by the
//! left panel's Gain section and by Settings > Radio > Gain, so that both
//! show the same controls.

use crate::settings::Settings;
use egui::{Id, Ui};
use rusty_air_sdr_core::GainStage;

/// Where the app leaves the stages of the open radio for the Settings
/// window, whose rows see only the settings.
fn stages_id() -> Id {
    Id::unique("open-radio-gain-stages")
}

/// Keeps the stages of the open radio for `stored`.
pub fn store(ctx: &egui::Context, stages: &[GainStage]) {
    ctx.data_mut(|d| d.insert_temp(stages_id(), stages.to_vec()));
}

/// The stages that `store` kept (none: one Gain slider).
pub fn stored(ctx: &egui::Context) -> Vec<GainStage> {
    ctx.data(|d| d.get_temp::<Vec<GainStage>>(stages_id())).unwrap_or_default()
}

/// The one Gain slider. `now`: the gain the radio reports.
pub fn gain_slider(ui: &mut Ui, s: &mut Settings, now: Option<f32>) -> egui::Response {
    ui.add_enabled(!s.gain_auto, egui::Slider::new(&mut s.gain_db, 0.0..=50.0).suffix(" dB").step_by(0.5))
        .on_hover_text(match now {
            Some(g) if !s.gain_auto && (g - s.gain_db).abs() > 0.25 => format!("Gain of the radio. The radio has {g:.1} dB now."),
            _ => "Gain of the radio (sent at most 5 times per second while you drag)".to_owned(),
        })
        .on_disabled_hover_text("Set Auto gain to Off to set the gain")
}

/// One slider for each gain stage, as rows of a two-column grid (name,
/// slider), in the place of the one Gain slider. With automatic gain they
/// show what the radio has ("auto" where the radio does not tell). The first
/// change by hand keeps the other stages where they are.
pub fn stage_rows(ui: &mut Ui, s: &mut Settings, stages: &[GainStage]) {
    let mut changed = None;
    for st in stages {
        let mut v = match s.stage_gains.get(&st.key) {
            Some(&v) if !s.gain_auto => st.snap(v),
            _ => st.value,
        };
        ui.weak(&st.label);
        let unit = if st.unit.is_empty() { String::new() } else { format!(" {}", st.unit) };
        // a value the user set goes to the radio: until then the radio's AGC has the stage
        let by_radio = st.auto && (s.gain_auto || !s.stage_gains.contains_key(&st.key));
        let mut slider = egui::Slider::new(&mut v, st.min..=st.max).step_by(f64::from(st.step)).suffix(unit);
        if by_radio {
            slider = slider.custom_formatter(|_, _| "auto".to_owned());
        }
        let hover = if by_radio {
            format!("{} of the radio: its own automatic gain sets it and does not tell the value", st.label)
        } else if st.unit.is_empty() {
            format!("{} of the radio, in the steps of its chip ({} is the most gain)", st.label, st.max)
        } else {
            format!("{} of the radio, in steps of {} {}", st.label, st.step, st.unit)
        };
        let off = if by_radio { hover.clone() + ". " } else { String::new() } + "Set Auto gain to Off to set this stage";
        let r = ui.add_enabled(!s.gain_auto, slider).on_hover_text(hover).on_disabled_hover_text(off);
        if r.changed() {
            changed = Some((st.key.clone(), v));
        }
        ui.end_row();
    }
    if let Some((key, v)) = changed {
        // not those of the radio's AGC: their value is not known
        for st in stages.iter().filter(|st| !st.auto) {
            s.stage_gains.entry(st.key.clone()).or_insert(st.value);
        }
        s.stage_gains.insert(key, v);
    }
}

/// The gain in a Settings row: the stages of the open radio (from
/// `stored`) or the one Gain slider.
pub fn settings_row(ui: &mut Ui, s: &mut Settings) {
    let stages = stored(ui.ctx());
    if stages.is_empty() {
        gain_slider(ui, s, None);
    } else {
        egui::Grid::new("settings-gain-stages").num_columns(2).show(ui, |ui| stage_rows(ui, s, &stages));
    }
}
