// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The part of UHD's C interface (`uhd.h`, UHD 3.15 and 4.x) this driver
//! calls, written out in our own words: the handles, the structs passed by
//! value or pointer, the constants and the function signatures. Only the
//! receive side: this crate never transmits, so the transmit functions are
//! not even looked up.

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_void};

/// `uhd_error`: 0 is success.
pub type Err = c_int;
pub const ERROR_NONE: Err = 0;

/// Opaque handles (pointers to the library's own objects).
pub type Usrp = *mut c_void;
pub type RxStreamer = *mut c_void;
pub type RxMetadata = *mut c_void;
pub type Range = *mut c_void;
pub type StrVec = *mut c_void;
pub type Sensor = *mut c_void;

/// `uhd_tune_request_policy_t`: let UHD split the frequency between the
/// LO and the DSP.
pub const POLICY_AUTO: c_int = 65;

/// `uhd_tune_request_t`.
#[repr(C)]
pub struct TuneRequest {
    pub target_freq: f64,
    pub rf_freq_policy: c_int,
    pub rf_freq: f64,
    pub dsp_freq_policy: c_int,
    pub dsp_freq: f64,
    pub args: *mut c_char,
}

/// `uhd_tune_result_t`.
#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct TuneResult {
    pub clipped_rf_freq: f64,
    pub target_rf_freq: f64,
    pub actual_rf_freq: f64,
    pub target_dsp_freq: f64,
    pub actual_dsp_freq: f64,
}

/// `uhd_stream_args_t`.
#[repr(C)]
pub struct StreamArgs {
    pub cpu_format: *mut c_char,
    pub otw_format: *mut c_char,
    pub args: *mut c_char,
    pub channel_list: *mut usize,
    pub n_channels: c_int,
}

/// `uhd_stream_mode_t`.
pub const START_CONTINUOUS: c_int = 97;
pub const STOP_CONTINUOUS: c_int = 111;

/// `uhd_stream_cmd_t`.
#[repr(C)]
pub struct StreamCmd {
    pub stream_mode: c_int,
    pub num_samps: usize,
    pub stream_now: bool,
    pub time_spec_full_secs: i64,
    pub time_spec_frac_secs: f64,
}

/// `uhd_rx_metadata_error_code_t`.
pub const RX_NONE: c_int = 0x0;
pub const RX_TIMEOUT: c_int = 0x1;
pub const RX_OVERFLOW: c_int = 0x8;

pub type FnFind = unsafe extern "C" fn(*const c_char, *mut StrVec) -> Err;
pub type FnHandleOut = unsafe extern "C" fn(*mut *mut c_void) -> Err;
pub type FnStrVecSize = unsafe extern "C" fn(StrVec, *mut usize) -> Err;
pub type FnStrVecAt = unsafe extern "C" fn(StrVec, usize, *mut c_char, usize) -> Err;
pub type FnMake = unsafe extern "C" fn(*mut Usrp, *const c_char) -> Err;
pub type FnSetRate = unsafe extern "C" fn(Usrp, f64, usize) -> Err;
pub type FnGetRate = unsafe extern "C" fn(Usrp, usize, *mut f64) -> Err;
pub type FnChanRange = unsafe extern "C" fn(Usrp, usize, Range) -> Err;
pub type FnSetFreq = unsafe extern "C" fn(Usrp, *mut TuneRequest, usize, *mut TuneResult) -> Err;
pub type FnGetFreq = unsafe extern "C" fn(Usrp, usize, *mut f64) -> Err;
pub type FnSetGain = unsafe extern "C" fn(Usrp, f64, usize, *const c_char) -> Err;
pub type FnGetGain = unsafe extern "C" fn(Usrp, usize, *const c_char, *mut f64) -> Err;
pub type FnGainRange = unsafe extern "C" fn(Usrp, *const c_char, usize, Range) -> Err;
pub type FnSetAgc = unsafe extern "C" fn(Usrp, bool, usize) -> Err;
pub type FnSetBw = unsafe extern "C" fn(Usrp, f64, usize) -> Err;
pub type FnGetStream = unsafe extern "C" fn(Usrp, *mut StreamArgs, RxStreamer) -> Err;
pub type FnMaxSamps = unsafe extern "C" fn(RxStreamer, *mut usize) -> Err;
pub type FnRecv = unsafe extern "C" fn(
    RxStreamer,
    *mut *mut c_void,
    usize,
    *mut RxMetadata,
    f64,
    bool,
    *mut usize,
) -> Err;
pub type FnStreamCmd = unsafe extern "C" fn(RxStreamer, *const StreamCmd) -> Err;
pub type FnMdErr = unsafe extern "C" fn(RxMetadata, *mut c_int) -> Err;
pub type FnRangeEnd = unsafe extern "C" fn(Range, *mut f64) -> Err;
pub type FnLastError = unsafe extern "C" fn(*mut c_char, usize) -> Err;
pub type FnUsrpLastError = unsafe extern "C" fn(Usrp, *mut c_char, usize) -> Err;
pub type FnNumChannels = unsafe extern "C" fn(Usrp, *mut usize) -> Err;
pub type FnChanStrings = unsafe extern "C" fn(Usrp, usize, *mut StrVec) -> Err;
pub type FnSetAntenna = unsafe extern "C" fn(Usrp, *const c_char, usize) -> Err;
pub type FnSetSource = unsafe extern "C" fn(Usrp, *const c_char, usize) -> Err;
pub type FnMboardSensor = unsafe extern "C" fn(Usrp, *const c_char, usize, *mut Sensor) -> Err;
pub type FnSensorBool = unsafe extern "C" fn(Sensor, *mut bool) -> Err;
