// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The binary interface of SoapySDR's C API (ABI 0.8), written out from its
//! public headers (Boost Software License 1.0): the types and constants this
//! driver uses, nothing else. The library itself is the user's own install.

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_long, c_longlong, c_void};

/// `SOAPY_SDR_RX`.
pub const RX: c_int = 1;

/// Results of the stream calls (`SoapySDR/Errors.h`).
pub const TIMEOUT: c_int = -1;
pub const STREAM_ERROR: c_int = -2;
pub const CORRUPTION: c_int = -3;
pub const OVERFLOW: c_int = -4;
pub const NOT_SUPPORTED: c_int = -5;
pub const TIME_ERROR: c_int = -6;
pub const UNDERFLOW: c_int = -7;

/// `SoapySDRRange`: a span of values, step 0 = continuous.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Range {
    pub minimum: f64,
    pub maximum: f64,
    pub step: f64,
}

/// `SoapySDRKwargs`: `size` keys and values.
#[repr(C)]
pub struct Kwargs {
    pub size: usize,
    pub keys: *mut *mut c_char,
    pub vals: *mut *mut c_char,
}

impl Kwargs {
    /// No arguments (passed where the API takes optional ones).
    pub const fn empty() -> Kwargs {
        Kwargs {
            size: 0,
            keys: std::ptr::null_mut(),
            vals: std::ptr::null_mut(),
        }
    }
}

pub type Device = c_void;
pub type Stream = c_void;

pub type FnStr = unsafe extern "C" fn() -> *const c_char;
pub type FnErrToStr = unsafe extern "C" fn(c_int) -> *const c_char;
pub type FnFree = unsafe extern "C" fn(*mut c_void);
pub type FnListModules = unsafe extern "C" fn(*mut usize) -> *mut *mut c_char;
pub type FnUnloadModule = unsafe extern "C" fn(*const c_char) -> *mut c_char;
pub type FnStringsClear = unsafe extern "C" fn(*mut *mut *mut c_char, usize);
pub type FnKwargsListClear = unsafe extern "C" fn(*mut Kwargs, usize);
pub type FnEnumerate = unsafe extern "C" fn(*const c_char, *mut usize) -> *mut Kwargs;
pub type FnMake = unsafe extern "C" fn(*const c_char) -> *mut Device;
pub type FnUnmake = unsafe extern "C" fn(*mut Device) -> c_int;
pub type FnDriverKey = unsafe extern "C" fn(*const Device) -> *mut c_char;
pub type FnNumChannels = unsafe extern "C" fn(*const Device, c_int) -> usize;
pub type FnRanges = unsafe extern "C" fn(*const Device, c_int, usize, *mut usize) -> *mut Range;
pub type FnSetF64 = unsafe extern "C" fn(*mut Device, c_int, usize, f64) -> c_int;
pub type FnGetF64 = unsafe extern "C" fn(*const Device, c_int, usize) -> f64;
pub type FnSetFreq = unsafe extern "C" fn(*mut Device, c_int, usize, f64, *const Kwargs) -> c_int;
pub type FnList = unsafe extern "C" fn(*const Device, c_int, usize, *mut usize) -> *mut *mut c_char;
pub type FnHas = unsafe extern "C" fn(*const Device, c_int, usize) -> bool;
pub type FnSetBool = unsafe extern "C" fn(*mut Device, c_int, usize, bool) -> c_int;
pub type FnSetElem = unsafe extern "C" fn(*mut Device, c_int, usize, *const c_char, f64) -> c_int;
pub type FnGetElem = unsafe extern "C" fn(*const Device, c_int, usize, *const c_char) -> f64;
pub type FnRange = unsafe extern "C" fn(*const Device, c_int, usize) -> Range;
pub type FnElemRange = unsafe extern "C" fn(*const Device, c_int, usize, *const c_char) -> Range;
pub type FnSetStr = unsafe extern "C" fn(*mut Device, c_int, usize, *const c_char) -> c_int;
pub type FnWriteSetting = unsafe extern "C" fn(*mut Device, *const c_char, *const c_char) -> c_int;
pub type FnSetupStream = unsafe extern "C" fn(
    *mut Device,
    c_int,
    *const c_char,
    *const usize,
    usize,
    *const Kwargs,
) -> *mut Stream;
pub type FnCloseStream = unsafe extern "C" fn(*mut Device, *mut Stream) -> c_int;
pub type FnActivate =
    unsafe extern "C" fn(*mut Device, *mut Stream, c_int, c_longlong, usize) -> c_int;
pub type FnDeactivate = unsafe extern "C" fn(*mut Device, *mut Stream, c_int, c_longlong) -> c_int;
pub type FnReadStream = unsafe extern "C" fn(
    *mut Device,
    *mut Stream,
    *const *mut c_void,
    usize,
    *mut c_int,
    *mut c_longlong,
    c_long,
) -> c_int;
