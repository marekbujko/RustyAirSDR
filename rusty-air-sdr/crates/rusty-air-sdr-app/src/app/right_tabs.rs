// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Which tabs of the right panel the mode has (review finding 9: FM showed Calls, Images and Tables that it never
//! fills). Settings, Receiver and Decodes are always there. Calls is there for the voice and trunked modes; Text,
//! Images and Tables once the mode has made one (and from then on for that mode, so a tab does not come and go),
//! and Images from the start for the modes that make pictures.

use rusty_air_sdr_core::ModeId;
use rusty_air_sdr_modes::registry;
use std::collections::HashMap;

/// The output tabs a mode has shown this session.
#[derive(Default)]
pub(in crate::app) struct SeenOutputs {
    seen: HashMap<&'static str, Outputs>,
}

/// The optional tabs of the right panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::app) struct Outputs {
    pub calls: bool,
    pub text: bool,
    pub images: bool,
    pub tables: bool,
}

impl Outputs {
    fn or(self, o: Outputs) -> Outputs {
        Outputs { calls: self.calls || o.calls, text: self.text || o.text, images: self.images || o.images, tables: self.tables || o.tables }
    }
}

impl SeenOutputs {
    /// The tabs of `mode`: what it has now (`now`, the outputs of this mode on screen), what it had before this
    /// session, and what the mode is known to make.
    pub(in crate::app) fn tabs(&mut self, mode: ModeId, now: Outputs) -> Outputs {
        let seen = self.seen.entry(mode.0).or_default();
        *seen = seen.or(now);
        seen.or(known(mode))
    }
}

/// The tabs a mode has before it has made anything: Calls for the voice and trunked modes, Images for the modes
/// that make pictures.
pub(in crate::app) fn known(mode: ModeId) -> Outputs {
    let calls = crate::widgets::receiver::voice_codec(mode).is_some() || rusty_air_sdr_scan::trunkfollow::is_trunk_mode(mode.0);
    Outputs { calls, images: makes_pictures(mode), ..Outputs::default() }
}

/// TV, the weather satellites (APT, LRPT, HRPT, GOES, ...), slow-scan TV, fax, SSDV and digital SSTV.
fn makes_pictures(mode: ModeId) -> bool {
    let group = registry::info(mode).map_or("", |i| i.group);
    if group == "TV" || group.starts_with("Weather Sats") {
        return true;
    }
    let id = mode.0;
    ["sstv", "fax", "ssdv", "hamdrm", "image", "picture"].iter().any(|k| id.contains(k))
}
