// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The binary interface of LimeSuite's C API (`LimeSuite.h`, the `LMS_*`
//! functions), which LimeSuite and LimeSuiteNG's legacy API library both
//! export: struct layouts, constants and signatures written out from the
//! public header, in this project's own names. Nothing of the header is
//! copied.

use std::ffi::{c_char, c_int, c_uint, c_void};

/// `lms_device_t`: an opaque handle.
pub type Dev = c_void;

/// `lms_info_str_t`: one entry of `LMS_GetDeviceList`.
pub const INFO_LEN: usize = 256;
/// `lms_name_t` is 16 bytes in LimeSuite and 64 in LimeSuiteNG: the antenna
/// list is read into room for the larger and its stride found after.
pub const NAME_LEN_MAX: usize = 64;
pub const NAME_LEN_OLD: usize = 16;
/// Most entries an antenna list may have here.
pub const MAX_NAMES: usize = 32;

/// `LMS_CLOCK_REF`, `LMS_CLOCK_EXTREF`.
pub const CLOCK_REF: usize = 0x0000;
pub const CLOCK_EXTREF: usize = 0x0006;

/// `LMS_NCO_VAL_COUNT`.
pub const NCO_VALUES: usize = 16;

/// `lms_range_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Range {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

/// `lms_stream_t`. The two C enums are `int` sized.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Stream {
    pub handle: usize,
    pub is_tx: bool,
    pub channel: u32,
    pub fifo_size: u32,
    pub throughput_vs_latency: f32,
    pub data_fmt: c_int,
    pub link_fmt: c_int,
}

/// `dataFmt`: 32-bit float I/Q, full scale +-1.
pub const FMT_F32: c_int = 0;
/// `linkFmt`: the library's choice, and packed 12-bit (the Mini's ADC has 12 bits).
pub const LINK_DEFAULT: c_int = 0;
pub const LINK_I12: c_int = 2;

/// `lms_stream_meta_t`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Meta {
    pub timestamp: u64,
    pub wait_for_timestamp: bool,
    pub flush_partial_packet: bool,
}

/// `struct LMS7Parameter`: bits `msb..=lsb` of the LMS7002M register
/// `address`, passed by value to `LMS_ReadParam` / `LMS_WriteParam`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Param {
    pub address: u16,
    pub msb: u8,
    pub lsb: u8,
    pub default_value: u16,
    pub name: *const c_char,
    pub tooltip: *const c_char,
}

const fn param(address: u16, msb: u8, lsb: u8, default_value: u16, name: &'static std::ffi::CStr) -> Param {
    Param { address, msb, lsb, default_value, name: name.as_ptr(), tooltip: c"".as_ptr() }
}

/// The LMS7002M fields the gain stages use (register map of the chip's data sheet).
pub fn mac() -> Param {
    param(0x0020, 1, 0, 3, c"MAC")
}
pub fn g_lna_rfe() -> Param {
    param(0x0113, 9, 6, 15, c"G_LNA_RFE")
}
pub fn g_tia_rfe() -> Param {
    param(0x0113, 1, 0, 3, c"G_TIA_RFE")
}
pub fn g_pga_rbb() -> Param {
    param(0x0119, 4, 0, 11, c"G_PGA_RBB")
}
pub fn rcc_ctl_pga_rbb() -> Param {
    param(0x011A, 13, 9, 23, c"RCC_CTL_PGA_RBB")
}
pub fn c_ctl_pga_rbb() -> Param {
    param(0x011A, 6, 0, 2, c"C_CTL_PGA_RBB")
}

pub type FnDeviceList = unsafe extern "C" fn(*mut c_char) -> c_int;
pub type FnOpen = unsafe extern "C" fn(*mut *mut Dev, *const c_char, *mut c_void) -> c_int;
pub type FnDev = unsafe extern "C" fn(*mut Dev) -> c_int;
pub type FnEnable = unsafe extern "C" fn(*mut Dev, bool, usize, bool) -> c_int;
pub type FnSetRate = unsafe extern "C" fn(*mut Dev, f64, usize) -> c_int;
pub type FnGetRate = unsafe extern "C" fn(*mut Dev, bool, usize, *mut f64, *mut f64) -> c_int;
pub type FnRange = unsafe extern "C" fn(*mut Dev, bool, *mut Range) -> c_int;
pub type FnChanF64 = unsafe extern "C" fn(*mut Dev, bool, usize, f64) -> c_int;
pub type FnNames = unsafe extern "C" fn(*mut Dev, bool, usize, *mut c_char) -> c_int;
pub type FnChanIndex = unsafe extern "C" fn(*mut Dev, bool, usize, usize) -> c_int;
pub type FnGain = unsafe extern "C" fn(*mut Dev, bool, usize, c_uint) -> c_int;
pub type FnCalibrate = unsafe extern "C" fn(*mut Dev, bool, usize, f64, c_uint) -> c_int;
pub type FnStreamDev = unsafe extern "C" fn(*mut Dev, *mut Stream) -> c_int;
pub type FnStream = unsafe extern "C" fn(*mut Stream) -> c_int;
pub type FnRecv = unsafe extern "C" fn(*mut Stream, *mut c_void, usize, *mut Meta, c_uint) -> c_int;
pub type FnGetClock = unsafe extern "C" fn(*mut Dev, usize, *mut f64) -> c_int;
pub type FnSetClock = unsafe extern "C" fn(*mut Dev, usize, f64) -> c_int;
pub type FnLastError = unsafe extern "C" fn() -> *const c_char;
pub type FnSetNco = unsafe extern "C" fn(*mut Dev, bool, usize, *const f64, f64) -> c_int;
pub type FnNcoIndex = unsafe extern "C" fn(*mut Dev, bool, usize, c_int, bool) -> c_int;
pub type FnReadParam = unsafe extern "C" fn(*mut Dev, Param, *mut u16) -> c_int;
pub type FnWriteParam = unsafe extern "C" fn(*mut Dev, Param, u16) -> c_int;
