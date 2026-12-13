// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The binary interface of the SDRplay API 3.x that the driver uses: struct
//! layouts, constants and function types, in our own names (port of
//! `legacy/core/src/source/sdrplay_api_min.h`, written out from the API
//! 3.15 headers). Interoperability facts only; no SDRplay header or library
//! is shipped. Natural alignment, 4-byte C enums (written as `i32`/`u32`),
//! the platform's C calling convention.
#![allow(non_snake_case, dead_code)]

use std::ffi::{c_char, c_short, c_uint, c_void};

pub type Err = i32;
pub const SUCCESS: Err = 0;
pub const GAIN_UPDATE_ERROR: Err = 4;
pub const RF_UPDATE_ERROR: Err = 5;
pub const FS_UPDATE_ERROR: Err = 6;

pub const MAX_DEVICES: usize = 16;
pub const MAX_SER_NO_LEN: usize = 64;

/// `hwVer` values.
pub const RSP1: u8 = 1;
pub const RSP1A: u8 = 255;
pub const RSP2: u8 = 2;
pub const RSPDUO: u8 = 3;
pub const RSPDX: u8 = 4;
pub const RSP1B: u8 = 6;
pub const RSPDX_R2: u8 = 7;

// update reasons
pub const UPDATE_NONE: u32 = 0;
pub const UPDATE_DEV_PPM: u32 = 0x0000_0002;
pub const UPDATE_RSP1A_BIAS_T: u32 = 0x0000_0010;
pub const UPDATE_RSP1A_RF_NOTCH: u32 = 0x0000_0020;
pub const UPDATE_RSP1A_DAB_NOTCH: u32 = 0x0000_0040;
pub const UPDATE_RSP2_BIAS_T: u32 = 0x0000_0080;
pub const UPDATE_RSP2_RF_NOTCH: u32 = 0x0000_0400;
pub const UPDATE_TUNER_GR: u32 = 0x0000_8000;
pub const UPDATE_TUNER_FRF: u32 = 0x0002_0000;
pub const UPDATE_TUNER_BW: u32 = 0x0004_0000;
pub const UPDATE_CTRL_OVERLOAD_ACK: u32 = 0x0400_0000;
pub const UPDATE_RSPDUO_BIAS_T: u32 = 0x0800_0000;
pub const UPDATE_RSPDUO_RF_NOTCH: u32 = 0x4000_0000;
pub const UPDATE_RSPDUO_DAB_NOTCH: u32 = 0x8000_0000;
pub const EXT1_NONE: u32 = 0;
pub const EXT1_RSPDX_BIAS_T: u32 = 0x0000_0002;
pub const EXT1_RSPDX_RF_NOTCH: u32 = 0x0000_0008;
pub const EXT1_RSPDX_DAB_NOTCH: u32 = 0x0000_0010;

/// Analogue IF filters (kHz values of `Bw_MHzT`).
pub const BWS: [i32; 8] = [200, 300, 600, 1536, 5000, 6000, 7000, 8000];
pub const IF_ZERO: i32 = 0;
pub const LO_AUTO: i32 = 1;
pub const NORMAL_MIN_GR: i32 = 20;
pub const TUNER_A: i32 = 1;
pub const TUNER_B: i32 = 2;
pub const RSPDUO_SINGLE_TUNER: i32 = 1;
pub const RSPDUO_AMPORT_1: i32 = 1;
pub const RSPDUO_AMPORT_2: i32 = 0;
pub const RSP2_ANTENNA_A: i32 = 5;
pub const RSP2_ANTENNA_B: i32 = 6;
pub const RSP2_AMPORT_1: i32 = 1;
pub const RSP2_AMPORT_2: i32 = 0;
pub const EVENT_POWER_OVERLOAD: i32 = 1;
pub const EVENT_DEVICE_REMOVED: i32 = 2;
pub const EVENT_DEVICE_FAILURE: i32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GainValues {
    pub curr: f32,
    pub max: f32,
    pub min: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Gain {
    pub gRdB: i32,
    pub LNAstate: u8,
    pub syncUpdate: u8,
    pub minGr: i32,
    pub gainVals: GainValues,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RfFreq {
    pub rfHz: f64,
    pub syncUpdate: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DcOffsetTuner {
    pub dcCal: u8,
    pub speedUp: u8,
    pub trackTime: i32,
    pub refreshRateTime: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct TunerParams {
    pub bwType: i32,
    pub ifType: i32,
    pub loMode: i32,
    pub gain: Gain,
    pub rfFreq: RfFreq,
    pub dcOffsetTuner: DcOffsetTuner,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DcOffset {
    pub DCenable: u8,
    pub IQenable: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Decimation {
    pub enable: u8,
    pub decimationFactor: u8,
    pub wideBandSignal: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Agc {
    pub enable: i32,
    pub setPoint_dBfs: i32,
    pub attack_ms: u16,
    pub decay_ms: u16,
    pub decay_delay_ms: u16,
    pub decay_threshold_dB: u16,
    pub syncUpdate: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ControlParams {
    pub dcOffset: DcOffset,
    pub decimation: Decimation,
    pub agc: Agc,
    pub adsbMode: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rsp1aParams {
    pub rfNotchEnable: u8,
    pub rfDabNotchEnable: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rsp1aTunerParams {
    pub biasTEnable: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rsp2Params {
    pub extRefOutputEn: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rsp2TunerParams {
    pub biasTEnable: u8,
    pub amPortSel: i32,
    pub antennaSel: i32,
    pub rfNotchEnable: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDuoParams {
    pub extRefOutputEn: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDuoResetSlaveFlags {
    pub resetGainUpdate: u8,
    pub resetRfUpdate: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDuoTunerParams {
    pub biasTEnable: u8,
    pub tuner1AmPortSel: i32,
    pub tuner1AmNotchEnable: u8,
    pub rfNotchEnable: u8,
    pub rfDabNotchEnable: u8,
    pub resetSlaveFlags: RspDuoResetSlaveFlags,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDxParams {
    pub hdrEnable: u8,
    pub biasTEnable: u8,
    pub antennaSel: i32,
    pub rfNotchEnable: u8,
    pub rfDabNotchEnable: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RspDxTunerParams {
    pub hdrBw: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FsFreq {
    pub fsHz: f64,
    pub syncUpdate: u8,
    pub reCal: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SyncUpdate {
    pub sampleNum: u32,
    pub period: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ResetFlags {
    pub resetGainUpdate: u8,
    pub resetRfUpdate: u8,
    pub resetFsUpdate: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DevParams {
    pub ppm: f64,
    pub fsFreq: FsFreq,
    pub syncUpdate: SyncUpdate,
    pub resetFlags: ResetFlags,
    pub mode: i32,
    pub samplesPerPkt: u32,
    pub rsp1aParams: Rsp1aParams,
    pub rsp2Params: Rsp2Params,
    pub rspDuoParams: RspDuoParams,
    pub rspDxParams: RspDxParams,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RxChannelParams {
    pub tunerParams: TunerParams,
    pub ctrlParams: ControlParams,
    pub rsp1aTunerParams: Rsp1aTunerParams,
    pub rsp2TunerParams: Rsp2TunerParams,
    pub rspDuoTunerParams: RspDuoTunerParams,
    pub rspDxTunerParams: RspDxTunerParams,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Device {
    pub SerNo: [c_char; MAX_SER_NO_LEN],
    pub hwVer: u8,
    pub tuner: i32,
    pub rspDuoMode: i32,
    /// From API 3.08 on; padding before.
    pub valid: u8,
    pub rspDuoSampleFreq: f64,
    pub dev: *mut c_void,
}
impl Default for Device {
    fn default() -> Self {
        Device {
            SerNo: [0; MAX_SER_NO_LEN],
            hwVer: 0,
            tuner: 0,
            rspDuoMode: 0,
            valid: 0,
            rspDuoSampleFreq: 0.0,
            dev: std::ptr::null_mut(),
        }
    }
}
impl Device {
    pub fn serial(&self) -> String {
        let b: Vec<u8> = self
            .SerNo
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        String::from_utf8_lossy(&b).trim().to_owned()
    }
}
#[repr(C)]
pub struct DeviceParams {
    /// Null for an RSPduo slave.
    pub devParams: *mut DevParams,
    pub rxChannelA: *mut RxChannelParams,
    pub rxChannelB: *mut RxChannelParams,
}
#[repr(C)]
pub struct ErrorInfo {
    pub file: [c_char; 256],
    pub function: [c_char; 256],
    pub line: i32,
    pub message: [c_char; 1024],
}
#[repr(C)]
pub struct StreamCbParams {
    pub firstSampleNum: u32,
    pub grChanged: i32,
    pub rfChanged: i32,
    pub fsChanged: i32,
    pub numSamples: u32,
}
/// The event parameters: a union of 16 bytes; only the overload type is read.
#[repr(C, align(8))]
pub struct EventParams {
    pub first: u32,
    pub rest: [u32; 3],
}

pub type StreamCb = unsafe extern "C" fn(
    xi: *mut c_short,
    xq: *mut c_short,
    params: *mut StreamCbParams,
    num: c_uint,
    reset: c_uint,
    ctx: *mut c_void,
);
pub type EventCb =
    unsafe extern "C" fn(id: i32, tuner: i32, params: *mut EventParams, ctx: *mut c_void);

#[repr(C)]
pub struct CallbackFns {
    pub StreamACbFn: Option<StreamCb>,
    pub StreamBCbFn: Option<StreamCb>,
    pub EventCbFn: Option<EventCb>,
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    /// The sizes and offsets of the 3.15 headers (as the legacy driver checked them).
    #[test]
    fn layouts_match_the_api() {
        assert_eq!(size_of::<Gain>(), 24);
        assert_eq!(offset_of!(Gain, minGr), 8);
        assert_eq!(size_of::<RfFreq>(), 16);
        assert_eq!(size_of::<DcOffsetTuner>(), 12);
        assert_eq!(size_of::<TunerParams>(), 72);
        assert_eq!(offset_of!(TunerParams, gain), 12);
        assert_eq!(offset_of!(TunerParams, rfFreq), 40);
        assert_eq!(offset_of!(TunerParams, dcOffsetTuner), 56);
        assert_eq!(size_of::<Agc>(), 20);
        assert_eq!(size_of::<ControlParams>(), 32);
        assert_eq!(offset_of!(ControlParams, agc), 8);
        assert_eq!(offset_of!(ControlParams, adsbMode), 28);
        assert_eq!(size_of::<Rsp2TunerParams>(), 16);
        assert_eq!(size_of::<RspDuoTunerParams>(), 16);
        assert_eq!(offset_of!(RspDuoTunerParams, resetSlaveFlags), 11);
        assert_eq!(size_of::<RspDxParams>(), 12);
        assert_eq!(size_of::<RxChannelParams>(), 144);
        assert_eq!(offset_of!(RxChannelParams, ctrlParams), 72);
        assert_eq!(offset_of!(RxChannelParams, rsp1aTunerParams), 104);
        assert_eq!(offset_of!(RxChannelParams, rsp2TunerParams), 108);
        assert_eq!(offset_of!(RxChannelParams, rspDuoTunerParams), 124);
        assert_eq!(offset_of!(RxChannelParams, rspDxTunerParams), 140);
        assert_eq!(size_of::<DevParams>(), 64);
        assert_eq!(offset_of!(DevParams, fsFreq), 8);
        assert_eq!(offset_of!(DevParams, resetFlags), 32);
        assert_eq!(offset_of!(DevParams, samplesPerPkt), 40);
        assert_eq!(offset_of!(DevParams, rsp1aParams), 44);
        assert_eq!(offset_of!(DevParams, rspDuoParams), 48);
        assert_eq!(offset_of!(DevParams, rspDxParams), 52);
        assert_eq!(size_of::<Device>(), 96);
        assert_eq!(offset_of!(Device, hwVer), 64);
        assert_eq!(offset_of!(Device, valid), 76);
        assert_eq!(offset_of!(Device, rspDuoSampleFreq), 80);
        assert_eq!(offset_of!(Device, dev), 88);
        assert_eq!(size_of::<DeviceParams>(), 24);
        assert_eq!(size_of::<ErrorInfo>(), 1540);
        assert_eq!(offset_of!(ErrorInfo, message), 516);
        assert_eq!(size_of::<EventParams>(), 16);
        assert_eq!(size_of::<StreamCbParams>(), 20);
        assert_eq!(size_of::<CallbackFns>(), 24);
    }
}
