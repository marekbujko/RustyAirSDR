// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The transmission into a program that listens for IQ (the `toListener` path of OnAir's
//! `tx_netsink.cpp`): SimTX's transmission source "GNU Radio IQ", or a GNU Radio TCP source in
//! server mode. RustyAirSDR connects to it, as GNU Radio's TCP sink does, and sends bare
//! interleaved little-endian float32 I and Q: no header, no frequency. The receiving program takes
//! the sample rate from its own setting (SimTX: Bandwidth) and puts the middle of the IQ on its own
//! carrier. Paced at the rate. Nothing goes on the air from here: SimTX is a simulator.

use super::{Pacer, SinkCounters};
use rusty_air_sdr_core::{Complex32, Error, Hz, Result, Sink};
use std::io::{ErrorKind, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// SimTX's suggested IQ port.
pub const SIMTX_IQ_PORT: u16 = 7355;

/// Bare float32 IQ to a listening program.
pub struct ListenerSink {
    addr: String,
    s: Option<TcpStream>,
    rate: f64,
    center: Hz,
    pacer: Pacer,
    buf: Vec<u8>,
    pub counters: Arc<SinkCounters>,
}

/// The sample rate for a listening program, which has to be told the same number: the one chosen,
/// else the first usual rate from 48 kHz up that holds a signal needing `min_hz`.
pub fn listener_rate(chosen_hz: f64, min_hz: f64) -> f64 {
    if chosen_hz > 0.0 {
        return chosen_hz;
    }
    [48e3, 96e3, 192e3, 250e3, 500e3, 1e6, 2e6, 5e6, 10e6]
        .into_iter()
        .find(|&r| r >= min_hz)
        .unwrap_or(min_hz)
}

impl ListenerSink {
    /// Connects to the program at `addr` ("host:port"; 127.0.0.1:7355 is SimTX on this computer).
    pub fn open(addr: &str, rate: f64, center: Hz) -> Result<ListenerSink> {
        let sa = addr
            .to_socket_addrs()
            .map_err(|e| Error::Device(format!("the address \"{addr}\" was not found: {e}")))?
            .next();
        let sa =
            sa.ok_or_else(|| Error::Device(format!("the address \"{addr}\" has no IP address")))?;
        let s = TcpStream::connect_timeout(&sa, Duration::from_secs(3)).map_err(|e| {
            Error::Device(format!(
                "nothing listens at {addr} ({e}). In SimTX choose the transmission source GNU Radio IQ with IQ port {} and start it first, then send again",
                sa.port()
            ))
        })?;
        let _ = s.set_nodelay(true);
        s.set_nonblocking(true)?;
        Ok(ListenerSink {
            addr: addr.to_owned(),
            s: Some(s),
            rate,
            center,
            pacer: Pacer::new(rate),
            buf: Vec::new(),
            counters: Arc::default(),
        })
    }

    /// All the bytes, or false: the program is gone, or took nothing for two seconds (never blocks
    /// Stop for longer).
    fn send(s: &mut TcpStream, mut b: &[u8]) -> bool {
        let mut since = Instant::now();
        while !b.is_empty() {
            match s.write(b) {
                Ok(0) => return false,
                Ok(n) => {
                    b = &b[n..];
                    since = Instant::now();
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                    if since.elapsed() > Duration::from_secs(2) {
                        return false;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return false,
            }
        }
        true
    }

    /// The program keeps what it was given and may go on sending it after the stream ends, so the
    /// last thing it holds is silence: a short run of zeros, then a clean end (100 ms at most).
    fn end_stream(&mut self) {
        let Some(mut s) = self.s.take() else { return };
        let n = (self.rate * 0.25).clamp(4096.0, 32768.0) as usize;
        let zeros = vec![0u8; n * 8];
        let mut b = &zeros[..];
        let until = Instant::now() + Duration::from_millis(100);
        while !b.is_empty() && Instant::now() < until {
            match s.write(b) {
                Ok(0) => break,
                Ok(k) => b = &b[k..],
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(_) => break,
            }
        }
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
}

impl Sink for ListenerSink {
    fn sample_rate(&self) -> f64 {
        self.rate
    }
    fn center_frequency(&self) -> Hz {
        self.center
    }
    /// The listening program sets the frequency (SimTX: its own); kept for the log only.
    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        if f.is_finite() && f >= 0.0 {
            self.center = f;
        }
        Ok(self.center)
    }
    fn set_gain(&mut self, _db: f32) -> Result<()> {
        Ok(())
    }
    fn write(&mut self, iq: &[Complex32]) -> Result<usize> {
        let Some(s) = self.s.as_mut() else {
            return Err(Error::Device("the connection is closed".into()));
        };
        self.buf.clear();
        for z in iq {
            self.buf.extend_from_slice(&z.re.to_le_bytes());
            self.buf.extend_from_slice(&z.im.to_le_bytes());
        }
        if !Self::send(s, &self.buf) {
            self.s = None;
            self.counters.clients.store(0, Ordering::Relaxed);
            return Err(Error::Device(format!(
                "the program at {} closed the connection or stopped taking samples. Check that SimTX's Bandwidth is {:.0}, the sample rate being sent",
                self.addr, self.rate
            )));
        }
        self.counters.clients.store(1, Ordering::Relaxed);
        self.counters
            .samples
            .fetch_add(iq.len() as u64, Ordering::Relaxed);
        self.counters
            .bytes
            .fetch_add(self.buf.len() as u64, Ordering::Relaxed);
        self.pacer.wait(iq.len());
        Ok(iq.len())
    }
    fn finish(&mut self) -> Result<()> {
        self.end_stream();
        Ok(())
    }
    fn describe(&self) -> String {
        format!("network (SimTX / GNU Radio at {})", self.addr)
    }
}

impl Drop for ListenerSink {
    fn drop(&mut self) {
        self.end_stream();
    }
}
