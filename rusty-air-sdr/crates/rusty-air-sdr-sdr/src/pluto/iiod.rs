// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A client of IIOD, the server of the Linux IIO devices in a PlutoSDR, in
//! its text protocol (the one of libiio 0.x, which every Pluto firmware
//! speaks). Written from the protocol as libiio's `iiod-client.c` and
//! `iiod/ops.c` (v0.25) send and answer it:
//!
//! - a command is one line ending in "\r\n"; the answer starts with a line
//!   holding a number: a negative number is an error (-errno);
//! - `PRINT`: the length, then the context XML and "\n";
//! - `READ <dev> [INPUT|OUTPUT <chan>] <attr>`: the length, then the value and "\n";
//! - `WRITE <dev> [INPUT|OUTPUT <chan>] <attr> <len>`, then the value; the answer is the number;
//! - `OPEN <dev> <samples> <mask>`, `CLOSE <dev>`: the number;
//! - `READBUF <dev> <bytes>`: blocks of (length line, the mask line after the
//!   first one only, the bytes), until the bytes are all sent or a length of 0.
//!
//! The transport is a [`Link`]: a TCP connection (port 30431) or a pair of
//! USB bulk endpoints (a "pipe" of the IIO interface).

use crate::feed::ByteStream;
use std::time::{Duration, Instant};

/// The TCP port of IIOD.
pub const PORT: u16 = 30431;

/// A byte stream to IIOD.
pub trait Link: Send {
    /// Sends all of `b`.
    fn send(&mut self, b: &[u8]) -> Result<(), String>;
    /// Reads what has come, waiting up to about 100 ms. Ok(0) = nothing yet.
    fn recv(&mut self, buf: &mut [u8]) -> Result<usize, String>;
}

/// The text of an IIOD error number (a negative errno of Linux).
pub fn errno_text(code: i64) -> String {
    let what = match -code {
        1 => "not permitted",
        2 => "no such device or attribute",
        5 => "input/output error",
        9 => "the buffer is closed",
        12 => "out of memory",
        13 => "permission denied",
        16 => "busy: another program is using the radio",
        19 => "no such device",
        22 => "the radio refused the value",
        32 => "the connection broke",
        110 => "timed out",
        _ => "error",
    };
    format!("{what} (error {})", -code)
}

/// The command side of an IIOD connection.
pub struct Iiod {
    link: Box<dyn Link>,
    /// Bytes read but not used yet.
    pending: Vec<u8>,
    /// How long a command may wait for its answer.
    pub timeout: Duration,
    scratch: Vec<u8>,
}

impl Iiod {
    pub fn new(link: Box<dyn Link>) -> Iiod {
        Iiod {
            link,
            pending: Vec::new(),
            timeout: Duration::from_secs(5),
            scratch: vec![0; 64 * 1024],
        }
    }

    /// Reads more into `pending`; Ok(false) = nothing came within ~100 ms.
    fn fill(&mut self) -> Result<bool, String> {
        let n = self.link.recv(&mut self.scratch)?;
        self.pending.extend_from_slice(&self.scratch[..n]);
        Ok(n > 0)
    }

    /// A whole line from `pending`, if one is there (without "\r\n").
    fn take_line(&mut self) -> Option<String> {
        let at = self.pending.iter().position(|&b| b == b'\n')?;
        let line: Vec<u8> = self.pending.drain(..=at).collect();
        Some(
            String::from_utf8_lossy(&line)
                .trim_end_matches(['\r', '\n'])
                .to_owned(),
        )
    }

    fn read_line(&mut self) -> Result<String, String> {
        let until = Instant::now() + self.timeout;
        loop {
            if let Some(l) = self.take_line() {
                return Ok(l);
            }
            if !self.fill()? && Instant::now() > until {
                return Err("the radio did not answer".into());
            }
        }
    }

    /// The next number line (empty lines are skipped, as libiio does).
    fn read_number(&mut self) -> Result<i64, String> {
        loop {
            let l = self.read_line()?;
            let t = l.trim();
            if t.is_empty() {
                continue;
            }
            return t.parse().map_err(|_| {
                format!(
                    "the radio sent \"{}\" where a number belongs",
                    t.chars().take(40).collect::<String>()
                )
            });
        }
    }

    fn read_exact(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let until = Instant::now() + self.timeout;
        while self.pending.len() < n {
            if !self.fill()? && Instant::now() > until {
                return Err("the radio stopped sending".into());
            }
        }
        Ok(self.pending.drain(..n).collect())
    }

    /// Sends a command line and reads the number that answers it.
    pub fn command(&mut self, line: &str) -> Result<i64, String> {
        self.link.send(format!("{line}\r\n").as_bytes())?;
        self.read_number()
    }

    /// The context description (XML).
    pub fn print(&mut self) -> Result<String, String> {
        let n = self.command("PRINT")?;
        if n < 0 {
            return Err(errno_text(n));
        }
        if n > 16 << 20 {
            return Err("the context description is too long".into());
        }
        let b = self.read_exact(n as usize + 1)?;
        Ok(String::from_utf8_lossy(&b[..n as usize]).into_owned())
    }

    /// "dev INPUT chan attr" or "dev attr".
    fn target(dev: &str, chan: Option<(&str, bool)>, attr: &str) -> String {
        match chan {
            Some((c, out)) => format!("{dev} {} {c} {attr}", if out { "OUTPUT" } else { "INPUT" }),
            None => format!("{dev} {attr}"),
        }
    }

    /// Reads an attribute of a device (`chan` None) or of a channel (id, output).
    pub fn read_attr(
        &mut self,
        dev: &str,
        chan: Option<(&str, bool)>,
        attr: &str,
    ) -> Result<String, String> {
        let n = self.command(&format!("READ {}", Self::target(dev, chan, attr)))?;
        if n < 0 {
            return Err(errno_text(n));
        }
        if n > 1 << 20 {
            return Err("the attribute is too long".into());
        }
        let b = self.read_exact(n as usize + 1)?;
        let v = String::from_utf8_lossy(&b[..n as usize]).into_owned();
        Ok(v.trim_end_matches(['\0', '\n']).trim().to_owned())
    }

    /// Writes an attribute (the value goes with its ending NUL, as libiio sends it).
    pub fn write_attr(
        &mut self,
        dev: &str,
        chan: Option<(&str, bool)>,
        attr: &str,
        value: &str,
    ) -> Result<(), String> {
        let mut data = value.as_bytes().to_vec();
        data.push(0);
        let head = format!("WRITE {} {}\r\n", Self::target(dev, chan, attr), data.len());
        self.link.send(head.as_bytes())?;
        self.link.send(&data)?;
        let n = self.read_number()?;
        if n < 0 {
            return Err(errno_text(n));
        }
        Ok(())
    }

    /// Opens the stream of device `dev`: buffers of `samples` samples of the
    /// channels in `mask`.
    pub fn open(&mut self, dev: &str, samples: usize, mask: &str) -> Result<(), String> {
        let n = self.command(&format!("OPEN {dev} {samples} {mask}"))?;
        if n < 0 {
            return Err(errno_text(n));
        }
        Ok(())
    }

    /// The stream of an opened device, read by `READBUF` commands of `bytes` each.
    pub fn into_stream(self, dev: &str, bytes: usize) -> ReadBuf {
        ReadBuf {
            io: self,
            dev: dev.to_owned(),
            bytes,
            state: State::Idle,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// No READBUF sent.
    Idle,
    /// Waiting for a length line; `left` bytes of the READBUF to come.
    Length { left: usize, first: bool },
    /// Waiting for the mask line, then `chunk` bytes.
    Mask { chunk: usize, left: usize },
    /// `chunk` bytes of this block still to come.
    Data { chunk: usize, left: usize },
}

/// The samples of an opened device, as a [`ByteStream`] for the reader thread.
pub struct ReadBuf {
    io: Iiod,
    dev: String,
    bytes: usize,
    state: State,
}

impl ReadBuf {
    /// One step of the protocol on what is in `pending`; true when it moved.
    fn step(&mut self, sink: &mut dyn FnMut(&[u8]), gave: &mut bool) -> Result<bool, String> {
        match self.state {
            State::Idle => {
                let cmd = format!("READBUF {} {}\r\n", self.dev, self.bytes);
                self.io.link.send(cmd.as_bytes())?;
                self.state = State::Length {
                    left: self.bytes,
                    first: true,
                };
                Ok(true)
            }
            State::Length { left, first } => {
                let Some(l) = self.io.take_line() else {
                    return Ok(false);
                };
                let t = l.trim();
                if t.is_empty() {
                    return Ok(true);
                }
                let n: i64 = t.parse().map_err(|_| {
                    "the radio sent something that is not a sample block".to_string()
                })?;
                self.state = match n {
                    n if n < 0 => return Err(errno_text(n)),
                    0 => State::Idle,
                    n if first => State::Mask {
                        chunk: n as usize,
                        left,
                    },
                    n => State::Data {
                        chunk: n as usize,
                        left,
                    },
                };
                Ok(true)
            }
            State::Mask { chunk, left } => {
                if self.io.take_line().is_none() {
                    return Ok(false);
                }
                self.state = State::Data { chunk, left };
                Ok(true)
            }
            State::Data { chunk, left } => {
                let n = chunk.min(self.io.pending.len());
                if n == 0 {
                    return Ok(false);
                }
                sink(&self.io.pending[..n]);
                self.io.pending.drain(..n);
                *gave = true;
                let (chunk, left) = (chunk - n, left.saturating_sub(n));
                self.state = match (chunk, left) {
                    (_, 0) => State::Idle,
                    (0, left) => State::Length { left, first: false },
                    (chunk, left) => State::Data { chunk, left },
                };
                Ok(true)
            }
        }
    }
}

impl ByteStream for ReadBuf {
    fn next_block(&mut self, sink: &mut dyn FnMut(&[u8])) -> Result<(), String> {
        let mut gave = false;
        loop {
            while self.step(sink, &mut gave)? {
                if gave && self.io.pending.is_empty() {
                    return Ok(());
                }
            }
            if gave || !self.io.fill()? {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    /// A link that answers from a script, in pieces of `step` bytes.
    struct Script {
        input: VecDeque<u8>,
        step: usize,
        sent: Arc<Mutex<Vec<u8>>>,
    }

    impl Link for Script {
        fn send(&mut self, b: &[u8]) -> Result<(), String> {
            self.sent.lock().unwrap().extend_from_slice(b);
            Ok(())
        }
        fn recv(&mut self, buf: &mut [u8]) -> Result<usize, String> {
            if self.input.is_empty() {
                return Err("closed".into());
            }
            let n = self.step.min(buf.len()).min(self.input.len());
            for b in buf.iter_mut().take(n) {
                *b = self.input.pop_front().unwrap_or(0);
            }
            Ok(n)
        }
    }

    fn client(answer: &[u8], step: usize) -> (Iiod, Arc<Mutex<Vec<u8>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let s = Script {
            input: answer.iter().copied().collect(),
            step,
            sent: Arc::clone(&sent),
        };
        (Iiod::new(Box::new(s)), sent)
    }

    #[test]
    fn attributes_and_errors() {
        let (mut c, sent) = client(b"\n10\n2400000000\n0\n-22\n", 3);
        assert_eq!(
            c.read_attr("iio:device0", Some(("altvoltage0", true)), "frequency")
                .unwrap(),
            "2400000000"
        );
        c.write_attr(
            "iio:device0",
            Some(("voltage0", false)),
            "hardwaregain",
            "20",
        )
        .unwrap();
        let e = c
            .write_attr("iio:device0", None, "xo_correction", "x")
            .unwrap_err();
        assert!(e.contains("refused"), "{e}");
        let s = String::from_utf8_lossy(&sent.lock().unwrap()).into_owned();
        assert!(s.starts_with("READ iio:device0 OUTPUT altvoltage0 frequency\r\n"));
        assert!(s.contains("WRITE iio:device0 INPUT voltage0 hardwaregain 3\r\n20\0"));
        assert!(s.contains("WRITE iio:device0 xo_correction 2\r\nx\0"));
    }

    #[test]
    fn readbuf_blocks_with_mask_once() {
        // two blocks of 4 bytes for a READBUF of 8, then a READBUF cut short by 0
        let answer = b"4\n00000003\nABCD4\nEFGH4\n00000003\nIJKL0\n";
        for step in [1, 2, 5, 64] {
            let (c, sent) = client(answer, step);
            let mut s = c.into_stream("iio:device4", 8);
            let mut got = Vec::new();
            while s.next_block(&mut |b| got.extend_from_slice(b)).is_ok() {}
            assert_eq!(got, b"ABCDEFGHIJKL", "step {step}");
            let cmds = String::from_utf8_lossy(&sent.lock().unwrap()).into_owned();
            assert!(
                cmds.starts_with("READBUF iio:device4 8\r\nREADBUF iio:device4 8\r\n"),
                "{cmds}"
            );
        }
    }

    #[test]
    fn readbuf_error_is_reported() {
        let (c, _) = client(b"-16\n", 64);
        let mut s = c.into_stream("iio:device4", 8);
        let e = s.next_block(&mut |_| {}).unwrap_err();
        assert!(e.contains("busy"), "{e}");
    }
}
