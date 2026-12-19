// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! AC-4 audio decoder (ETSI TS 103 190-1 / -2), a port of libac4dec (github.com/Felbs/ac4-decoder @ ca7733f,
//! Apache-2.0) with the same arithmetic in the same order, so its f64 output equals the C decoder's bit for bit.
//! See NOTICE for the reference's notices, including its patent and trademark text.

// The port keeps the C reference's expression shapes, operand order and loop forms on purpose: changing them
// (a += b for a = a + b, merged ifs, std constants for its literals, x*y - y*x kept as written) could change the
// rounding of the f64 output, which must equal libac4dec's bit for bit.
#![allow(
    clippy::needless_range_loop,
    clippy::assign_op_pattern,
    clippy::collapsible_if,
    clippy::collapsible_else_if,
    clippy::collapsible_match,
    clippy::neg_cmp_op_on_partial_ord,
    clippy::manual_is_multiple_of,
    clippy::manual_memcpy,
    clippy::unnecessary_cast,
    clippy::int_plus_one,
    clippy::eq_op,
    clippy::approx_constant,
    clippy::excessive_precision,
    clippy::needless_late_init,
    clippy::identity_op,
    clippy::if_same_then_else,
    clippy::should_implement_trait,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::unnecessary_unwrap
)]

pub mod acpl;
pub mod ajoc;
pub mod asf;
pub mod aspx;
pub mod aspx_render;
pub mod bits;
pub mod de;
pub mod decoder;
pub mod filterbank;
pub mod input;
pub mod loudness;
pub mod oamd;
pub mod rates;
pub mod render;
pub mod resample;
pub mod spectra;
// Generated from the C tables by tools/c_tables_to_rust.py (src/tables/, split at the 512-line limit); not reformatted.
#[rustfmt::skip]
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
