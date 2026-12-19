// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The way of [`super::Requests::record_iq`] to the recorder.
//!
//! A panel sets `cx.requests.record_iq` (`Some(true)`: start an IQ
//! recording, `Some(false)`: stop it). After the frame the app posts the
//! request here ([`post`]); the recorder panel takes it in its next tick
//! ([`take`]). The last request of a frame wins. The UI runs on one thread,
//! so the box is per thread (the tests do not see each other's requests).

use std::cell::Cell;

thread_local! {
    static PENDING: Cell<Option<bool>> = const { Cell::new(None) };
    static AUDIO_TOGGLE: Cell<bool> = const { Cell::new(false) };
}

/// Ask the recorder to start the audio recording, or stop it when it runs
/// (the Record key and command).
pub fn post_audio_toggle() {
    AUDIO_TOGGLE.with(|p| p.set(true));
}

/// Whether a start or stop of the audio recording waits, once.
pub fn take_audio_toggle() -> bool {
    AUDIO_TOGGLE.with(|p| p.replace(false))
}

/// Keep the request of this frame for the recorder (None: no request).
pub fn post(r: Option<bool>) {
    if r.is_some() {
        PENDING.with(|p| p.set(r));
    }
}

/// The request that waits, once.
pub fn take() -> Option<bool> {
    PENDING.with(|p| p.take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_taken_once_and_none_keeps_the_last() {
        assert_eq!(take(), None);
        post(Some(true));
        post(None);
        assert_eq!(take(), Some(true));
        assert_eq!(take(), None);
        post(Some(true));
        post(Some(false));
        assert_eq!(take(), Some(false));
    }

    #[test]
    fn an_audio_toggle_is_taken_once() {
        assert!(!take_audio_toggle());
        post_audio_toggle();
        assert!(take_audio_toggle());
        assert!(!take_audio_toggle());
    }
}
