// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The two ways to reach IIOD in a PlutoSDR: TCP (the Pluto is a USB network
//! adapter at 192.168.2.1, or on Ethernet), and the "IIO" interface of its
//! USB device. On USB the interface has pairs of bulk endpoints (IN, then
//! OUT); each pair is a "pipe" that carries one IIOD connection. Vendor
//! requests to the interface reset (0), open (1) and close (2) a pipe; pipe
//! 0 carries the commands and pipe 1 the samples. This is how libiio's
//! `usb.c` (v0.25) uses the interface.

use super::iiod::Link;
use crate::feed::ByteStream;
use crate::usb::{ByteSink, Found, UsbDev};
use rusty_air_sdr_core::{Error, Result};
use rusty_air_sdr_source::usbhost;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// IIOD over TCP.
pub struct TcpLink(pub TcpStream);

impl TcpLink {
    pub fn connect(host: &str, port: u16) -> std::result::Result<TcpLink, String> {
        let s = crate::net::connect(host, port, crate::net::CONNECT_TIMEOUT)?;
        let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
        Ok(TcpLink(s))
    }
}

impl Link for TcpLink {
    fn send(&mut self, b: &[u8]) -> std::result::Result<(), String> {
        self.0
            .write_all(b)
            .map_err(|e| format!("connection failed: {e}"))
    }

    fn recv(&mut self, buf: &mut [u8]) -> std::result::Result<usize, String> {
        match self.0.read(buf) {
            Ok(0) => Err("the radio closed the connection".into()),
            Ok(n) => Ok(n),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                Ok(0)
            }
            Err(e) => Err(format!("connection failed: {e}")),
        }
    }
}

impl Drop for TcpLink {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

/// The USB ids of the ADALM-Pluto (and the clones that keep them).
pub const USB_IDS: [(u16, u16); 1] = [(0x0456, 0xb673)];

const RESET_PIPES: u8 = 0;
const OPEN_PIPE: u8 = 1;
const CLOSE_PIPE: u8 = 2;

/// The claimed IIO interface of a Pluto on USB and its endpoint pairs.
#[derive(Clone)]
pub struct UsbIio {
    dev: UsbDev,
    number: u8,
    /// (IN, OUT) endpoint addresses of each pipe.
    pipes: Vec<(u8, u8)>,
}

/// The IIO interface: the vendor-class interface named "IIO", else the
/// first vendor-class one with IN/OUT bulk endpoint pairs. (number, pipes)
fn find_interface(device: &nusb::Device) -> Option<(u8, Vec<(u8, u8)>)> {
    use nusb::MaybeFuture;
    use nusb::descriptors::TransferType;
    use nusb::transfer::Direction;
    let cfg = device.active_configuration().ok()?;
    let mut fallback = None;
    for i in cfg.interfaces() {
        let alt = i.first_alt_setting();
        let eps: Vec<_> = alt.endpoints().collect();
        if alt.class() != 0xff || eps.len() < 2 || eps.len() % 2 != 0 {
            continue;
        }
        let paired = eps.chunks_exact(2).all(|p| {
            p[0].direction() == Direction::In
                && p[1].direction() == Direction::Out
                && p.iter().all(|e| e.transfer_type() == TransferType::Bulk)
        });
        if !paired {
            continue;
        }
        let pipes: Vec<(u8, u8)> = eps
            .chunks_exact(2)
            .map(|p| (p[0].address(), p[1].address()))
            .collect();
        let named = alt
            .string_index()
            .and_then(|s| {
                device
                    .get_string_descriptor(s, 0x0409, Duration::from_millis(500))
                    .wait()
                    .ok()
            })
            .is_some_and(|s| s.trim() == "IIO");
        if named {
            return Some((i.interface_number(), pipes));
        }
        fallback.get_or_insert((i.interface_number(), pipes));
    }
    fallback
}

impl UsbIio {
    /// Opens the Pluto `f` and claims its IIO interface; resets its pipes.
    pub fn open(f: &Found, name: &str) -> Result<UsbIio> {
        let hint = |e: &usbhost::OpenError| usbhost::access_hint(e, "radio");
        let device = f
            .info
            .open()
            .map_err(|e| Error::Device(format!("{name}: cannot open: {e}; {}", hint(&e))))?;
        let (number, pipes) = find_interface(&device).ok_or_else(|| {
            Error::Device(format!("{name}: no IIO interface on USB (old firmware?)"))
        })?;
        if pipes.len() < 2 {
            return Err(Error::Device(format!(
                "{name}: the IIO interface has no pipe for samples"
            )));
        }
        let iface = usbhost::claim(&device, number).map_err(|e| {
            Error::Device(format!(
                "{name}: cannot claim the IIO interface: {e}; {}",
                hint(&e)
            ))
        })?;
        let u = UsbIio {
            dev: UsbDev {
                device,
                iface,
                name: name.to_owned(),
            },
            number,
            pipes,
        };
        u.request(RESET_PIPES, 0)
            .map_err(|e| Error::Device(format!("{name}: cannot reset the IIO pipes: {e}")))?;
        Ok(u)
    }

    fn request(&self, request: u8, value: u16) -> std::result::Result<(), String> {
        use nusb::MaybeFuture;
        use nusb::transfer::{ControlOut, ControlType, Recipient};
        self.dev
            .iface
            .control_out(
                ControlOut {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Interface,
                    request,
                    value,
                    index: u16::from(self.number),
                    data: &[],
                },
                Duration::from_secs(1),
            )
            .wait()
            .map_err(|e| e.to_string())
    }

    /// Opens pipe `n` as a link; `transfers` IN transfers of `size` bytes stay queued.
    pub fn pipe(&self, n: usize, transfers: usize, size: usize) -> Result<UsbLink> {
        let (ep_in, ep_out) = *self.pipes.get(n).ok_or_else(|| {
            Error::Device(format!(
                "{}: the IIO interface has no pipe {n}",
                self.dev.name
            ))
        })?;
        self.request(OPEN_PIPE, n as u16).map_err(|e| {
            Error::Device(format!("{}: cannot open IIO pipe {n}: {e}", self.dev.name))
        })?;
        Ok(UsbLink {
            input: self.dev.bulk_in(ep_in, transfers, size)?,
            output: self.dev.bulk_out(ep_out, 2)?,
            left: Vec::new(),
            owner: self.clone(),
            pipe: n as u16,
        })
    }
}

/// One pipe of the IIO interface.
pub struct UsbLink {
    input: Box<dyn ByteStream>,
    output: Box<dyn ByteSink>,
    /// Bytes of the last IN transfer that did not fit.
    left: Vec<u8>,
    owner: UsbIio,
    pipe: u16,
}

impl Link for UsbLink {
    fn send(&mut self, b: &[u8]) -> std::result::Result<(), String> {
        let until = Instant::now() + Duration::from_secs(5);
        let mut rest = b;
        while !rest.is_empty() {
            let n = self.output.send(rest)?;
            rest = &rest[n..];
            if n == 0 && Instant::now() > until {
                return Err("the radio takes no commands".into());
            }
        }
        Ok(())
    }

    fn recv(&mut self, buf: &mut [u8]) -> std::result::Result<usize, String> {
        if self.left.is_empty() {
            let left = &mut self.left;
            self.input
                .next_block(&mut |b: &[u8]| left.extend_from_slice(b))?;
        }
        let n = buf.len().min(self.left.len());
        buf[..n].copy_from_slice(&self.left[..n]);
        self.left.drain(..n);
        Ok(n)
    }
}

impl Drop for UsbLink {
    fn drop(&mut self) {
        let _ = self.owner.request(CLOSE_PIPE, self.pipe);
    }
}
