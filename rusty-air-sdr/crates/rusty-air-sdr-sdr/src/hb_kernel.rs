// SPDX-License-Identifier: MIT AND GPL-3.0-or-later
// Copyright (C) 2014, Youssef Touil <youssef@airspy.com>
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors (the form in Rust)
//
// The numbers are HB_KERNEL_FLOAT of libairspy (https://github.com/airspy/airspyone_host, libairspy/src/filters.h),
// whose licence is:
//
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
// documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
// rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
// persons to whom the Software is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
// Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
// WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
// COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
// OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

//! The half-band low-pass of libairspy and libhydrasdr, 47 taps, for
//! [`crate::realiq::RealToIq`]. Only this table is from the library.

/// The centre tap.
pub const CENTRE: f32 = 0.5;

/// Every second tap from the end to the centre. The taps between them are 0,
/// and the other side is the same.
pub const SIDE: [f32; 12] = [
    -0.000_998_606_3,
    0.001_695_637_3,
    -0.003_054_430_2,
    0.005_055_504_4,
    -0.007_901_319,
    0.011_873_357,
    -0.017_411_16,
    0.025_304_817,
    -0.037_225_224,
    0.057_533_287,
    -0.102_327_46,
    0.317_034_48,
];
