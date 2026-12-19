// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

/// Decoder settings (ac4dec_config). `Config::default()` = automatic element, every channel, external rate,
/// default lookahead, guard on.
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub element: i32,
    /// 0 = every channel of the element; 2 = L, R only
    pub channels: i32,
    /// false = the external rate (48 / 44.1 kHz) through the stream's resampler; true = frame_len_base samples per frame
    pub internal_rate: bool,
    /// frames of delay, 0 = DEFAULT_LOOKAHEAD
    pub lookahead: i32,
    pub no_guard: bool,
    /// 0 = automatic; n > 0 = the n-th presentation of the TOC
    pub presentation: i32,
    /// n > 0: the presentation whose presentation_id is n - 1
    pub presentation_id: i64,
    /// preferred language (BCP 47), "" = none
    pub language: String,
    /// loudness normalisation and DRC: pcm then in units of full scale
    pub loudness: bool,
    pub target_level: f64,
    /// 0 = the stream's DRC mode for target_level, -1 = off, n > 0 = DRC mode ID n - 1
    pub drc: i32,
    /// 7_X: 5 - 10; ICE: 11 or 12; 0 = from the stream
    pub ch_mode: i32,
    /// dialogue enhancement gain in dB, 0 = off
    pub de_level: f64,
    /// which channel-coded substream of the presentation (0 = the main one)
    pub substream: i32,
    /// the main substream only
    pub no_mix: bool,
    /// associated audio gain, dB <= 0
    pub assoc_gain: f64,
    /// output layout (LAYOUT_*), 0 = the decoded channels
    pub layout: i32,
    /// ICE: the channels the substream signals present (bit 4 set: valid)
    pub present: i32,
    /// AJOC: true = core decoding (downmix objects rendered)
    pub ajoc_core: bool,
    /// layout 2.0: 0 LoRo, 1 LtRt, 2 LtRt PLII, 3 the stream's preferred
    pub stereo_dmx: i32,
}
