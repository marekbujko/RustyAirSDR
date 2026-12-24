// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The first step of the end of the program.

use super::RustyAirSdrApp;

/// Tell the recorders, the clips, the channels and the engines of all receivers to end. An engine that ends lets its
/// taps go, and a recorder without a tap closes its file by itself: so the engines are first, and no receiver waits
/// for the files of another.
pub(crate) fn ask_all(apps: &mut [RustyAirSdrApp]) {
    for a in apps.iter_mut() {
        a.engine.ask_shutdown();
    }
    for p in apps.iter_mut().flat_map(|a| a.panels.iter_mut()) {
        p.stop_all();
    }
}
