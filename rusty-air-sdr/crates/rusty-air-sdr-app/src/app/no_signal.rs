// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The edge of the band without signal when the radio is tuned beside the
//! DC spike ("Tune beside"): grey on the spectrum, no data in the
//! waterfall. At a narrow rate (240 kS/s of MPT1327 or TETRA DMO) the
//! edge is 30-40 kHz of the span, and it goes to the other side when the
//! channel does.

use super::central::Axis;
use crate::widgets::rx_state::RxState;
use crate::widgets::spectrum::Band;
use egui::{Align2, Color32, Rect, pos2};
use rusty_air_sdr_core::Hz;

/// The parts of the band `data` (Hz, low and high edge) that hold no
/// signal because the radio is tuned `dc_shift` Hz beside the centre
/// ("Tune beside" of the DC spike): the engine draws them flat. At most one
/// part; empty when the radio is at the centre.
pub(super) fn no_signal_parts(data: Band, dc_shift: Hz) -> Vec<(Hz, Hz)> {
    if dc_shift == 0.0 || data.rate.is_nan() || data.rate <= 0.0 {
        return Vec::new();
    }
    let (lo, hi) = rusty_air_sdr_engine::valid_span(data.rate, dc_shift);
    let mut out = Vec::new();
    if data.center + lo > data.lo() {
        out.push((data.lo(), data.center + lo));
    }
    if data.center + hi < data.hi() {
        out.push((data.center + hi, data.hi()));
    }
    out
}

/// The part of the band of `rate` that holds signal at the shift
/// `dc_shift` (fractions of the band).
pub(super) fn signal_part(rate: f64, dc_shift: Hz) -> (f64, f64) {
    if dc_shift == 0.0 || rate.is_nan() || rate <= 0.0 {
        return (0.0, 1.0);
    }
    let (lo, hi) = rusty_air_sdr_engine::valid_span(rate, dc_shift);
    (lo / rate + 0.5, hi / rate + 0.5)
}

/// The part of the band of `rate` between the filter edges that the radio
/// told (`Snapshot::usable`, Hz from the centre), as fractions of the band.
pub(super) fn usable_part(rate: f64, usable: Option<(Hz, Hz)>) -> Option<(f64, f64)> {
    let (lo, hi) = usable.filter(|_| rate > 0.0)?;
    let part = ((lo / rate + 0.5).clamp(0.0, 1.0), (hi / rate + 0.5).clamp(0.0, 1.0));
    (part.1 > part.0).then_some(part)
}

/// `db` (the part `span` of a band of `rate`, as fractions; DC at 0.5)
/// with the bins that hold no signal at the shift `dc_shift` set to -inf
/// (no data). Borrowed as it is when the radio is at the centre.
pub(super) fn no_signal_blank(db: &[f32], span: (f64, f64), rate: f64, dc_shift: Hz) -> std::borrow::Cow<'_, [f32]> {
    if dc_shift == 0.0 || rate.is_nan() || rate <= 0.0 || db.is_empty() {
        return std::borrow::Cow::Borrowed(db);
    }
    let (lo, hi) = rusty_air_sdr_engine::valid_span(rate, dc_shift);
    let n = db.len() as f64;
    let w = span.1 - span.0;
    let mut out = db.to_vec();
    for (i, v) in out.iter_mut().enumerate() {
        // the centre of bin i, Hz from DC
        let f = (span.0 + (i as f64 + 0.5) / n * w - 0.5) * rate;
        if f < lo || f > hi {
            *v = f32::NEG_INFINITY;
        }
    }
    std::borrow::Cow::Owned(out)
}

/// Grey out the parts of `rect` that show no signal (see
/// [`no_signal_parts`]), so the flat edge does not read as a quiet band.
/// `label`: write what it is when there is room.
pub(super) fn shade_no_signal(painter: &egui::Painter, rect: Rect, axis: Axis, data: Band, dc_shift: Hz, label: bool) {
    for (lo, hi) in no_signal_parts(data, dc_shift) {
        let (a, b) = (axis.x(lo).max(rect.left()), axis.x(hi).min(rect.right()));
        if b - a < 1.0 {
            continue;
        }
        let r = Rect::from_min_max(pos2(a, rect.top()), pos2(b, rect.bottom()));
        painter.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(48, 48, 52, 235));
        if label && r.width() >= 40.0 {
            painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                "no\nsignal",
                egui::FontId::proportional(11.0),
                Color32::from_gray(150),
            );
        }
    }
}

/// A plot under this height (a phone on its side) is too low for a text on it: the one on the waterfall says enough.
const LOW_PLOT: f32 = 90.0;

/// The curve stays after the end of a run, to look at: paler, and with a text that it is no live picture.
pub(super) fn shade_old(ui: &egui::Ui, rect: Rect, state: RxState) {
    let text = match state {
        RxState::EndOfFile => "The last picture of the file",
        RxState::Error => "The last picture before the error",
        _ => "The last picture before Stop",
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color.gamma_multiply(0.5));
    if rect.height() < LOW_PLOT {
        return;
    }
    // low, because the names of the stations are at the top
    plate(ui, &painter, pos2(rect.center().x, rect.bottom() - 16.0), text);
}

/// A text in the middle of `at` with a ground of its own, readable on each picture.
pub(super) fn plate(ui: &egui::Ui, painter: &egui::Painter, at: egui::Pos2, text: &str) {
    let color = ui.visuals().text_color();
    let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(if painter.clip_rect().height() < LOW_PLOT { 11.0 } else { 14.0 }), color);
    let place = Align2::CENTER_CENTER.anchor_size(at, galley.size());
    painter.rect_filled(place.expand(4.0), 3.0, ui.visuals().extreme_bg_color);
    painter.galley(place.min, galley, color);
}

#[cfg(test)]
mod no_signal_tests {
    use super::*;

    #[test]
    fn the_edge_without_signal_follows_the_shift() {
        let data = Band { center: 428.829e6, rate: 240e3 };
        assert!(no_signal_parts(data, 0.0).is_empty());
        // radio 31 kHz below the centre: the top 31 kHz hold the wrapped bottom edge
        let p = no_signal_parts(data, 31e3);
        assert_eq!(p.len(), 1);
        assert!((p[0].0 - (data.hi() - 31e3)).abs() < 1e-3 && (p[0].1 - data.hi()).abs() < 1e-3, "{p:?}");
        // radio above the centre: the bottom edge
        let p = no_signal_parts(data, -20e3);
        assert!((p[0].0 - data.lo()).abs() < 1e-3 && (p[0].1 - (data.lo() + 20e3)).abs() < 1e-3, "{p:?}");
        assert!(no_signal_parts(Band { center: 1e6, rate: 0.0 }, 31e3).is_empty());
        assert_eq!(signal_part(240e3, 0.0), (0.0, 1.0));
        assert_eq!((signal_part(240e3, 30e3), signal_part(240e3, -30e3)), ((0.0, 0.875), (0.125, 1.0)));
    }

    #[test]
    fn waterfall_rows_get_no_data_at_the_edge() {
        let db = vec![-80.0f32; 240];
        // no shift: the same slice
        assert!(matches!(no_signal_blank(&db, (0.0, 1.0), 240e3, 0.0), std::borrow::Cow::Borrowed(_)));
        // +30 kHz of 240: the top 30 bins
        let b = no_signal_blank(&db, (0.0, 1.0), 240e3, 30e3);
        assert!(b[..210].iter().all(|&v| v == -80.0));
        assert!(b[210..].iter().all(|&v| v == f32::NEG_INFINITY));
        // the other side, and a part of the band (a zoomed detail of the bottom quarter)
        let b = no_signal_blank(&db, (0.0, 0.25), 240e3, -30e3);
        let blank = b.iter().filter(|v| !v.is_finite()).count();
        assert_eq!(blank, 120, "30 kHz of the 60 kHz part");
        assert!(b[..120].iter().all(|v| !v.is_finite()) && b[120..].iter().all(|&v| v == -80.0));
    }
}
