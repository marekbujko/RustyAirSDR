// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The time machine: the IQ ring and its clips.

use super::*;

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(super) struct TmSaved {
    on: bool,
    seconds: f64,
    decimate: u32,
    budget_mb: u32,
    pre: f64,
    post: f64,
    dir: String,
}

impl Default for TmSaved {
    fn default() -> Self {
        TmSaved {
            on: false,
            seconds: 30.0,
            decimate: 1,
            budget_mb: 1024,
            pre: 30.0,
            post: 5.0,
            dir: default_dir("Recordings"),
        }
    }
}

/// The line about a radio that was lost and came back goes when Rewind holds this much again.
const BACK_LINE_S: f64 = 10.0;

/// A radio that is lost takes the history with it when it comes back: its samples do not follow the ones of before.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
enum Lost {
    #[default]
    No,
    /// The radio is lost, and Rewind holds these seconds.
    Holds(f64),
    /// It came back: Rewind started again.
    Back,
}

#[derive(Default)]
pub(super) struct TimeMachinePanel {
    lost: Lost,
    tm: TimeMachine,
    s: TmSaved,
    rate: f64,
    /// The radio gives 8 bits; the last one, while none is open.
    coarse: bool,
    /// The clips whose end was looked at (see `tell_empty`).
    looked: u32,
    error: String,
}

impl TimeMachinePanel {
    pub(super) fn apply(&mut self, rate: f64) {
        self.rate = rate;
        if self.s.on && rate > 0.0 {
            self.tm.configure(
                self.s.seconds,
                rate,
                self.s.decimate.max(1),
                self.s.budget_mb,
                if self.coarse { 8 } else { 0 },
            );
        } else {
            self.tm.off();
        }
    }
}

impl TimeMachinePanel {
    /// Each frame: whether the radio was lost and came back.
    fn watch(&mut self, running: bool, failed: bool) {
        let st = self.tm.stats();
        let has = st.filled_seconds;
        self.lost = match self.lost {
            _ if !running || !st.enabled => Lost::No,
            _ if failed && has > 0.0 => Lost::Holds(has),
            Lost::Holds(s) if !failed && has < s => Lost::Back,
            Lost::Back if has >= BACK_LINE_S.min(st.window_seconds) => Lost::No,
            l => l,
        };
    }

    /// A clip that holds nothing is told once: the Record section can be out of sight.
    fn tell_empty(&mut self) {
        let st = self.tm.stats();
        if std::mem::replace(&mut self.looked, st.saves) != st.saves
            && let Some(e) = st.empty
        {
            crate::panels::late::failed(&format!("The Rewind clip: {e}"));
        }
    }

    /// Why the history is gone, and what became of the last clip, beside the button that saves it.
    fn clip_lines(&self, ui: &mut Ui, st: &rusty_air_sdr_audio::TimeMachineStats) {
        if self.lost == Lost::Back {
            ui.add(egui::Label::new(egui::RichText::new("The radio came back: Rewind starts again.").weak()).wrap());
        }
        if st.saving {
            ui.add(egui::ProgressBar::new((st.save_pct / 100.0) as f32).desired_width(200.0_f32.min(ui.available_width())));
        } else if st.saves > 0 && self.error.is_empty() && st.error.is_empty() {
            let name = st.last_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let line = saved_line(st.last_seconds, &name, st.early);
            ui.add(egui::Label::new(egui::RichText::new(line).weak()).wrap()).on_hover_text(st.last_path.to_string_lossy());
            if let Some(e) = st.empty {
                iq_format::warn(ui, &e.to_string());
            }
        }
        for e in [&st.error, &self.error] {
            if !e.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
        }
    }

    pub(super) fn save_clip(&mut self, cx: &PanelCtx<'_>, st: &rusty_air_sdr_audio::TimeMachineStats) {
        let moved = match ready_dir(&mut self.s.dir, "Recordings") {
            Ok(m) => m,
            Err(e) => {
                self.error = e;
                return;
            }
        };
        let name = iq_file_name(
            cx.mode.0,
            cx.center,
            st.stored_rate,
            st.format.unwrap_or(IqFormat::CI16),
            "",
            Utc::now(),
        );
        let p = Path::new(&self.s.dir).join(format!("rewind_{name}"));
        self.error = self
            .tm
            .trigger(&p, self.s.pre, self.s.post, cx.center, true)
            .err()
            .or(moved)
            .unwrap_or_default();
    }
}

/// The line of a saved clip; `early`: why it is shorter than asked.
fn saved_line(seconds: f64, name: &str, early: Option<&str>) -> String {
    let why = early.map(|w| format!(". It ends early: {w}.")).unwrap_or_default();
    format!("Saved: clip, {seconds:.1} s, {name}{why}")
}

impl Panel for TimeMachinePanel {
    fn id(&self) -> &'static str {
        "audio_time_machine"
    }
    fn title(&self) -> &str {
        "Time machine (IQ rewind)"
    }
    fn group(&self) -> PanelGroup {
        PanelGroup::Radio
    }
    fn attach(&mut self, engine: &mut EngineHost<'_>) {
        engine.add_tap(self.tm.tap());
    }
    fn tick(&mut self, cx: &mut PanelCtx<'_>) {
        crate::filedlg::end_access_text(&mut self.error);
        let r = cx.snapshot.sample_rate;
        // after Stop no source is open: what is in memory can still be saved
        let coarse = cx.snapshot.controls.map_or(self.coarse, |c| c.bits == 8);
        if r != self.rate || coarse != self.coarse {
            self.coarse = coarse;
            self.apply(r);
        }
        self.tell_empty();
        self.watch(cx.snapshot.running, cx.snapshot.failed);
    }
    fn slot_ui(&mut self, slot: Slot, ui: &mut Ui, cx: &mut PanelCtx<'_>) -> bool {
        if slot != Slot::Record {
            return false;
        }
        let st = self.tm.stats();
        ui.horizontal(|ui| {
            if ui
                .toggle_value(&mut self.s.on, "Rewind")
                .on_hover_text("Keep the last seconds of IQ in memory (time machine)")
                .changed()
            {
                self.apply(cx.snapshot.sample_rate);
            }
            if ui
                .add_enabled(st.enabled && !st.saving, egui::Button::new("Clip"))
                .on_hover_text("Save the IQ that is in memory (and a few seconds more) to a file")
                .on_disabled_hover_text("Turn Rewind on first")
                .clicked()
            {
                self.save_clip(cx, &st);
            }
            if st.enabled {
                ui.weak(format!("{:.0} s", st.filled_seconds));
            }
            if crate::widgets::phone_bar::small_button(ui, "…")
                .on_hover_text("Time machine settings")
                .clicked()
            {
                cx.open_panel("audio_time_machine");
            }
        });
        self.clip_lines(ui, &st);
        true
    }
    fn recording(&self) -> bool {
        self.tm.stats().saving
    }
    fn stop_all(&mut self) {
        self.tm.finish();
    }
    fn exit_wait(&mut self, end: std::time::Instant) {
        self.tm.finish_by(end);
    }
    fn ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>) {
        crate::widgets::sheet::phone(ui);
        ui.label("Keeps the last seconds of the radio's IQ in memory, so you can save what already went past.");
        let mut ch = ui.checkbox(&mut self.s.on, "On").changed();
        ui.horizontal_wrapped(|ui| {
            ch |= ui
                .add(
                    egui::DragValue::new(&mut self.s.seconds)
                        .range(1.0..=3600.0)
                        .prefix("keep ")
                        .suffix(" s"),
                )
                .on_hover_text("How many seconds stay in memory")
                .changed();
            ch |= ui
                .add(
                    egui::DragValue::new(&mut self.s.decimate)
                        .range(1..=64)
                        .prefix("rate 1/"),
                )
                .on_hover_text("Keep only this part of the sample rate: a narrower band around the centre, for less memory. An 8-bit radio needs twice the memory per sample then, because the result has finer steps")
                .changed();
            ch |= ui
                .add(
                    egui::DragValue::new(&mut self.s.budget_mb)
                        .range(16..=16384)
                        .suffix(" MB max"),
                )
                .changed();
        });
        if ch {
            self.apply(cx.snapshot.sample_rate);
        }
        let st = self.tm.stats();
        if st.enabled {
            ui.label(format!(
                "{:.0} of {:.0} s in memory ({}, {}), {:.0} samples/s",
                st.filled_seconds,
                st.window_seconds,
                mb(st.bytes),
                st.format.map_or("", rusty_air_sdr_audio::iqrec::extension),
                st.stored_rate
            ));
        }
        folder_row(ui, "Folder:", &mut self.s.dir, &default_dir("Recordings"));
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::DragValue::new(&mut self.s.pre)
                    .range(0.0..=3600.0)
                    .prefix("before ")
                    .suffix(" s"),
            );
            ui.add(
                egui::DragValue::new(&mut self.s.post)
                    .range(0.0..=600.0)
                    .prefix("after ")
                    .suffix(" s"),
            );
            if ui
                .add_enabled(st.enabled && !st.saving, egui::Button::new("Save"))
                .clicked()
            {
                self.save_clip(cx, &st);
            }
            if crate::widgets::act_button(ui, "Discard", st.filled_seconds > 0.0, "Nothing kept yet").clicked() {
                self.tm.discard();
            }
        });
        self.clip_lines(ui, &st);
    }
    fn save(&self) -> Option<String> {
        serde_json::to_string(&self.s).ok()
    }
    fn load(&mut self, saved: &str) {
        if let Ok(s) = serde_json::from_str(saved) {
            self.s = s;
            self.rate = -1.0;
        }
    }
}

#[cfg(test)]
impl TimeMachinePanel {
    pub(super) fn tap(&self) -> Box<dyn rusty_air_sdr_engine::Tap> {
        self.tm.tap()
    }
    pub(super) fn stats(&self) -> rusty_air_sdr_audio::TimeMachineStats {
        self.tm.stats()
    }
}

/// Rewind of a radio that was lost and came back, at the sample rate `rate` (tests).
#[cfg(test)]
pub(super) fn came_back(rate: f64) -> TimeMachinePanel {
    use rusty_air_sdr_engine::{TapCtx, TapEvent, Tuning};
    let mut p = TimeMachinePanel::default();
    (p.s.on, p.s.seconds) = (true, 20.0);
    p.apply(rate);
    let mut tap = p.tm.tap();
    let tuning = Tuning { mode: rusty_air_sdr_core::ModeId("fm"), center: 1e8, offset: 0.0, source_rate: rate, channel_rate: 48e3, dc_shift: 0.0 };
    let second = vec![rusty_air_sdr_core::Complex32::default(); rate as usize];
    let mut ctx = TapCtx::default();
    let iq = TapEvent::Iq { samples: &second, tuning: &tuning };
    tap.event(&TapEvent::Started, &mut ctx);
    tap.event(&iq, &mut ctx);
    tap.event(&iq, &mut ctx);
    p.watch(true, false);
    assert_eq!(p.lost, Lost::No);
    tap.event(&TapEvent::Stopped, &mut ctx);
    p.watch(true, true);
    // the radio is open again, but gave nothing yet: the history is still there
    p.watch(true, false);
    assert_eq!(p.lost, Lost::Holds(2.0));
    tap.event(&TapEvent::Started, &mut ctx);
    tap.event(&iq, &mut ctx);
    p.watch(true, false);
    assert_eq!(p.lost, Lost::Back);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_that_ends_early_says_what_is_saved_and_why() {
        assert_eq!(saved_line(12.0, "a.cs8", None), "Saved: clip, 12.0 s, a.cs8");
        assert_eq!(saved_line(4.25, "a.cs8", Some("the radio stopped")), "Saved: clip, 4.2 s, a.cs8. It ends early: the radio stopped.");
    }

    #[test]
    fn a_radio_that_came_back_is_told_for_a_while() {
        use rusty_air_sdr_engine::{TapCtx, TapEvent, Tuning};
        let mut p = came_back(1e4);
        let mut tap = p.tm.tap();
        let tuning = Tuning { mode: rusty_air_sdr_core::ModeId("fm"), center: 1e8, offset: 0.0, source_rate: 1e4, channel_rate: 48e3, dc_shift: 0.0 };
        let some = vec![rusty_air_sdr_core::Complex32::default(); 50_000];
        for want in [Lost::Back, Lost::No] {
            tap.event(&TapEvent::Iq { samples: &some, tuning: &tuning }, &mut TapCtx::default());
            p.watch(true, false);
            assert_eq!(p.lost, want, "{}", p.tm.stats().filled_seconds);
        }
        // Stop while the radio is lost: the user knows
        p.watch(true, true);
        assert!(matches!(p.lost, Lost::Holds(_)));
        p.watch(false, true);
        assert_eq!(p.lost, Lost::No);
    }
}
