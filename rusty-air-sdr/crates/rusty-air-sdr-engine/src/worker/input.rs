// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The input of the worker: closing it, retrying it, and starting the
//! receivers again for another one.

use super::*;

impl Worker {
    pub(super) fn close_source(&mut self) {
        self.end_calls();
        self.reopened |= self.source.is_some();
        self.keep_hand_tune();
        self.source = None;
        self.retry_at = None;
        self.pace = None;
        self.clear_mix();
    }
    pub(super) fn retryable(&self) -> bool {
        matches!(
            self.kind,
            SourceKind::RtlTcp { .. } | SourceKind::RtlUsb { .. } | SourceKind::Device { .. }
        )
    }
    pub(super) fn schedule_retry(&mut self) {
        self.retry_at = Some(Instant::now() + self.backoff);
        self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
    }
    /// Another input (`Command::SetSource`): forget all that
    /// was made of the samples of the old one (half messages, filter history,
    /// station names, the spectrum average, the DC and IQ estimates) and keep
    /// what the user set (mode, settings of the mode, offset, second mode).
    /// `rebuild`: build the receiver again too (false when it was just built
    /// for a new rate).
    pub(super) fn forget_input(&mut self, rebuild: bool) {
        if rebuild {
            self.build_pipeline();
        }
        self.status = RxStatus::default();
        self.status_stale = true;
        self.images.clear();
        self.tables.clear();
        self.images_out = Arc::default();
        self.tables_out = Arc::default();
        self.spectrum.reset();
        self.detail.reset();
        self.meter.reset();
        self.dc = Complex32::default();
        self.iq.reset();
        // built again for the new input at the next block
        self.second = None;
        for l in &mut self.listen {
            l.forget();
        }
    }
    /// The spectrum of before is of another band or rate than the one the snapshot now names: no picture until the
    /// next one comes. One that is of this band stays after Stop, to look at.
    pub(super) fn forget_picture(&mut self) {
        self.spec_out.clear();
        self.spectrum.reset();
        self.detail.reset();
        self.faint = Default::default();
        self.dirty = true;
    }
    /// What the last run or the input of before showed as true now. (The images go when the next input opens.)
    pub(super) fn forget_values(&mut self) {
        self.forget_picture();
        self.meter.reset();
        self.status = RxStatus::default();
        self.status_stale = false;
        self.tables.clear();
        self.tables_out = Arc::default();
    }
    /// `Command::Start`.
    pub(super) fn forget_run(&mut self) {
        self.forget_values();
        // Start is a new try: "Starting", not the failure of before
        self.source_failed = false;
        if self.error.as_deref().is_some_and(|e| e.starts_with("source")) {
            self.error = None;
        }
    }
}
