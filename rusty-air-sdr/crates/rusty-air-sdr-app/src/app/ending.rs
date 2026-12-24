// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The end of the program or of one receiver.

use super::RustyAirSdrApp;
use std::time::{Duration, Instant};

/// Most time for the files that threads write, when nothing outside ends the process (all but Android). After it,
/// the drop of a recorder still waits for its own file; a call or a channel that is not written then is lost.
const LAST_FILES: Duration = Duration::from_secs(10);

/// Tell the engines, the recorders, the clips and the channels of all receivers to end: no receiver waits for the
/// files of another. What records or transmits is told first, because some panels write a small file here (the
/// logbook, the clips of the SSB panel and of the sweep), and that has no time limit.
pub(crate) fn ask_all(apps: &mut [RustyAirSdrApp]) {
    for a in apps.iter_mut() {
        a.engine.ask_shutdown();
    }
    for first in [true, false] {
        for p in apps.iter_mut().flat_map(|a| a.panels.iter_mut()) {
            if !first || p.recording() || p.transmitting().is_some() {
                p.exit();
            }
        }
    }
}

/// After [`ask_all`]: wait for the files, at most until `end`.
pub(super) fn wait_all(apps: &mut [RustyAirSdrApp], end: Instant) {
    for p in apps.iter_mut().flat_map(|a| a.panels.iter_mut()) {
        p.exit_wait(end);
    }
}

/// The receivers close and let their radios go: this waits for each engine as long as it takes. Gives the time that
/// the settings may still take.
pub(crate) fn close_all(apps: &mut [RustyAirSdrApp]) -> Duration {
    ask_all(apps);
    wait_all(apps, Instant::now() + LAST_FILES);
    apps.iter_mut().for_each(|a| a.engine.shutdown());
    LAST_FILES
}
