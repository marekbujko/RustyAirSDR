// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! AC-4 audio decoder (ETSI TS 103 190-1 / -2), a port of libac4dec (github.com/Felbs/ac4-decoder @ ca7733f,
//! Apache-2.0) with the same arithmetic in the same order, so its f64 output equals the C decoder's bit for bit.
//! See NOTICE for the reference's notices, including its patent and trademark text.

#![allow(clippy::needless_range_loop)]

pub mod acpl;
pub mod ajoc;
pub mod asf;
pub mod aspx;
pub mod aspx_render;
pub mod bits;
pub mod de;
pub mod decoder;
pub mod filterbank;
pub mod loudness;
pub mod oamd;
pub mod rates;
pub mod render;
pub mod resample;
pub mod spectra;
pub mod tables;
pub mod toc;

/// The longest frame_len_base (Table 83).
pub const MAX_FRAME: usize = 2048;
/// Frames before the stream's rate is known.
pub const DEFAULT_FRAME: usize = 1536;
pub const MAX_SFB: usize = 64;
pub const MAX_WIN: usize = 17;
/// Output channels at most.
pub const MAX_CHANNELS: usize = 16;
