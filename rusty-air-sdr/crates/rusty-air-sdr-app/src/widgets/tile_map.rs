// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The map tiles every map of the window draws on (the Map panel, the
//! Aircraft tab): one tile service, one set of textures, one "download"
//! switch, shared on the UI thread, so two maps never fetch or upload the
//! same tile twice. Also the pieces every map draws the same way: pan and
//! zoom with the mouse, the background, the graticule when no tile is in,
//! the credit of the map data and the scale bar.

use egui::{Align2, Color32, FontId, Pos2, Rect, Response, Stroke, TextureHandle, TextureOptions, Ui, Vec2};
use rusty_air_sdr_geo::tiles::{TileConfig, TileKey, TileResult, TileService, default_cache_root};
use rusty_air_sdr_geo::view::MapView;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Most tile textures kept.
const MAX_TEXTURES: usize = 600;

/// Download missing tiles from OpenStreetMap unless the user turned it off
/// (on, as in the C++ app: a map without tiles looks broken).
pub const DEFAULT_DOWNLOAD: bool = true;

/// The shared tile state. Use it through [`with`].
pub struct TileLayer {
    service: Option<TileService>,
    textures: HashMap<TileKey, (TextureHandle, u64)>,
    pending: HashSet<TileKey>,
    missing: HashSet<TileKey>,
    frame: u64,
    /// The last frame of the context that [`TileLayer::take`] ran for.
    taken: Option<u64>,
    download: bool,
    cap_mb: u64,
    pub last_error: Option<String>,
}

impl Default for TileLayer {
    fn default() -> Self {
        TileLayer {
            service: None,
            textures: HashMap::new(),
            pending: HashSet::new(),
            missing: HashSet::new(),
            frame: 0,
            taken: None,
            download: DEFAULT_DOWNLOAD,
            cap_mb: rusty_air_sdr_geo::tiles::DEFAULT_CAP_BYTES / (1024 * 1024),
            last_error: None,
        }
    }
}

thread_local! {
    static LAYER: RefCell<TileLayer> = RefCell::new(TileLayer::default());
}

/// Run `f` with the shared tile layer (UI thread).
pub fn with<R>(f: impl FnOnce(&mut TileLayer) -> R) -> R {
    LAYER.with(|l| f(&mut l.borrow_mut()))
}

impl TileLayer {
    pub fn download(&self) -> bool {
        self.download
    }

    /// Turn downloading from OpenStreetMap on or off (the tiles in the
    /// cache are drawn either way).
    pub fn set_download(&mut self, on: bool) {
        self.download = on;
        if let Some(s) = &self.service {
            s.set_download(on && !cfg!(test));
        }
        if on {
            self.missing.clear();
        }
    }

    /// The size limit of the disk cache; takes effect when the service
    /// starts again (now).
    pub fn set_cap_mb(&mut self, mb: u64) {
        if mb != self.cap_mb {
            self.cap_mb = mb;
            self.service = None;
            self.pending.clear();
        }
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    fn service(&mut self) -> &TileService {
        if self.service.is_none() {
            let mut c = TileConfig::new(default_cache_root());
            c.cap_bytes = self.cap_mb.saturating_mul(1024 * 1024);
            // the tests never reach the network
            self.service = Some(TileService::start(c, self.download && !cfg!(test)));
        }
        self.service.as_ref().expect("started above")
    }

    /// Tile counters of the service, for the settings: from the cache,
    /// downloaded, failed, dropped.
    pub fn stats(&self) -> Option<[u64; 4]> {
        use std::sync::atomic::Ordering::Relaxed;
        self.service.as_ref().map(|s| {
            [
                s.stats.from_cache.load(Relaxed),
                s.stats.downloaded.load(Relaxed),
                s.stats.failed.load(Relaxed),
                s.stats.dropped.load(Relaxed),
            ]
        })
    }

    /// Upload the tiles that arrived; once per frame of the window however
    /// many maps draw.
    fn take(&mut self, ctx: &egui::Context) {
        let f = ctx.cumulative_frame_nr();
        if self.taken == Some(f) {
            return;
        }
        self.taken = Some(f);
        self.frame += 1;
        let Some(svc) = &self.service else { return };
        for r in svc.poll() {
            match r {
                TileResult::Ready(img) => {
                    self.pending.remove(&img.key);
                    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba);
                    let k = img.key;
                    let tex = ctx.load_texture(format!("geo-tile-{}-{}-{}", k.z, k.x, k.y), ci, TextureOptions::LINEAR);
                    self.textures.insert(k, (tex, self.frame));
                }
                TileResult::Missing(k) => {
                    self.pending.remove(&k);
                    self.missing.insert(k);
                }
                TileResult::Failed(k, e) => {
                    self.pending.remove(&k);
                    self.missing.insert(k);
                    self.last_error = Some(e);
                }
            }
        }
        if self.textures.len() > MAX_TEXTURES {
            let mut v: Vec<(TileKey, u64)> = self.textures.iter().map(|(k, t)| (*k, t.1)).collect();
            v.sort_by_key(|x| x.1);
            for (k, _) in v.iter().take(self.textures.len() - MAX_TEXTURES) {
                self.textures.remove(k);
            }
        }
    }

    /// The texture of a tile, or of a parent tile with the part of it (uv).
    fn texture_for(&mut self, k: TileKey) -> Option<(egui::TextureId, Rect)> {
        let frame = self.frame;
        if let Some(t) = self.textures.get_mut(&k) {
            t.1 = frame;
            return Some((t.0.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))));
        }
        for up in 1..=4u8 {
            if k.z < up {
                break;
            }
            let p = TileKey { z: k.z - up, x: k.x >> up, y: k.y >> up };
            if let Some(t) = self.textures.get_mut(&p) {
                t.1 = frame;
                let n = f32::from(1u8 << up);
                let (fx, fy) = ((k.x - (p.x << up)) as f32, (k.y - (p.y << up)) as f32);
                let uv = Rect::from_min_max(Pos2::new(fx / n, fy / n), Pos2::new((fx + 1.0) / n, (fy + 1.0) / n));
                return Some((t.0.id(), uv));
            }
        }
        None
    }

    /// Draw the background and the tiles of `view` in `rect`, ask for the
    /// missing ones; the graticule and a note when no tile is in. Returns
    /// the count of tiles drawn.
    pub fn draw(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect, view: &MapView) -> usize {
        self.take(ctx);
        let c = rect.center();
        painter.rect_filled(rect, 0.0, Color32::from_rgb(170, 211, 223));
        let tiles = view.tiles(f64::from(rect.width()), f64::from(rect.height()));
        let mut want = Vec::new();
        let mut drawn = 0;
        for t in &tiles {
            let r = Rect::from_min_size(c + Vec2::new(t.x as f32, t.y as f32), Vec2::splat(t.size as f32 + 0.5));
            if let Some((id, uv)) = self.texture_for(t.key) {
                painter.image(id, r, uv, Color32::WHITE);
                drawn += 1;
            }
            if !self.textures.contains_key(&t.key) && !self.pending.contains(&t.key) && !self.missing.contains(&t.key) {
                want.push(t.key);
            }
        }
        if !want.is_empty() {
            let svc = self.service();
            let mut sent = Vec::new();
            for k in want.into_iter().take(64) {
                if svc.request(k) {
                    sent.push(k);
                } else {
                    break;
                }
            }
            self.pending.extend(sent);
        }
        if drawn == 0 {
            graticule(painter, rect, view);
            painter.text(
                rect.center_top() + Vec2::new(0.0, 22.0),
                Align2::CENTER_TOP,
                if self.download {
                    "Loading map tiles…"
                } else {
                    "No map tiles in the cache. Downloading from OpenStreetMap is off."
                },
                FontId::proportional(12.0),
                Color32::from_rgb(40, 60, 80),
            );
        }
        if self.has_pending() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        drawn
    }
}

/// Drag pans, the wheel (or a pinch) zooms about the mouse. True when the
/// view moved.
pub fn pan_zoom(ui: &Ui, resp: &Response, view: &mut MapView) -> bool {
    let mut moved = false;
    if resp.dragged() {
        let d = resp.drag_delta();
        view.pan(f64::from(d.x), f64::from(d.y));
        moved = true;
    }
    if resp.hovered() {
        let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let f = if zoom != 1.0 { f64::from(zoom) } else { 2f64.powf(f64::from(scroll) / 200.0) };
        if f != 1.0 {
            let c = resp.rect.center();
            let m = resp.hover_pos().unwrap_or(c) - c;
            view.zoom_at(f, f64::from(m.x), f64::from(m.y));
            moved = true;
        }
    }
    moved
}

/// A screen point of a position.
pub fn to_screen(view: &MapView, rect: Rect, lat: f64, lon: f64) -> Pos2 {
    let (x, y) = view.to_screen(lat, lon);
    rect.center() + Vec2::new(x as f32, y as f32)
}

/// The credit of the map data (OSM licence) and the scale bar.
pub fn credit_and_scale(painter: &egui::Painter, rect: Rect, view: &MapView) {
    let credit = "\u{a9} OpenStreetMap contributors";
    let at = rect.right_bottom() - Vec2::new(4.0, 2.0);
    let cr = painter.text(at, Align2::RIGHT_BOTTOM, credit, FontId::proportional(11.0), Color32::BLACK);
    painter.rect_filled(cr.expand(2.0), 2.0, Color32::from_white_alpha(200));
    painter.text(at, Align2::RIGHT_BOTTOM, credit, FontId::proportional(11.0), Color32::BLACK);
    let mpp = view.metres_per_px();
    let bar_m = nice_length(mpp * 100.0);
    let bar_px = (bar_m / mpp) as f32;
    let b0 = rect.left_bottom() + Vec2::new(8.0, -10.0);
    painter.line_segment([b0, b0 + Vec2::X * bar_px], Stroke::new(3.0, Color32::BLACK));
    let bt = if bar_m >= 1000.0 { format!("{} km", bar_m / 1000.0) } else { format!("{bar_m} m") };
    painter.text(b0 + Vec2::new(0.0, -4.0), Align2::LEFT_BOTTOM, bt, FontId::proportional(11.0), Color32::BLACK);
}

/// 1, 2 or 5 times a power of ten, at most `m`.
pub fn nice_length(m: f64) -> f64 {
    if !(m > 0.0 && m.is_finite()) {
        return 1.0;
    }
    let p = 10f64.powf(m.log10().floor());
    for f in [5.0, 2.0, 1.0] {
        if f * p <= m {
            return f * p;
        }
    }
    p
}

/// Lines of latitude and longitude (drawn while no tile is in).
pub fn graticule(painter: &egui::Painter, rect: Rect, view: &MapView) {
    let step = if view.zoom < 4.0 {
        30.0
    } else if view.zoom < 7.0 {
        5.0
    } else {
        1.0
    };
    let stroke = Stroke::new(0.5, Color32::from_rgb(110, 150, 170));
    let mut lat = -80.0;
    while lat <= 80.0 {
        let pts: Vec<(f64, f64)> = (-180..=180).step_by(5).map(|lo| (lat, f64::from(lo))).collect();
        polyline(painter, view, rect, &pts, stroke);
        lat += step;
    }
    let mut lon = -180.0;
    while lon < 180.0 {
        let pts: Vec<(f64, f64)> = (-80..=80).step_by(5).map(|la| (f64::from(la), lon)).collect();
        polyline(painter, view, rect, &pts, stroke);
        lon += step;
    }
}

/// A line through positions, broken where it crosses the date line.
pub fn polyline(painter: &egui::Painter, view: &MapView, rect: Rect, pts: &[(f64, f64)], stroke: Stroke) {
    let mut run: Vec<Pos2> = Vec::new();
    let mut prev_lon: Option<f64> = None;
    let flush = |run: &mut Vec<Pos2>| {
        if run.len() > 1 {
            painter.add(egui::Shape::line(std::mem::take(run), stroke));
        }
        run.clear();
    };
    for &(la, lo) in pts {
        if prev_lon.is_some_and(|p| (lo - p).abs() > 180.0) {
            flush(&mut run);
        }
        let (x, y) = view.to_screen(la, lo);
        if x.abs() > 1e5 || y.abs() > 1e5 {
            flush(&mut run);
        } else {
            run.push(rect.center() + Vec2::new(x as f32, y as f32));
        }
        prev_lon = Some(lo);
    }
    flush(&mut run);
}
