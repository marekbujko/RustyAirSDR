// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The sound output of the receiver: a list of the system's sound outputs
//! (every host API of the build: WASAPI on Windows, ALSA on Linux, CoreAudio,
//! AAudio), so the sound can go to another card or to a virtual cable
//! (VAC "Line 1", VB-Cable) for another program. The choice is the id of
//! `rusty_air_sdr_engine::output_devices`, "" for the system default.
//! The list is read on a thread of its own, once and again with "Find
//! devices": reading it walks every host API, which takes long on some
//! systems, and the window must not stop meanwhile.

use egui::{Id, Ui};
use rusty_air_sdr_engine::OutputDevice;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The text of the system default in the list.
pub const DEFAULT_TEXT: &str = "System default";

/// The hover text of the list.
const TIP: &str = "Where the receiver's sound plays: a sound card, or a virtual cable (VAC, VB-Cable) for another program";

/// Said while the default plays in place of the chosen output.
pub const AWAY_TEXT: &str = "This output is not available. The sound plays on the system default.";

/// Said when the chosen output is not in the list and nothing plays in its place (the receiver is stopped).
pub const GONE_TEXT: &str = "This output is not available.";

/// How often the list is read again while the chosen output is not in it and the receiver is stopped.
const LOOK_EVERY: Duration = Duration::from_secs(4);

/// The text of the list while it is being read.
pub const READING_TEXT: &str = "Reading the sound outputs\u{2026}";

/// The list and whether a thread reads it now.
#[derive(Default)]
struct Read {
    list: Option<Arc<Vec<OutputDevice>>>,
    reading: bool,
    /// The user asked for it ("Find devices"): the button shows it, and a note says how many there are.
    asked: bool,
    /// The names of all outputs read in this run, by id: an output that went away keeps its name in the picker.
    names: HashMap<String, String>,
}

impl Read {
    fn set_list(&mut self, v: Arc<Vec<OutputDevice>>) {
        let many = many_hosts(&v);
        self.names.extend(v.iter().map(|d| (d.id.clone(), label(&OutputDevice { default: false, ..d.clone() }, many))));
        self.list = Some(v);
    }
}

type Shared = Arc<Mutex<Read>>;

fn list_id() -> Id {
    Id::unique("sound-output-list")
}

fn shared(ctx: &egui::Context) -> Shared {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Shared>(list_id()).clone())
}

/// The cached list of outputs; None while it is read the first time (the
/// reading starts at the first call, on its own thread).
pub fn devices(ctx: &egui::Context) -> Option<Arc<Vec<OutputDevice>>> {
    let sh = shared(ctx);
    let list = sh.lock().unwrap_or_else(|e| e.into_inner()).list.clone();
    if list.is_none() {
        read(ctx, false, rusty_air_sdr_engine::output_devices);
    }
    list
}

/// Reads the list of outputs again, on its own thread; with `say` (the user
/// asked) "Find devices" shows it, and a note says how many there are when it
/// is done. The list read before stays until then.
pub fn refresh(ctx: &egui::Context, say: bool) {
    read(ctx, say, rusty_air_sdr_engine::output_devices);
}

/// True while a thread reads the list.
#[cfg(test)]
pub fn reading(ctx: &egui::Context) -> bool {
    shared(ctx).lock().unwrap_or_else(|e| e.into_inner()).reading
}

pub(crate) fn read(ctx: &egui::Context, say: bool, list: fn() -> Vec<OutputDevice>) {
    let sh = shared(ctx);
    {
        let mut g = sh.lock().unwrap_or_else(|e| e.into_inner());
        g.asked |= say;
        if g.reading {
            return; // that read starts again when the user asked now
        }
        g.reading = true;
    }
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("sound-outputs".into())
        .spawn({
            let sh = sh.clone();
            move || {
                let mut say = say;
                let n = loop {
                    let v = Arc::new(list());
                    let n = v.len();
                    let mut g = sh.lock().unwrap_or_else(|e| e.into_inner());
                    if g.asked && !say {
                        say = true; // asked during this read, maybe for a device added since
                        continue;
                    }
                    g.asked = false;
                    // not over a list that was put there meanwhile (a test)
                    if std::mem::take(&mut g.reading) {
                        g.set_list(v);
                    }
                    break n;
                };
                if say {
                    crate::notice::show(&ctx, format!("{n} sound outputs found"));
                }
                ctx.request_repaint();
            }
        });
    if spawned.is_err() {
        // no thread: an empty list, so the picker still offers the default
        let mut g = sh.lock().unwrap_or_else(|e| e.into_inner());
        g.list = Some(Arc::default());
        g.reading = false;
        g.asked = false;
    }
}

/// Puts a list in the cache (the tests: no sound card in the container).
#[cfg(test)]
pub fn set_devices(ctx: &egui::Context, v: Vec<OutputDevice>) {
    let sh = shared(ctx);
    let mut g = sh.lock().unwrap_or_else(|e| e.into_inner());
    g.set_list(Arc::new(v));
    g.reading = false;
    g.asked = false;
}

/// The text of one output; with more than one host API, the host too.
pub fn label(d: &OutputDevice, many_hosts: bool) -> String {
    let mut t = d.name.clone();
    if many_hosts {
        t.push_str(&format!(" ({})", d.host));
    }
    if d.default {
        t.push_str(" \u{2014} default");
    }
    t
}

/// The text of the chosen output `id`.
pub fn chosen_text(id: &str, list: &[OutputDevice]) -> String {
    if id.is_empty() {
        return DEFAULT_TEXT.to_owned();
    }
    let many = many_hosts(list);
    match list.iter().find(|d| d.id == id || d.name == id) {
        Some(d) => label(d, many),
        None if is_code(id) => "Chosen output (not found)".to_owned(),
        None => format!("{id} (not found)"),
    }
}

/// An id that tells a person nothing: "wasapi:{0.0.0.00000000}.{...}", or a number of Android ("aaudio:18").
fn is_code(id: &str) -> bool {
    id.contains('{') || id.split_once(':').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// True when the outputs `copy` and `main` (ids of the list, "": the system default) are one device. The main sound
/// plays on the default when its own output is not there; a copy does not. None: not known until the list is read.
pub fn same_output(copy: &str, main: &str, list: Option<&[OutputDevice]>) -> Option<bool> {
    if copy == main {
        return Some(true);
    }
    let list = list?;
    let default = list.iter().find(|d| d.default);
    let find = |id: &str| if id.is_empty() { default } else { list.iter().find(|d| d.id == id || d.name == id) };
    Some(find(copy).is_some_and(|c| find(main).or(default).is_some_and(|m| m.id == c.id)))
}

fn many_hosts(list: &[OutputDevice]) -> bool {
    list.first()
        .is_some_and(|f| list.iter().any(|d| d.host != f.host))
}

/// The name that the output `id` had when it was last in the list, in this run.
fn name_of(ctx: &egui::Context, id: &str) -> Option<String> {
    shared(ctx).lock().unwrap_or_else(|e| e.into_inner()).names.get(id).cloned()
}

/// The picker: a list of the outputs and a "Find devices" button. `width`:
/// the width of the list (None: the default). True when the choice changed.
pub fn picker(ui: &mut Ui, id: &mut String, width: Option<f32>, salt: &str) -> bool {
    let read = devices(ui.ctx());
    let list: &[OutputDevice] = read.as_deref().map_or(&[], |v| v.as_slice());
    let many = many_hosts(list);
    let before = id.clone();
    // while the list is read there is only the id
    let text = match &read {
        Some(_) => match name_of(ui.ctx(), id).filter(|_| !list.iter().any(|d| d.id == *id || d.name == *id)) {
            Some(name) => format!("{name} (not found)"),
            None => chosen_text(id, list),
        },
        None if id.is_empty() => DEFAULT_TEXT.to_owned(),
        None if is_code(id) => READING_TEXT.to_owned(),
        None => id.clone(),
    };
    // a long name: the phone has no hover text, so it shows the whole name on more lines; the desktop cuts it and
    // shows it whole on hover
    let phone = crate::widgets::sheet::area(ui.ctx()).is_some();
    let tip = if phone || id.is_empty() { TIP.to_owned() } else { format!("{text}\n{TIP}") };
    let mut combo = egui::ComboBox::from_id_salt(("sound-output", salt)).selected_text(text);
    if let Some(w) = width {
        combo = combo.width(w);
    }
    combo = if phone { combo.wrap() } else { combo.truncate() };
    ui.scope(|ui| {
        if let Some(w) = width.filter(|_| !phone) {
            ui.set_max_width(w);
        }
        combo.show_ui(ui, |ui| {
            ui.selectable_value(id, String::new(), DEFAULT_TEXT);
            if read.is_none() {
                ui.weak(READING_TEXT);
            }
            for d in list {
                ui.selectable_value(id, d.id.clone(), label(d, many)).on_hover_text(&d.id);
            }
        })
        .response
        .on_hover_text(tip);
    });
    *id != before
}

fn away_id() -> Id {
    Id::unique("sound-output-away")
}

/// The engine says that the chosen output is away, so that the default plays ([`rusty_air_sdr_engine::Snapshot::audio_fallback`]).
pub fn set_away(ctx: &egui::Context, away: bool) {
    ctx.data_mut(|d| d.insert_temp(away_id(), away));
}

/// Under the picker of the main sound: that the chosen output `id` is away, and the default when that plays instead.
pub fn away_line(ui: &mut Ui, id: &str) {
    if id.is_empty() {
        return;
    }
    let gone = devices(ui.ctx()).is_some_and(|l| !l.iter().any(|d| d.id == id || d.name == id));
    let fallback = ui.data(|d| d.get_temp::<bool>(away_id())).unwrap_or(false);
    if gone || fallback {
        let text = if fallback { AWAY_TEXT } else { GONE_TEXT };
        ui.add(egui::Label::new(egui::RichText::new(text).color(ui.visuals().warn_fg_color)).wrap());
    }
    if gone && !fallback {
        look_again(ui.ctx());
    }
}

/// Reads the list again every [`LOOK_EVERY`] while the line of a stopped receiver is on the screen: nothing else tells
/// that the output is back.
fn look_again(ctx: &egui::Context) {
    let id = Id::unique("sound-output-looked");
    let now = ctx.input(|i| i.time);
    let every = LOOK_EVERY.as_secs_f64();
    // after a pause of the line, the wait begins anew
    let at = ctx.data(|d| d.get_temp::<f64>(id)).filter(|t| (0.0..2.0 * every).contains(&(now - t)));
    if at.is_some_and(|t| now - t >= every) {
        refresh(ctx, false);
    }
    if at.is_none_or(|t| now - t >= every) {
        ctx.data_mut(|d| d.insert_temp(id, now));
    }
    ctx.request_repaint_after(LOOK_EVERY);
}

/// The "Find devices" button: reads the list again and says how many.
pub fn find_button(ui: &mut Ui, size: Option<egui::Vec2>) {
    let busy = shared(ui.ctx()).lock().unwrap_or_else(|e| e.into_inner()).asked;
    let text = if busy { "Finding\u{2026}" } else { "Find devices" };
    let r = match size {
        Some(s) => ui.add_enabled_ui(!busy, |ui| {
            ui.add_sized(s, egui::Button::new(egui::RichText::new(text).size(16.0)))
        }).inner,
        None => {
            // as wide with either text: the left panel is as wide as this row, and the spectrum moved with it
            let font = egui::TextStyle::Button.resolve(ui.style());
            let w = ui.painter().layout_no_wrap("Find devices".to_owned(), font, egui::Color32::PLACEHOLDER).size().x;
            let min = egui::vec2(w + 2.0 * ui.spacing().button_padding.x, 0.0);
            ui.add_enabled(!busy, egui::Button::new(text).min_size(min))
        }
    };
    if r.on_hover_text("Read the list of sound outputs again (a cable or card added since)")
        .clicked()
    {
        refresh(ui.ctx(), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str, host: &str, default: bool) -> OutputDevice {
        OutputDevice {
            id: id.into(),
            name: name.into(),
            host: host.into(),
            default,
        }
    }

    #[test]
    fn texts() {
        let one = vec![
            dev("wasapi:a", "Speakers", "WASAPI", true),
            dev("wasapi:b", "Line 1 (Virtual Audio Cable)", "WASAPI", false),
        ];
        assert_eq!(chosen_text("", &one), DEFAULT_TEXT);
        assert_eq!(
            chosen_text("wasapi:b", &one),
            "Line 1 (Virtual Audio Cable)"
        );
        assert_eq!(chosen_text("wasapi:a", &one), "Speakers \u{2014} default");
        assert_eq!(chosen_text("wasapi:gone", &one), "wasapi:gone (not found)");
        // the app started without the output: its name is not known
        assert_eq!(chosen_text("wasapi:{0.0.0.00000000}.{1f}", &one), "Chosen output (not found)");
        assert_eq!(chosen_text("aaudio:18", &one), "Chosen output (not found)");
        let two = vec![
            dev("alsa:x", "Card", "ALSA", true),
            dev("jack:y", "Card", "JACK", false),
        ];
        assert_eq!(chosen_text("jack:y", &two), "Card (JACK)");
    }

    #[test]
    fn the_same_output_under_two_names() {
        let v = vec![dev("wasapi:a", "Speakers", "WASAPI", true), dev("wasapi:b", "Line 1", "WASAPI", false)];
        let same = |copy, main| same_output(copy, main, Some(&v));
        assert_eq!(same("", "wasapi:a"), Some(true));
        assert_eq!(same("wasapi:a", ""), Some(true));
        assert_eq!(same("Line 1", "wasapi:b"), Some(true), "a name saved by an older version");
        assert_eq!(same("wasapi:b", ""), Some(false));
        assert_eq!(same("", "wasapi:gone"), Some(true), "the main sound plays on the default then");
        assert_eq!(same("wasapi:gone", ""), Some(false), "the copy does not: it says what is wrong");
        assert_eq!(same_output("wasapi:b", "", None), None);
        assert_eq!(same_output("", "", None), Some(true));
        assert_eq!(same_output("wasapi:b", "", Some(&[])), Some(false), "no list to compare with");
    }

    fn slow_list() -> Vec<OutputDevice> {
        std::thread::sleep(std::time::Duration::from_millis(300));
        vec![dev("wasapi:b", "Line 1 (Virtual Audio Cable)", "WASAPI", false)]
    }

    #[test]
    fn the_list_is_read_off_the_ui_thread() {
        // review B2: a slow host API must not stop the window
        let ctx = egui::Context::default();
        let t0 = std::time::Instant::now();
        read(&ctx, false, slow_list);
        assert!(t0.elapsed() < std::time::Duration::from_millis(100), "the caller waited");
        assert!(reading(&ctx));
        // a second ask while reading starts no second thread
        read(&ctx, false, slow_list);
        while reading(&ctx) {
            assert!(t0.elapsed() < std::time::Duration::from_secs(5));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let v = devices(&ctx).expect("read");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].id, "wasapi:b");
    }

    /// Android reads the list every 5 s while a copy plays: the button said "Finding…" and took no tap for a moment.
    #[test]
    fn only_find_devices_shows_that_the_list_is_read() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::new_ui(|ui| find_button(ui, None));
        let finish = |h: &mut egui_kittest::Harness<'_>| {
            while reading(&h.ctx) {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            h.run_steps(2);
        };
        read(&h.ctx, false, slow_list);
        h.run_steps(2);
        assert!(reading(&h.ctx), "the frames came before the list");
        h.get_by(|n| n.label().as_deref() == Some("Find devices") && !n.is_disabled());
        // the user asks during such a read
        read(&h.ctx, true, slow_list);
        h.run_steps(2);
        h.get_by_label("Finding\u{2026}");
        finish(&mut h);
        h.get_by_label("Find devices");
    }

    /// An output that is away showed its id, "wasapi:{0.0.0...}", and with the receiver stopped nothing told that it was back.
    #[test]
    fn an_output_that_is_away_keeps_its_name_and_is_looked_for() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::new_ui(|ui| {
            picker(ui, &mut "wasapi:usb".to_owned(), None, "test");
            away_line(ui, "wasapi:usb");
        });
        let spk = || dev("wasapi:spk", "Speakers", "WASAPI", true);
        let shown = |h: &egui_kittest::Harness<'_>| h.get_by(|n| n.role() == egui::accesskit::Role::ComboBox).value().unwrap_or_default();
        set_devices(&h.ctx, vec![spk(), dev("wasapi:usb", "USB headset", "WASAPI", false)]);
        h.run_steps(2);
        assert_eq!(shown(&h), "USB headset");
        set_devices(&h.ctx, vec![spk()]);
        let before = devices(&h.ctx).expect("a list");
        h.run_steps(2);
        assert_eq!(shown(&h), "USB headset (not found)");
        h.get_by_label(GONE_TEXT);
        let again = |h: &egui_kittest::Harness<'_>| reading(&h.ctx) || !Arc::ptr_eq(&before, &devices(&h.ctx).expect("a list"));
        assert!(!again(&h), "not with every frame");
        let now = |h: &egui_kittest::Harness<'_>| h.ctx.input(|i| i.time);
        let t0 = now(&h);
        while now(&h) - t0 <= LOOK_EVERY.as_secs_f64() {
            h.run_steps(1);
        }
        assert!(again(&h));
    }

    /// A long name made the button two or three lines high in the left panel.
    #[test]
    fn a_long_name_is_one_line_on_the_desktop_and_whole_on_the_phone() {
        use egui_kittest::kittest::Queryable;
        const LONG: &str = "Headphones (Very Long Product Name 7.1 Wireless Gaming Headset, second endpoint)";
        for phone in [false, true] {
            let area = phone.then(|| egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(390.0, 300.0)));
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(390.0, 300.0)).build_ui_state(
                move |ui, id: &mut String| {
                    crate::widgets::sheet::set_area(ui.ctx(), area);
                    ui.horizontal_wrapped(|ui| picker(ui, id, Some(170.0), "test"));
                },
                "wasapi:long".to_owned(),
            );
            set_devices(&h.ctx, vec![dev("wasapi:a", "Speakers", "WASAPI", true), dev("wasapi:long", LONG, "WASAPI", false)]);
            h.run();
            let node = h.get_by(|n| n.role() == egui::accesskit::Role::ComboBox);
            let r = node.rect();
            assert_eq!(node.value().as_deref(), Some(LONG));
            assert!(r.right() <= 390.0, "{r:?}");
            if phone {
                assert!(r.height() > 30.0, "the whole name, on more lines: {r:?}");
                continue;
            }
            assert!(r.height() < 30.0 && r.width() < 200.0, "one line: {r:?}");
            node.hover();
            h.run_steps(60);
            let tip = h.query_by(|n| n.role() == egui::accesskit::Role::Label && n.value().is_some_and(|v| v.starts_with(LONG)));
            assert!(tip.is_some(), "the full name on hover");
        }
    }
}
