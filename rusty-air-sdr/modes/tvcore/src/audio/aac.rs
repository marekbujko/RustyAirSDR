// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! AAC framing (ADTS and LOAS headers, the check that frames follow each other) and the `rusty_aac` decoders of one
//! stream.

/// Length of the AAC transport frame starting at `h` (header included): ADTS (sync 0xFFF, layer 0) or LOAS
/// (`AudioSyncStream`, sync 0x2B7). `None` when no header starts there.
pub(super) fn aac_frame_len(h: &[u8]) -> Option<usize> {
    if h.len() >= 7 && h[0] == 0xFF && h[1] & 0xF6 == 0xF0 {
        let len = (((h[3] & 3) as usize) << 11) | ((h[4] as usize) << 3) | (h[5] >> 5) as usize;
        // sampling frequency index 13..15 and channel configuration 0 with no PCE are refused by the decoder
        return ((h[2] >> 2) & 15 < 13 && len >= 7 + if h[1] & 1 == 0 { 2 } else { 0 })
            .then_some(len);
    }
    if h.len() >= 3 && h[0] == 0x56 && h[1] & 0xE0 == 0xE0 {
        let len = 3 + ((((h[1] & 0x1F) as usize) << 8) | h[2] as usize);
        return (len > 3).then_some(len);
    }
    None
}

/// Does a header of the same stream as the ADTS or LOAS header `first` start at `next`? For ADTS the fixed header
/// must be the same (MPEG version, layer, CRC flag, profile, sampling frequency, channel configuration), as in any
/// one stream, so that random bytes rarely pass for a pair of frames.
pub(super) fn same_aac_sync(first: &[u8], next: &[u8]) -> bool {
    match (first, next) {
        ([0xFF, a1, a2, a3, ..], [0xFF, b1, b2, b3, ..]) => {
            b1 == a1 && b2 & 0xFD == a2 & 0xFD && b3 & 0xC0 == a3 & 0xC0
        }
        ([0x56, ..], [0x56, b, ..]) => b & 0xE0 == 0xE0,
        _ => false,
    }
}

/// Do the two headers after the one at the start of `d` (whose frame is `len` bytes) follow where they should?
/// `None`: more data is needed to tell.
pub(super) fn chained(d: &[u8], len: usize) -> Option<bool> {
    let mut at = len;
    for k in 0..2 {
        if d.len() < at + 7 {
            return None;
        }
        if !same_aac_sync(d, &d[at..]) {
            return Some(false);
        }
        if k == 0 {
            match aac_frame_len(&d[at..]).filter(|l| (7..=8192).contains(l)) {
                Some(l) => at += l,
                None => return Some(false),
            }
        }
    }
    Some(true)
}

/// The AAC decoding state of one stream.
#[derive(Default)]
pub(super) struct Aac {
    /// ADTS: the configuration comes with every header.
    adts: rusty_aac::AacDecoder,
    /// LOAS: the last `StreamMuxConfig` (later frames may refer to it with `useSameStreamMux`).
    latm: rusty_aac::latm::LatmReader,
    /// The decoder of the LOAS stream, with the configuration it was built for.
    latm_dec: Option<(rusty_aac::config::StreamConfig, rusty_aac::AacDecoder)>,
}

impl Aac {
    /// After a loss: new decoders (no state from before the gap), but the LATM configuration is kept, so that a
    /// frame that refers to it plays at once instead of waiting for the next `StreamMuxConfig`.
    pub(super) fn restart(&mut self) {
        self.adts = rusty_aac::AacDecoder::new();
        self.latm_dec = None;
    }

    pub(super) fn decode(
        &mut self,
        frame: &[u8],
    ) -> Result<rusty_aac::DecodedAudio, rusty_aac::Error> {
        if frame[0] != 0x56 {
            return self.adts.decode(frame, None);
        }
        let f = self.latm.parse(frame)?;
        // as rusty_aac's LatmDecoder: a configuration change builds a new decoder
        if self.latm_dec.as_ref().is_none_or(|(c, _)| *c != f.stream) {
            self.latm_dec = Some((
                f.stream.clone(),
                rusty_aac::AacDecoder::with_stream_config(f.stream),
            ));
        }
        match &mut self.latm_dec {
            Some((_, d)) => d.decode(&f.au, None),
            None => Err(rusty_aac::Error::Again),
        }
    }
}
