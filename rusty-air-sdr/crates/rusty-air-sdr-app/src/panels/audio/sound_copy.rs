// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The copy of the receiver's sound on a second output (what was the
//! "Audio output and clean-up" window, review B2 / UX map A1).

use super::*;

/// A copy of the receiver's sound on a second output. The main sound
/// output (the engine's, `Settings::audio_device`) is the one picker of
/// the app; this is only "Also play a copy on ..." under it, for a virtual
/// cable (VAC, VB-Cable) while the speakers keep playing. It has no
/// window: the Listen section draws it (`Slot::SoundOutput`). The copy
/// goes through the same clean-up as the main sound (the mode's Audio
/// cleanup). Saved under the id of the old "Audio output and clean-up"
/// window, whose device and on/off it keeps.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(super) struct OutputSaved {
    /// The output of the copy: an id of the sound output list, or a
    /// device name (saved by the old window); "" is the system default.
    device: String,
    on: bool,
    volume: f32,
    /// False in an old file, where a volume of 0 was "not set".
    #[serde(default)]
    volume_set: bool,
    /// The volume was set: by the first switch-on, which takes the main
    /// volume, or by the user. False in a file of an older version.
    #[serde(default)]
    volume_chosen: bool,
}

impl Default for OutputSaved {
    fn default() -> Self {
        // the first switch-on sets the volume
        OutputSaved { device: String::new(), on: false, volume: 1.0, volume_set: true, volume_chosen: false }
    }
}

/// The output being opened on its own thread (opening waits for the
/// device, up to 5 s): the device asked for, and the result.
type Opening = (String, std::thread::JoinHandle<Result<rusty_air_sdr_audio::AudioOutput, String>>);

/// The time between two reads of the outputs on Android while the copy is on.
const READ_AGAIN: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Default)]
pub(super) struct OutputPanel {
    listen: Listener,
    saved: OutputSaved,
    /// The device the copy plays on now.
    playing: Option<String>,
    opening: Option<Opening>,
    /// The device that failed to open: not tried again until the choice changes.
    failed: Option<String>,
    error: String,
    /// The clean-up the copy has (the main sound's).
    cleanup: Option<CleanupSettings>,
    /// The volume and the output of the main sound.
    main: (f32, String),
    /// The selected device may be listed again before the engine can open it.
    fallback: bool,
    /// The copy's output is the one of the main sound; None: not known yet.
    same: Option<bool>,
    /// Android: when the list of outputs was read last.
    read: Option<std::time::Instant>,
}

impl OutputPanel {
    /// The device the copy should play on; None: off, or it would play on
    /// the output of the main sound, or that is not known yet.
    fn wanted(&self) -> Option<&str> {
        (self.saved.on && self.same == Some(false)).then_some(self.saved.device.as_str())
    }

    /// Finds out if the main sound plays on the output of the copy.
    fn compare(&mut self, ctx: &egui::Context) {
        // Android's default moves to a headset by itself when one is connected, and back
        if cfg!(target_os = "android") && self.saved.on && self.read.is_none_or(|t| t.elapsed() >= READ_AGAIN) {
            self.read = Some(std::time::Instant::now());
            crate::widgets::sound_output::refresh(ctx, false);
        }
        // the list is read only for a copy that is on
        self.same = self.saved.on.then(|| crate::widgets::sound_output::devices(ctx)).and_then(|list| {
            let matches = |device: &str| crate::widgets::sound_output::same_output(&self.saved.device, device, list.as_deref().map(Vec::as_slice));
            // Leave the chosen output free for the engine to reopen, and avoid
            // doubling the sound on the default while it plays instead.
            Some(matches(&self.main.1)? || (self.fallback && matches("")?))
        });
    }

    fn set_volume(&mut self, v: f32) {
        self.saved.volume = if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 };
        self.saved.volume_chosen = true;
        self.listen.ctl().set_volume(self.saved.volume);
    }

    /// Opens, changes or closes the output of the copy as the settings
    /// say; the device opens on a thread of its own, never in the UI.
    fn follow(&mut self) {
        if let Some((dev, h)) = self.opening.take_if(|(_, h)| h.is_finished()) {
            let res = h.join().unwrap_or_else(|_| Err("the audio thread stopped".into()));
            if self.wanted() == Some(dev.as_str()) {
                match res.and_then(|out| self.listen.run_on(out)) {
                    Ok(()) => {
                        self.playing = Some(dev);
                        self.error.clear();
                    }
                    Err(e) => {
                        self.error = e;
                        self.failed = Some(dev);
                    }
                }
            }
        }
        if self.opening.is_some() {
            return;
        }
        let want = self.wanted().map(str::to_owned);
        if want == self.playing {
            return;
        }
        if self.playing.take().is_some() {
            self.listen.stop();
        }
        let Some(dev) = want else {
            self.failed = None;
            self.error.clear();
            return;
        };
        if self.failed.as_deref() == Some(dev.as_str()) {
            return;
        }
        self.failed = None;
        let ctl = self.listen.ctl().clone();
        let d = dev.clone();
        match std::thread::Builder::new()
            .name("sound-copy-open".into())
            .spawn(move || rusty_air_sdr_audio::AudioOutput::open_on(&d, true, ctl, 0.5))
        {
            Ok(h) => self.opening = Some((dev, h)),
            Err(e) => {
                self.error = format!("cannot start the audio thread: {e}");
                self.failed = Some(dev);
            }
        }
    }

    /// The controls of the copy, under the main sound output picker.
    fn copy_ui(&mut self, ui: &mut Ui, s: &rusty_air_sdr_engine::Snapshot) {
        if ui
            .checkbox(&mut self.saved.on, "Also play a copy on a second output")
            .on_hover_text(
                "The sound of the tuned channel on one more output, for example a virtual cable (VAC, VB-Cable) \
                 for a decoder program while the speakers keep playing. To send the sound only \
                 to the cable, pick the cable as the Sound output above.",
            )
            .changed()
        {
            self.failed = None;
            if self.saved.on && !self.saved.volume_chosen {
                self.set_volume(self.main.0);
            }
            self.compare(ui.ctx());
        }
        if !self.saved.on {
            return;
        }
        // as wide as the main picker's row allows; the phone's More tab is wider
        let w = (ui.available_width() - 16.0).clamp(120.0, 300.0);
        if crate::widgets::sound_output::picker(ui, &mut self.saved.device, Some(w), "copy") {
            self.failed = None;
            self.compare(ui.ctx());
        }
        if self.same == Some(true) {
            let t = "This output already plays the sound. Pick another output for the copy.";
            ui.add(egui::Label::new(egui::RichText::new(t).color(ui.visuals().warn_fg_color)).wrap());
        }
        ui.horizontal(|ui| {
            let name = ui.weak("Copy volume").id;
            let mut p = self.saved.volume * 100.0;
            if ui.add(egui::Slider::new(&mut p, 0.0..=100.0).fixed_decimals(0).suffix(" %")).labelled_by(name).changed() {
                self.set_volume(p / 100.0);
            }
        });
        super::rec_scope::line(ui, s, super::rec_scope::COPY);
        if self.same.is_none() {
            ui.weak(crate::widgets::sound_output::READING_TEXT);
        } else if self.opening.is_some() {
            ui.weak("Opening the output\u{2026}");
        } else if !self.error.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, format!("The copy does not play: {}", self.error));
        } else {
            let st = self.listen.stats();
            if st.running && (st.dropped > 0 || st.overflow > 0) {
                ui.weak(format!("{}: lost blocks {}, ring full {}", st.device, st.dropped, st.overflow));
            }
        }
    }
}

impl Panel for OutputPanel {
    fn id(&self) -> &'static str {
        "audio_output"
    }
    fn title(&self) -> &str {
        "Copy of the sound"
    }
    fn group(&self) -> PanelGroup {
        PanelGroup::Radio
    }
    fn in_menu(&self) -> bool {
        false
    }
    fn attach(&mut self, engine: &mut EngineHost<'_>) {
        engine.add_tap(self.listen.tap());
    }
    fn main_sound(&mut self, ctx: &egui::Context, volume: f32, device: &str, fallback: bool) {
        self.fallback = fallback;
        self.main.0 = volume;
        if self.main.1 != device {
            self.main.1 = device.to_owned();
        }
        let before = self.same;
        self.compare(ctx);
        if self.same != before {
            ctx.request_repaint(); // the line about it is drawn before this
        }
    }
    fn tick(&mut self, cx: &mut PanelCtx<'_>) {
        // the copy sounds as the main sound: the mode's clean-up
        let c = &cx.snapshot.cleanup.settings;
        if self.cleanup.as_ref() != Some(c) {
            self.listen.set_cleanup(c.clone());
            self.cleanup = Some(c.clone());
        }
        self.follow();
    }
    fn slot_ui(&mut self, slot: Slot, ui: &mut Ui, cx: &mut PanelCtx<'_>) -> bool {
        if slot != Slot::SoundOutput {
            return false;
        }
        self.copy_ui(ui, cx.snapshot);
        true
    }
    fn ui(&mut self, ui: &mut Ui, cx: &mut PanelCtx<'_>) {
        self.copy_ui(ui, cx.snapshot);
    }
    fn save(&self) -> Option<String> {
        serde_json::to_string(&self.saved).ok()
    }
    fn load(&mut self, saved: &str) {
        if let Ok(s) = serde_json::from_str::<OutputSaved>(saved) {
            self.saved = s;
            if !self.saved.volume_set && self.saved.volume <= 0.0 {
                self.saved.volume = 1.0; // an old file: 0 was "not set"
            }
            self.saved.volume_set = true;
            // an older version kept only the value: one that is not its default was chosen
            let chosen = self.saved.volume_chosen || self.saved.volume != 1.0;
            self.set_volume(self.saved.volume); // it went to 200 %, which played as 100 %
            self.saved.volume_chosen = chosen;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_air_sdr_engine::OutputDevice;

    fn loaded(text: &str) -> OutputPanel {
        let mut p = OutputPanel::default();
        p.load(text);
        p
    }

    #[test]
    fn the_volume_of_an_older_version_is_kept_when_it_was_chosen() {
        let v = |t: &str| (loaded(t).saved.volume, loaded(t).saved.volume_chosen);
        assert_eq!(v(r#"{"device":"","on":false,"volume":1.0,"volume_set":true}"#), (1.0, false));
        assert_eq!(v(r#"{"device":"","on":false,"volume":0.4,"volume_set":true}"#), (0.4, true));
        assert_eq!(v(r#"{"device":"","on":true,"volume":1.7,"volume_set":true}"#), (1.0, true));
        assert_eq!(v(r#"{"device":"","on":true,"volume":0.0}"#), (1.0, false), "0 was \"not set\"");
        // the choice of 100 % is kept
        let mut p = OutputPanel::default();
        p.set_volume(1.0);
        assert!(loaded(&p.save().expect("JSON")).saved.volume_chosen);
    }

    #[test]
    fn the_copy_opens_only_an_output_that_is_known_to_be_another_one() {
        let dev = |id: &str, default| OutputDevice { id: id.into(), name: id.into(), host: "WASAPI".into(), default };
        let on = |d: &str| loaded(&format!(r#"{{"device":"{d}","on":true,"volume":0.5,"volume_set":true}}"#));
        // the list is read slowly
        let ctx = egui::Context::default();
        crate::widgets::sound_output::read(&ctx, false, || {
            std::thread::sleep(std::time::Duration::from_secs(1));
            Vec::new()
        });
        let mut p = on("b");
        p.main_sound(&ctx, 0.3, "", false);
        assert_eq!((p.same, p.wanted()), (None, None), "it waits for the list");
        crate::widgets::sound_output::set_devices(&ctx, vec![dev("a", true), dev("b", false)]);
        p.main_sound(&ctx, 0.3, "", false);
        assert_eq!(p.wanted(), Some("b"));
        p.main_sound(&ctx, 0.3, "b", false);
        assert_eq!(p.wanted(), None, "the main sound moved to the output of the copy");
        let mut p = on("");
        p.main_sound(&ctx, 0.3, "", false);
        p.follow();
        assert!(p.wanted().is_none() && p.opening.is_none() && p.playing.is_none());
        // an unplugged output: it is tried, and the user sees the error
        let mut p = on("gone");
        p.main_sound(&ctx, 0.3, "", false);
        assert_eq!(p.wanted(), Some("gone"));
    }

    #[test]
    fn the_copy_waits_for_the_main_sound_to_leave_the_default() {
        let ctx = egui::Context::default();
        let dev = |id: &str, default| OutputDevice { id: id.into(), name: id.into(), host: "WASAPI".into(), default };
        // The headset is listed again, but the engine cannot reopen it yet.
        crate::widgets::sound_output::set_devices(&ctx, vec![dev("speaker", true), dev("headset", false), dev("cable", false)]);
        for copy in ["", "speaker", "headset", "cable"] {
            let mut p = loaded(&format!(r#"{{"device":"{copy}","on":true}}"#));
            for fallback in [false, true, false] {
                p.main_sound(&ctx, 0.3, "headset", fallback);
                let allowed = copy == "cable" || (!fallback && copy != "headset");
                assert_eq!(p.wanted(), allowed.then_some(copy), "copy {copy:?}, fallback {fallback}");
            }
        }
    }
}
