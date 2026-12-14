// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The RTL-SDR Blog V4 when the driver could not read its USB strings.

use super::*;

/// Makes sure the driver knows an RTL-SDR Blog V4. The driver tells it
/// from the USB strings read at open; when they are missing it takes the
/// 16 MHz crystal of a plain R828D for the V4's 28.8 MHz one and every
/// frequency comes out 1.8 times too high (446 MHz at about 246 MHz). An
/// R828D is taken as a V4 when the user says so, when the system's own
/// copy of the product string says "Blog V4", or when no string could be
/// read and the system lists no product name either (nearly every R828D in
/// use is a V4, as [`model::effective_model`] also assumes). A product
/// name listed by the system that is not the V4's (another R828D dongle,
/// 16 MHz crystal) is never overruled by the guess.
pub(super) fn v4_model(dev: &mut Dev, name: &str, treat_as_v4: bool, listed: Option<&str>) {
    if dev.get_tuner_type() != Tuner::R828D || dev.check_dongle_model("RTLSDRBlog", "Blog V4") {
        log_crystal(dev, name);
        return;
    }
    let (m, p) = dev.usb_strings();
    let listed = listed.map(str::trim).filter(|s| !s.is_empty());
    let unread = m.is_empty() && p.is_empty() && listed.is_none();
    let listed_v4 = listed == Some("Blog V4");
    if treat_as_v4 || listed_v4 || unread {
        let why = if treat_as_v4 {
            "set to be treated as one"
        } else if listed_v4 {
            "its product string was listed by the system"
        } else {
            "an R828D whose USB strings could not be read"
        };
        log::warn!("{name}: taken as an RTL-SDR Blog V4 ({why})");
        if dev.set_dongle_model("RTLSDRBlog", "Blog V4") < 0 {
            log::warn!("{name}: tuning again with the 28.8 MHz crystal failed");
        }
    }
    log_crystal(dev, name);
}

fn log_crystal(dev: &Dev, name: &str) {
    let (m, p) = dev.usb_strings();
    log::info!(
        "{name}: USB strings \"{}\" / \"{}\", tuner crystal {:.3} MHz",
        String::from_utf8_lossy(m),
        String::from_utf8_lossy(p),
        f64::from(dev.get_xtal_freq().1) / 1e6
    );
}
