// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The Images tab: the pictures that the receiver has made in this run, the newest first.

use super::empty::Empty;
use super::phone_bar::small_button;
use egui::{ColorImage, RichText, TextureHandle, TextureOptions, Ui};
use rusty_air_sdr_core::ImageOut;
use std::collections::HashMap;
use std::sync::Arc;

/// The latest image of each key, as textures.
#[derive(Default)]
pub struct ImagesPanel {
    textures: HashMap<String, (Arc<ImageOut>, TextureHandle)>,
    /// "Kept pictures" was pressed: open Data > Images.
    pub open_kept: bool,
}

impl ImagesPanel {
    pub fn ui(&mut self, ui: &mut Ui, images: &[Arc<ImageOut>], kept: bool, empty: &Empty) {
        // live displays (video, a sky plot) are never kept, so nothing is promised for them
        if images.is_empty() || finished(images) > 0 {
            ui.horizontal_wrapped(|ui| {
                ui.weak(if kept { "Finished pictures are kept in" } else { "Pictures are not kept. Switch it on in" });
                self.open_kept |= small_button(ui, "Data > Images…").clicked();
            });
        }
        self.textures.retain(|k, _| images.iter().any(|i| &i.key == k));
        if images.is_empty() {
            empty.show(ui);
            return;
        }
        if finished(images) < images.len() {
            // a frame of a video or a sky plot looks as if it were still coming
            empty.show_old(ui);
        }
        let ended = empty.rx.ended();
        let max_side = ui.ctx().input(|i| i.max_texture_side).max(64);
        egui::ScrollArea::vertical().id_salt("images-scroll").auto_shrink([false, false]).show(ui, |ui| {
            // the newest first; a picture that the receiver updates stays in its place
            for img in images.iter().rev() {
                if !img.is_valid() {
                    continue;
                }
                let fresh = self.textures.get(&img.key).is_some_and(|(a, _)| Arc::ptr_eq(a, img));
                if !fresh {
                    let color = color_image(img, max_side);
                    let opts = TextureOptions::LINEAR;
                    match self.textures.get_mut(&img.key) {
                        Some((a, tex)) => {
                            tex.set(color, opts);
                            *a = img.clone();
                        }
                        None => {
                            let tex = ui.ctx().load_texture(format!("rx-image-{}", img.key), color, opts);
                            self.textures.insert(img.key.clone(), (img.clone(), tex));
                        }
                    }
                }
                let Some((_, tex)) = self.textures.get(&img.key) else {
                    continue;
                };
                let mut title = RichText::new(&img.title).strong();
                if img.partial {
                    title = title.italics();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(title);
                    ui.weak(format!("{} x {}{}", img.width, img.height, match (img.partial, ended) { (false, _) => "", (true, false) => ", receiving", (true, true) => ", not finished" }));
                    if small_button(ui, "Save…").on_hover_text("Save this picture as a PNG file").clicked() {
                        save(ui.ctx(), img);
                    }
                });
                let w = ui.available_width().max(32.0);
                let size = tex.resolution_vec2();
                let scale = (w / size.x.max(1.0)).min(4.0);
                ui.image((tex.id(), size * scale));
                ui.add_space(6.0);
            }
        });
    }
}

/// How many of these are pictures that Data > Images can keep.
pub fn finished(images: &[Arc<ImageOut>]) -> usize {
    images.iter().filter(|i| !rusty_air_sdr_store::gallery::is_live_key(&i.key)).count()
}

/// The image as an egui image, shrunk (nearest pixel) to fit `max_side`.
fn color_image(img: &ImageOut, max_side: usize) -> ColorImage {
    let (w, h) = (img.width as usize, img.height as usize);
    let step = w.max(h).div_ceil(max_side).max(1);
    if step == 1 {
        return ColorImage::from_rgba_unmultiplied([w, h], &img.rgba);
    }
    let (ow, oh) = (w.div_ceil(step), h.div_ceil(step));
    let mut px = Vec::with_capacity(ow * oh * 4);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let i = (y * w + x) * 4;
            px.extend_from_slice(&img.rgba[i..i + 4]);
        }
    }
    ColorImage::from_rgba_unmultiplied([ow, oh], &px)
}

/// "SSTV Robot 36 (240 lines)" as the name of a file.
fn file_name(title: &str) -> String {
    let t: String = title.split('(').next().unwrap_or_default().chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let t = t.trim_matches('_');
    format!("{}.png", if t.is_empty() { "picture" } else { t })
}

/// Asks for a name and writes the picture; a note says how it went.
fn save(ctx: &egui::Context, img: &Arc<ImageOut>) {
    let Some(p) = crate::filedlg::FileDialog::new().add_filter("PNG picture", &["png"]).set_file_name(file_name(&img.title)).save_file() else { return };
    let (img, ctx) = (img.clone(), ctx.clone());
    // a satellite picture takes a moment
    std::thread::spawn(move || {
        let r = crate::filedlg::written(&p, crate::panels::store::write_png(&p, img.width, img.height, &img.rgba));
        crate::filedlg::set_notice(match r {
            Ok(_) => format!("Saved to {}", p.display()),
            Err(e) => format!("Not saved: {e}"),
        });
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_images_shrink_to_the_texture_limit() {
        let img = ImageOut { key: "k".into(), title: "t".into(), width: 1000, height: 10, rgba: vec![255; 1000 * 10 * 4], partial: false };
        let c = color_image(&img, 256);
        assert!(c.resolution()[0] <= 256 && c.resolution()[1] >= 1, "{:?}", c.resolution());
        assert_eq!(color_image(&img, 4096).resolution(), [1000, 10]);
    }

    #[test]
    fn a_title_makes_a_file_name() {
        assert_eq!(file_name("SSTV Robot 36 (87 lines)"), "SSTV_Robot_36.png");
        assert_eq!(file_name("../a/b"), "a_b.png");
        assert_eq!(file_name("(?)"), "picture.png");
    }

    #[test]
    fn a_live_display_is_no_finished_picture() {
        let pic = |k: &str| Arc::new(ImageOut { key: k.into(), title: k.into(), width: 20, height: 10, rgba: vec![255; 800], partial: false });
        assert_eq!(finished(&[pic("video"), pic("sstv-1"), pic("dvb-constellation")]), 1);
    }

    #[test]
    fn the_newest_picture_is_first_and_has_its_buttons() {
        use egui_kittest::{Harness, kittest::Queryable as _};
        let pic = |k: &str| Arc::new(ImageOut { key: k.into(), title: k.into(), width: 20, height: 10, rgba: vec![255; 800], partial: false });
        let images = [pic("old"), pic("new")];
        let mut h = Harness::builder().with_size(egui::vec2(390.0, 700.0)).build_ui_state(
            move |ui, p: &mut ImagesPanel| {
                super::super::phone_bar::touch_sized(ui);
                p.ui(ui, &images, true, &Empty::test());
            },
            ImagesPanel::default(),
        );
        h.run();
        assert!(h.get_by_label("new").rect().top() < h.get_by_label("old").rect().top());
        assert_eq!(h.query_all_by_label("Save…").count(), 2);
        assert!(h.query_all_by_label("Save…").all(|n| n.rect().height() >= 44.0));
        h.get_by_label("Data > Images…").click();
        h.run();
        assert!(h.state().open_kept);
    }

    /// The last frame of a video looks live after Stop; a finished picture does not.
    #[test]
    fn a_video_frame_says_that_it_is_old() {
        use super::super::empty::OLD_VALUES;
        use egui_kittest::{Harness, kittest::Queryable as _};
        for (key, old) in [("video", true), ("sstv-1", false)] {
            let images = [Arc::new(ImageOut { key: key.into(), title: key.into(), width: 20, height: 10, rgba: vec![255; 800], partial: true })];
            let mut h = Harness::builder().build_ui_state(move |ui, p: &mut ImagesPanel| p.ui(ui, &images, true, &Empty::test()), ImagesPanel::default());
            h.run();
            assert_eq!(h.query_by_label_contains(OLD_VALUES).is_some(), old, "{key}");
            assert!(h.query_by_label_contains("receiving").is_none());
        }
    }
}
