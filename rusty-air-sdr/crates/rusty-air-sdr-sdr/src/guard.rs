// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The guard between the drivers of the Airspy family and the radio.
//!
//! The same vendor requests that tune these radios also erase and write their
//! flash (firmware, calibration), and write the registers of the clock chip
//! and the tuner. One wrong request number can so make a radio useless. The
//! firmware does not even look at the direction of most requests. So a driver
//! never has the USB device itself, but a [`Guarded`], which sends only what
//! is on the list of its radio: request number, direction, wValue and wIndex.
//! Everything else is an error, and nothing goes to the radio.
//!
//! A new request of a driver goes on the list here first. The tests check
//! that each list is exactly what the driver sends.

use crate::feed::ByteStream;
use crate::usb::{Control, UsbDev};
use Dir::{In, Out};
use rusty_air_sdr_core::Result;
use std::ops::RangeInclusive;

/// The sample endpoint of all three radios.
const RX_ENDPOINT: u8 = 0x81;

/// The USB interface of a radio, as far as the drivers need it (a trait so
/// that the tests see the whole start sequence).
pub trait Port: Control {
    /// Selects an alternate setting of the interface.
    fn select_alt(&mut self, alt: u8) -> Result<()>;
    /// Clears a halt of the sample endpoint, which must have no stream open.
    fn clear_rx_halt(&mut self) -> Result<()>;
    /// Opens the sample stream: `transfers` transfers of `size` bytes.
    fn rx_stream(&mut self, transfers: usize, size: usize) -> Result<Box<dyn ByteStream>>;
}

impl Port for UsbDev {
    fn select_alt(&mut self, alt: u8) -> Result<()> {
        self.set_alt(alt)
    }

    fn clear_rx_halt(&mut self) -> Result<()> {
        self.clear_halt_in(RX_ENDPOINT)
    }

    fn rx_stream(&mut self, transfers: usize, size: usize) -> Result<Box<dyn ByteStream>> {
        self.bulk_in(RX_ENDPOINT, transfers, size)
    }
}

/// The direction of a control request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Dir {
    /// Device to host.
    In,
    /// Host to device.
    Out,
}

/// A request that a driver may send, with the values it may have.
#[derive(Debug)]
pub struct Allow {
    pub request: u8,
    pub dir: Dir,
    pub value: RangeInclusive<u16>,
    pub index: RangeInclusive<u16>,
    /// Only with the values that this radio had in its flash when it was last read.
    pub from_flash: bool,
}

const fn allow(
    request: u8,
    dir: Dir,
    value: RangeInclusive<u16>,
    index: RangeInclusive<u16>,
) -> Allow {
    Allow {
        request,
        dir,
        value,
        index,
        from_flash: false,
    }
}

const fn allow_from_flash(request: u8) -> Allow {
    Allow {
        request,
        dir: Out,
        value: ANY,
        index: ANY,
        from_flash: true,
    }
}

/// A request (number, wValue, wIndex) to the radio.
type Request = (u8, u16, u16);

/// All that may go to one kind of radio.
#[derive(Debug)]
pub struct Rules {
    pub radio: &'static str,
    pub allow: &'static [Allow],
    /// The requests that the answer to a request gives leave for (`from_flash`);
    /// None: the answer is not of the flash.
    pub learn: fn(u8, &[u8]) -> Option<Vec<Request>>,
}

const ANY: RangeInclusive<u16> = 0..=u16::MAX;
const ZERO: RangeInclusive<u16> = 0..=0;
const ON_OFF: RangeInclusive<u16> = 0..=1;

/// Airspy R2 and Mini.
pub static AIRSPY: Rules = {
    use crate::airspy::{BIAS_GPIO, req};
    Rules {
        radio: "Airspy",
        learn: |_, _| None,
        allow: &[
            allow(req::RECEIVER_MODE, Out, ON_OFF, ZERO),
            allow(req::VERSION_STRING_READ, In, ZERO, ZERO),
            allow(req::SET_SAMPLERATE, In, ZERO, 0..=15),
            allow(req::SET_FREQ, Out, ZERO, ZERO),
            allow(req::SET_LNA_GAIN, In, ZERO, 0..=14),
            allow(req::SET_MIXER_GAIN, In, ZERO, 0..=15),
            allow(req::SET_VGA_GAIN, In, ZERO, 0..=15),
            allow(req::SET_LNA_AGC, In, ZERO, ON_OFF),
            allow(req::SET_MIXER_AGC, In, ZERO, ON_OFF),
            // only the pin of the antenna power: the others switch parts of the board
            allow(req::GPIO_WRITE, Out, ON_OFF, BIAS_GPIO..=BIAS_GPIO),
            allow(req::GET_SAMPLERATES, In, ZERO, 0..=16),
            allow(req::SET_PACKING, In, ZERO, ZERO),
        ],
    }
};

/// HydraSDR RFOne.
pub static HYDRASDR: Rules = {
    use crate::airspy::{hydra, req};
    Rules {
        radio: "HydraSDR",
        learn: |_, _| None,
        allow: &[
            allow(req::RECEIVER_MODE, Out, ON_OFF, ZERO),
            allow(req::VERSION_STRING_READ, In, ZERO, ZERO),
            allow(req::SET_SAMPLERATE, In, ZERO, 0..=15),
            allow(req::SET_FREQ, Out, ZERO, ZERO),
            allow(req::SET_LNA_GAIN, In, ZERO, 0..=14),
            allow(req::SET_MIXER_GAIN, In, ZERO, 0..=15),
            allow(req::SET_VGA_GAIN, In, ZERO, 0..=15),
            allow(req::SET_LNA_AGC, In, ZERO, ON_OFF),
            allow(req::SET_MIXER_AGC, In, ZERO, ON_OFF),
            allow(hydra::SET_RF_BIAS, Out, ZERO, ON_OFF),
            // wValue 1: the list with the sample formats
            allow(req::GET_SAMPLERATES, In, ON_OFF, 0..=16),
            allow(req::SET_PACKING, In, ZERO, ZERO),
            allow(hydra::SET_RF_PORT, In, ZERO, 0..=2),
            allow(hydra::GET_CAPABILITIES, In, ZERO, ZERO),
            allow(hydra::SET_BANDWIDTH, In, ZERO, 0..=31),
            allow(hydra::GET_BANDWIDTHS, In, ZERO, 0..=32),
        ],
    }
};

/// Airspy HF+ Dual and Discovery. The calibration of the reference and the
/// front end options are those that the radio itself has in its flash; the
/// radio keeps them until it loses power, as with libairspyhf.
pub static AIRSPYHF: Rules = {
    use crate::airspyhf::req;
    Rules {
        radio: "Airspy HF+",
        learn: crate::airspyhf::proto::from_flash,
        allow: &[
            allow(req::RECEIVER_MODE, Out, ON_OFF, ZERO),
            allow(req::SET_FREQ, Out, ZERO, ZERO),
            allow(req::GET_SAMPLERATES, In, ZERO, 0..=100),
            allow(req::SET_SAMPLERATE, Out, ZERO, 0..=99),
            allow(req::CONFIG_READ, In, ZERO, ZERO),
            allow(req::SET_AGC, Out, ON_OFF, ZERO),
            allow(req::SET_AGC_THRESHOLD, Out, ON_OFF, ZERO),
            allow(req::SET_ATT, Out, 0..=255, ZERO),
            allow(req::SET_LNA, Out, ON_OFF, ZERO),
            allow(req::GET_SAMPLERATE_ARCHITECTURES, In, ZERO, 1..=100),
            allow(req::GET_FILTER_GAIN, In, ZERO, ZERO),
            allow(req::GET_FREQ_DELTA, In, ZERO, ZERO),
            allow_from_flash(req::SET_VCTCXO_CALIBRATION),
            allow_from_flash(req::SET_FRONTEND_OPTIONS),
            allow(req::GET_ATT_STEPS, In, ZERO, 0..=256),
            allow(req::GET_BIAS_TEE_COUNT, In, ZERO, ZERO),
            allow(req::SET_BIAS_TEE, Out, ON_OFF, ZERO),
        ],
    }
};

impl Rules {
    fn check(
        &self,
        dir: Dir,
        request: u8,
        value: u16,
        index: u16,
        flash: &[Request],
    ) -> std::result::Result<(), String> {
        let ok = self.allow.iter().any(|a| {
            (a.request, a.dir) == (request, dir)
                && a.value.contains(&value)
                && a.index.contains(&index)
                && (!a.from_flash || flash.contains(&(request, value, index)))
        });
        if ok {
            return Ok(());
        }
        let why = format!(
            "request {request} ({dir:?}, value {value:#x}, index {index:#x}) is not one that this \
             driver may send to the {}; it was not sent, to protect the radio",
            self.radio
        );
        log::error!("{why}");
        Err(why)
    }
}

/// A radio behind the list of what may be sent to it. The device inside
/// cannot be taken out.
pub struct Guarded {
    dev: Box<dyn Port>,
    rules: &'static Rules,
    /// What the last read of the flash gave leave for.
    flash: Vec<Request>,
}

impl Guarded {
    pub fn new(dev: Box<dyn Port>, rules: &'static Rules) -> Guarded {
        Guarded {
            dev,
            rules,
            flash: Vec::new(),
        }
    }

    /// Device to host: reads up to `len` bytes.
    pub fn vendor_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        len: usize,
    ) -> std::result::Result<Vec<u8>, String> {
        self.rules.check(In, request, value, index, &self.flash)?;
        let v = self.dev.vendor_in(request, value, index, len)?;
        if let Some(f) = (self.rules.learn)(request, &v) {
            self.flash = f;
        }
        Ok(v)
    }

    /// Host to device: sends `data`.
    pub fn vendor_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> std::result::Result<(), String> {
        self.rules.check(Out, request, value, index, &self.flash)?;
        self.dev.vendor_out(request, value, index, data)
    }

    pub fn select_alt(&mut self, alt: u8) -> Result<()> {
        self.dev.select_alt(alt)
    }

    pub fn clear_rx_halt(&mut self) -> Result<()> {
        self.dev.clear_rx_halt()
    }

    pub fn rx_stream(&mut self, transfers: usize, size: usize) -> Result<Box<dyn ByteStream>> {
        self.dev.rx_stream(transfers, size)
    }
}

#[cfg(test)]
pub(crate) mod tests;
