// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
//! The settings of the receiver: `Command::SetParam` and `Command::ResetParam`.

use super::*;

impl Worker {
    /// `Command::SetParam`: change it in the receiver and remember it.
    pub(super) fn set_param(&mut self, key: String, value: String) {
        let Some(p) = self.pipeline.as_mut() else {
            // no receiver now: keep it for the next one
            self.param_values.retain(|(k, _)| *k != key);
            self.param_values.push((key, value));
            return;
        };
        let rx = &mut p.rx;
        let r = catch_unwind(AssertUnwindSafe(|| {
            let r = rx.set_param(&key, &value);
            (r, rx.params())
        }));
        match r {
            Ok((Ok(()), params)) => {
                self.params = params;
                self.param_values.retain(|(k, _)| *k != key);
                self.param_values.push((key, value));
                if self
                    .error
                    .as_deref()
                    .is_some_and(|e| e.starts_with("setting"))
                {
                    self.error = None;
                }
            }
            Ok((Err(e), params)) => {
                self.params = params;
                self.error = Some(format!("setting {key}: {e}"));
            }
            Err(e) => {
                self.error = Some(format!(
                    "{}: setting {key} failed ({})",
                    registry::name(self.mode),
                    panic_text(e.as_ref())
                ));
            }
        }
    }
    /// `Command::ResetParam`: the default of the mode, read from a new
    /// receiver of the mode, goes to the receiver in use; nothing is kept.
    pub(super) fn reset_param(&mut self, key: String) {
        self.param_values.retain(|(k, _)| *k != key);
        if self.pipeline.is_none() {
            return; // the next receiver starts with its default
        }
        let make = &self.f.make_receiver;
        let station = &self.station;
        let default = guarded(self.mode, || {
            let mut rx = make(self.mode)?;
            rx.set_station(station);
            rx.params()
                .into_iter()
                .find(|p| p.key == key)
                .map(|p| p.value)
        });
        if let Ok(Some(value)) = default {
            self.set_param(key.clone(), value);
            self.param_values.retain(|(k, _)| *k != key);
        }
    }
}
