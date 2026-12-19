// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! Frame lengths and the decoder resampling ratio of TS 103 190-1 Tables 83 (48 kHz) and 84 (44.1 kHz).
//! Port of libac4dec `rates.c`.

const T83_LEN: [i32; 14] = [
    1920, 1920, 2048, 1536, 1536, 960, 960, 1024, 768, 768, 512, 384, 384, 2048,
];
const T83_UP: [i32; 14] = [
    1001, 25, 15, 1001, 25, 1001, 25, 15, 1001, 25, 15, 1001, 25, 1,
];
const T83_DOWN: [i32; 14] = [960, 24, 16, 960, 24, 960, 24, 16, 960, 24, 16, 960, 24, 1];

/// frame_len_base, or 0 when the pair is not defined.
pub fn frame_len_base(fs_index: i32, frame_rate_index: i32) -> i32 {
    if fs_index == 1 && (0..14).contains(&frame_rate_index) {
        return T83_LEN[frame_rate_index as usize];
    }
    if fs_index == 0 && frame_rate_index == 13 {
        return 2048;
    }
    0
}

/// The decoder resampling ratio (up, down); (1, 1) where none.
pub fn rate_ratio(fs_index: i32, frame_rate_index: i32) -> (i32, i32) {
    if fs_index == 1 && (0..14).contains(&frame_rate_index) {
        let i = frame_rate_index as usize;
        return (T83_UP[i], T83_DOWN[i]);
    }
    (1, 1)
}
