// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! What an empty tab says: what comes there, why there is nothing now, and what to do about it.

use crate::format::format_freq;
use egui::Ui;
use rusty_air_sdr_core::Hz;
use std::cell::Cell;

/// What the receiver does now, as far as an empty tab needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rx {
    Stopped,
    /// No signal of the mode on the channel.
    Searching,
    Receiving,
}

/// The text of an empty tab.
pub struct Empty {
    /// "Each ship and message appears here."
    pub what: String,
    pub rx: Rx,
    /// Another channel of the span is locked.
    pub elsewhere: bool,
    pub mode: &'static str,
    /// The frequency of the channel.
    pub channel: Hz,
    /// Set by a click on Start.
    pub start: Cell<bool>,
}

impl Empty {
    #[cfg(test)]
    pub fn test() -> Empty {
        Empty { what: "Each message appears here.".into(), rx: Rx::Stopped, elsewhere: false, mode: "AIS", channel: 162e6, start: Cell::default() }
    }

    /// Why the tab is empty now, and what the user can do.
    pub fn why(&self) -> String {
        match self.rx {
            Rx::Stopped => "The receiver is stopped.".to_owned(),
            Rx::Searching => format!(
                "No {} signal on {} yet{}. Tune to a signal on the spectrum; Identify says what a signal is.",
                self.mode,
                format_freq(self.channel),
                if self.elsewhere { ", but another channel is active" } else { "" }
            ),
            Rx::Receiving => "A signal is there, nothing has come yet.".to_owned(),
        }
    }

    pub fn show(&self, ui: &mut Ui) {
        ui.add_space(8.0);
        ui.add(egui::Label::new(&self.what).wrap());
        ui.add(egui::Label::new(egui::RichText::new(self.why()).weak()).wrap());
        if self.rx == Rx::Stopped && ui.button("Start the receiver").clicked() {
            self.start.set(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_why() {
        let e = |rx| Empty { what: "Each ship appears here.".into(), rx, elsewhere: rx == Rx::Searching, mode: "AIS", channel: 162e6, start: Cell::default() };
        assert!(e(Rx::Stopped).why().contains("stopped"));
        let s = e(Rx::Searching).why();
        assert!(s.contains("No AIS signal on 162.0000 MHz yet, but another channel is active."), "{s}");
        assert!(!e(Rx::Receiving).why().contains("No AIS"));
    }
}
