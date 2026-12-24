// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A fake Airspy HF+ for the tests.

use super::*;
use crate::feed::ByteStream;
use crate::usb::Control;
use crate::usb::fake::ChanStream;
use std::sync::mpsc;

pub type Answer = std::result::Result<Vec<u8>, String>;

/// What the driver did to the radio, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Ev {
    Alt(u8),
    ClearHalt,
    Stream(usize, usize),
    /// Request, wIndex.
    In(u8, u16),
    /// Request, wValue, wIndex, data.
    Out(u8, u16, u16, Vec<u8>),
}

/// A radio that refuses every request that libairspyhf would not send: a
/// wrong direction, wValue, wIndex or length, a too low LO, a stream without
/// the alternate setting. Zero IF at 912 and 768 kHz, else low IF.
pub struct FakeHf {
    pub log: Arc<Mutex<Vec<Ev>>>,
    /// The answer to GET_FREQ_DELTA; the test may change it.
    pub delta: Arc<Mutex<Answer>>,
    pub lists_rates: bool,
    /// False: the request that switches the receiver on fails.
    pub starts: bool,
    pub filter_gain: Answer,
    /// Empty: old firmware, which does not know the request.
    pub att_steps: Vec<f32>,
    pub flash: Vec<u8>,
    pub rx: Option<mpsc::Receiver<Vec<u8>>>,
    pub alt: u8,
    pub khz: u32,
    pub rate: Option<usize>,
    /// The other end of the stream: gone, with an error of the stream, once the
    /// receiver goes off while it streams.
    pub ends: Option<mpsc::Sender<Vec<u8>>>,
    /// Requests (with their wValue) that fail.
    pub refuse: Vec<(u8, u16)>,
}

pub const RATES: [u32; 4] = [912_000, 768_000, 384_000, 192_000];
pub const LOW_IF: [u8; 4] = [0, 0, 1, 1];

pub fn stall() -> Answer {
    Err("the radio refused the request".into())
}

impl Control for FakeHf {
    fn vendor_in(&mut self, request: u8, value: u16, index: u16, len: usize) -> Answer {
        lock(&self.log).push(Ev::In(request, index));
        let steps = self.att_steps.len();
        match (request, value, index, len) {
            (req::GET_SAMPLERATES, 0, 0, 4) if self.lists_rates => Ok(4u32.to_le_bytes().to_vec()),
            (req::GET_SAMPLERATES, 0, 4, 16) if self.lists_rates => {
                Ok(RATES.iter().flat_map(|r| r.to_le_bytes()).collect())
            }
            (req::GET_SAMPLERATE_ARCHITECTURES, 0, 4, 4) => Ok(LOW_IF.to_vec()),
            (req::GET_ATT_STEPS, 0, 0, 4) if steps > 0 => Ok((steps as u32).to_le_bytes().to_vec()),
            (req::GET_ATT_STEPS, 0, n, len)
                if n > 0 && usize::from(n) == steps && len == 4 * steps =>
            {
                Ok(self
                    .att_steps
                    .iter()
                    .flat_map(|a| a.to_le_bytes())
                    .collect())
            }
            (req::CONFIG_READ, 0, 0, 256) => Ok(self.flash.clone()),
            (req::GET_FILTER_GAIN, 0, 0, 1) => self.filter_gain.clone(),
            (req::GET_FREQ_DELTA, 0, 0, 4) => lock(&self.delta).clone(),
            (req::GET_BIAS_TEE_COUNT, 0, 0, 4) => Ok(1i32.to_le_bytes().to_vec()),
            _ => stall(),
        }
    }

    fn vendor_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> std::result::Result<(), String> {
        lock(&self.log).push(Ev::Out(request, value, index, data.to_vec()));
        if self.refuse.contains(&(request, value)) {
            return stall().map(|_| ());
        }
        if (request, value) == (req::RECEIVER_MODE, 0) && self.rx.is_none() && self.ends.is_some() {
            self.ends = None;
            // the reader sees the error before the driver goes on
            std::thread::sleep(Duration::from_millis(100));
        }
        let zero_if = |i: usize| LOW_IF[i] == 0;
        let ok = match (request, value, index, data.len()) {
            (req::SET_FREQ, 0, 0, 4) => {
                self.khz = u32::from_be_bytes(data.try_into().unwrap());
                let zero = self.rate.is_none_or(zero_if);
                self.khz
                    >= if zero {
                        MIN_ZERO_IF_KHZ
                    } else {
                        MIN_LOW_IF_KHZ
                    }
            }
            (req::SET_SAMPLERATE, 0, 0..4, 0) => {
                let i = usize::from(index);
                self.rate = Some(i);
                !zero_if(i) || self.khz >= MIN_ZERO_IF_KHZ
            }
            (req::RECEIVER_MODE, 0, 0, 0) => true,
            // on: only once the stream is open
            (req::RECEIVER_MODE, 1, 0, 0) => self.starts && self.rx.is_none(),
            (
                req::SET_AGC | req::SET_AGC_THRESHOLD | req::SET_LNA | req::SET_BIAS_TEE,
                0..=1,
                0,
                0,
            ) => true,
            (req::SET_ATT, step, 0, 0) => {
                let known = [self.att_steps.len(), 9][usize::from(self.att_steps.is_empty())];
                usize::from(step) < known
            }
            (req::SET_VCTCXO_CALIBRATION, _, 0, 0) => true,
            (req::SET_FRONTEND_OPTIONS, _, _, 0) => true,
            _ => false,
        };
        if ok { Ok(()) } else { stall().map(|_| ()) }
    }
}

impl Port for FakeHf {
    fn select_alt(&mut self, alt: u8) -> Result<()> {
        lock(&self.log).push(Ev::Alt(alt));
        self.alt = alt;
        Ok(())
    }

    fn clear_rx_halt(&mut self) -> Result<()> {
        lock(&self.log).push(Ev::ClearHalt);
        Ok(())
    }

    fn rx_stream(&mut self, transfers: usize, size: usize) -> Result<Box<dyn ByteStream>> {
        lock(&self.log).push(Ev::Stream(transfers, size));
        match self.rx.take() {
            Some(rx) if self.alt == ALT_RX => Ok(Box::new(ChanStream(rx))),
            _ => Err(Error::Device("specified endpoint does not exist".into())),
        }
    }
}
