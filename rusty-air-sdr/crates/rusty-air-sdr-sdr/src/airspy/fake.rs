// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A fake Airspy or HydraSDR for the tests. It refuses all that the maker's
//! library would not send: a wrong direction, wValue, wIndex or length, a
//! stream before the receiver is on, a halt that is not cleared where the
//! library clears it. Its state stays when the driver closes it.

use super::*;
use crate::feed::ByteStream;
use crate::guard::{Dir, Port};
use crate::usb::Control;
use crate::usb::fake::ChanStream;
use std::collections::BTreeSet;
use std::sync::mpsc;

pub type Answer = std::result::Result<Vec<u8>, String>;

/// What the driver did to the radio, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Ev {
    ClearHalt,
    Stream(usize, usize),
    StreamClosed,
    /// Request, wValue, wIndex.
    In(u8, u16, u16),
    /// Request, wValue, wIndex, data.
    Out(u8, u16, u16, Vec<u8>),
}

pub fn get(request: u8, index: u16) -> Ev {
    Ev::In(request, 0, index)
}

pub fn put(request: u8, value: u16, index: u16) -> Ev {
    Ev::Out(request, value, index, vec![])
}

#[derive(Debug, Default)]
pub struct State {
    pub log: Vec<Ev>,
    pub rates: Vec<u32>,
    pub version: &'static str,
    /// HydraSDR: None is firmware before the capability request.
    pub caps: Option<u32>,
    /// HydraSDR: (ADC bits, data format) of each rate.
    pub formats: Vec<(u8, u8)>,
    pub bandwidths: Vec<u32>,
    /// Requests (with their wValue and wIndex) that fail.
    pub refuse: Vec<Ev>,
    /// Requests answered with fewer bytes: request, length.
    pub short: Vec<(u8, usize)>,
    pub no_stream: bool,
    /// The answer to a choice of the input.
    pub port_answer: u8,
    // what the radio has now
    pub bias: bool,
    pub rx: bool,
    pub streaming: bool,
    pub port: u16,
    pub lna: u16,
    pub mixer: u16,
    pub vga: u16,
    pub lna_agc: bool,
    pub mixer_agc: bool,
}

/// A radio on the bench: [`Bench::port`] plugs it in again and again.
#[derive(Clone)]
pub struct Bench {
    pub board: Board,
    pub state: Arc<Mutex<State>>,
}

struct Radio {
    bench: Bench,
    rx: Option<mpsc::Receiver<Vec<u8>>>,
}

/// The stream, which tells the log when the driver lets go of it.
struct Logged(ChanStream, Arc<Mutex<State>>);

impl ByteStream for Logged {
    fn next_block(&mut self, sink: &mut dyn FnMut(&[u8])) -> std::result::Result<(), String> {
        self.0.next_block(sink)
    }
}

impl Drop for Logged {
    fn drop(&mut self) {
        let mut s = lock(&self.1);
        s.streaming = false;
        s.log.push(Ev::StreamClosed);
    }
}

impl Bench {
    pub fn new(board: Board, rates: &[u32]) -> Bench {
        let state = State {
            rates: rates.to_vec(),
            port_answer: 1,
            version: match board {
                Board::Airspy => "AirSpy NOS v1.0.0",
                Board::HydraSdr => "HydraSDR RFOne v1.1.0",
            },
            ..State::default()
        };
        Bench {
            board,
            state: Arc::new(Mutex::new(state)),
        }
    }

    pub fn now(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub fn try_start(
        &self,
        args: &str,
        rate: f64,
    ) -> (Result<AirspySource>, mpsc::Sender<Vec<u8>>) {
        let (tx, rx) = mpsc::channel();
        let mut cfg = AirspyConfig::from_args(&Args::parse(args), rate).unwrap();
        cfg.board = self.board;
        let radio = Radio {
            bench: self.clone(),
            rx: Some(rx),
        };
        let name = format!("{} 1234", self.board.label());
        (AirspySource::start(Box::new(radio), name, cfg), tx)
    }

    pub fn start(&self, args: &str, rate: f64) -> (AirspySource, mpsc::Sender<Vec<u8>>) {
        let (s, tx) = self.try_start(args, rate);
        (s.unwrap(), tx)
    }

    /// The log so far, which starts again empty.
    pub fn take_log(&self) -> Vec<Ev> {
        std::mem::take(&mut self.now().log)
    }
}

/// Request and direction of all in `log`.
pub fn requests(log: &[Ev]) -> BTreeSet<(u8, Dir)> {
    log.iter()
        .filter_map(|e| match e {
            Ev::In(r, ..) => Some((*r, Dir::In)),
            Ev::Out(r, ..) => Some((*r, Dir::Out)),
            _ => None,
        })
        .collect()
}

fn stall() -> String {
    "the radio refused the request".into()
}

/// The count for index 0, else the list; a wrong length is refused.
fn list(v: &[u32], index: u16, len: usize) -> Answer {
    match usize::from(index) {
        0 if len == 4 => Ok((v.len() as u32).to_le_bytes().to_vec()),
        n if n > 0 && n <= v.len() && len == 4 * n => {
            Ok(v[..n].iter().flat_map(|r| r.to_le_bytes()).collect())
        }
        _ => Err(stall()),
    }
}

impl State {
    fn answer(&mut self, hydra: bool, r: u8, value: u16, index: u16, len: usize) -> Answer {
        let one = |ok: bool| {
            if ok && len == 1 {
                Ok(vec![1])
            } else {
                Err(stall())
            }
        };
        let info = |s: &State| {
            let entry =
                |(r, (b, f)): (&u32, &(u8, u8))| [&r.to_le_bytes()[..], &[*b, *f, 0, 0]].concat();
            s.rates.iter().zip(&s.formats).flat_map(entry).collect()
        };
        match (r, value) {
            (req::VERSION_STRING_READ, 0) if index == 0 && len == 127 => Ok(self.version.into()),
            (req::GET_SAMPLERATES, 0) => list(&self.rates, index, len),
            (req::GET_SAMPLERATES, 1)
                if hydra
                    && usize::from(index) == self.rates.len()
                    && len == 8 * self.rates.len() =>
            {
                Ok(info(self))
            }
            (req::SET_SAMPLERATE, 0) => one(usize::from(index) < self.rates.len().max(2)),
            // not while it receives
            (req::SET_PACKING, 0) => one(index == 0 && !self.rx),
            (req::SET_LNA_GAIN, 0) => {
                self.lna = index;
                one(index <= 14)
            }
            (req::SET_MIXER_GAIN, 0) => {
                self.mixer = index;
                one(index <= 15)
            }
            (req::SET_VGA_GAIN, 0) => {
                self.vga = index;
                one(index <= 15)
            }
            (req::SET_LNA_AGC, 0) => {
                self.lna_agc = index == 1;
                one(index <= 1)
            }
            (req::SET_MIXER_AGC, 0) => {
                self.mixer_agc = index == 1;
                one(index <= 1)
            }
            (hydra::GET_CAPABILITIES, 0) if hydra && index == 0 && len == 4 => self
                .caps
                .map(|c| c.to_le_bytes().to_vec())
                .ok_or_else(stall),
            (hydra::GET_BANDWIDTHS, 0) if hydra => list(&self.bandwidths, index, len),
            (hydra::SET_RF_PORT, 0) if hydra && index <= 2 && len == 1 => {
                self.port = index;
                Ok(vec![self.port_answer])
            }
            // the firmware sets a bandwidth of its own when the receiver goes on
            (hydra::SET_BANDWIDTH, 0) if hydra => {
                one(self.rx && usize::from(index) < self.bandwidths.len())
            }
            _ => Err(stall()),
        }
    }

    fn take(&mut self, hydra: bool, r: u8, value: u16, index: u16, data: &[u8]) -> bool {
        // the last thing before this request
        let before = self.log.iter().rev().nth(1).cloned();
        match (r, value, index, data.len()) {
            (req::RECEIVER_MODE, 0, 0, 0) => {
                self.rx = false;
                true
            }
            (req::RECEIVER_MODE, 1, 0, 0) => {
                self.rx = true;
                before
                    == Some(match hydra {
                        true => put(req::RECEIVER_MODE, 0, 0),
                        false => Ev::ClearHalt,
                    })
            }
            (req::SET_FREQ, 0, 0, n) => n == if hydra { 8 } else { 4 },
            (req::GPIO_WRITE, on @ 0..=1, BIAS_GPIO, 0) if !hydra => {
                self.bias = on == 1;
                true
            }
            (hydra::SET_RF_BIAS, 0, on @ 0..=1, 0) if hydra => {
                self.bias = on == 1;
                on == 0 || self.port == 0
            }
            _ => false,
        }
    }
}

impl Control for Radio {
    fn vendor_in(&mut self, request: u8, value: u16, index: u16, len: usize) -> Answer {
        let hydra = self.bench.board == Board::HydraSdr;
        let mut s = self.bench.now();
        let ev = Ev::In(request, value, index);
        s.log.push(ev.clone());
        if s.refuse.contains(&ev) {
            return Err(stall());
        }
        let mut v = s.answer(hydra, request, value, index, len)?;
        if let Some((_, n)) = s.short.iter().find(|x| x.0 == request) {
            v.truncate(*n);
        }
        Ok(v)
    }

    fn vendor_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> std::result::Result<(), String> {
        let hydra = self.bench.board == Board::HydraSdr;
        let mut s = self.bench.now();
        let ev = Ev::Out(request, value, index, data.to_vec());
        s.log.push(ev.clone());
        // a refused request may still have had its effect
        let ok = s.take(hydra, request, value, index, data);
        if ok && !s.refuse.contains(&ev) {
            Ok(())
        } else {
            Err(stall())
        }
    }
}

impl Port for Radio {
    fn select_alt(&mut self, _: u8) -> Result<()> {
        Err(Error::Device("no alternate setting".into()))
    }

    fn clear_rx_halt(&mut self) -> Result<()> {
        let mut s = self.bench.now();
        s.log.push(Ev::ClearHalt);
        assert!(!s.streaming, "the endpoint is in use");
        Ok(())
    }

    fn rx_stream(&mut self, transfers: usize, size: usize) -> Result<Box<dyn ByteStream>> {
        let mut s = self.bench.now();
        s.log.push(Ev::Stream(transfers, size));
        let cleared = s.log.iter().rev().nth(1) == Some(&Ev::ClearHalt);
        if s.no_stream || !s.rx || (self.bench.board == Board::HydraSdr) != cleared {
            return Err(Error::Device("no stream".into()));
        }
        s.streaming = true;
        let rx = ChanStream(self.rx.take().expect("one stream"));
        Ok(Box::new(Logged(rx, self.bench.state.clone())))
    }
}
