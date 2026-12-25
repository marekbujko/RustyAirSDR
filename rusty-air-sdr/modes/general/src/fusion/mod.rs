// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Yaesu System Fusion (C4FM 4800 symbols/s, 12.5 kHz): frame coding, receiver and test signal. The voice
//! sub-frames are counted, and go to the user's codec plug-ins when they are installed.

pub mod proto;
pub mod rx;
pub mod signal;

#[cfg(test)]
mod tests;
