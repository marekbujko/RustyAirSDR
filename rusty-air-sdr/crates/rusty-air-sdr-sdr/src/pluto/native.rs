// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The PlutoSDR through Analog Devices' libiio (`use=vendor`): the same
//! set-up as the built-in driver ([`super::PlutoSource::start`]), with
//! libiio's context for the attributes and its buffer for the samples.

use super::{Ctl, DEFAULT_HOST, PlutoSource, RX};
use crate::args::Args;
use crate::feed::ByteStream;
use rusty_air_sdr_core::{Error, Result};
use rusty_air_sdr_libiio::{Context, RxBuffer};
use std::sync::OnceLock;

/// Whether libiio loads, and if not, what to install (asked once).
pub fn status() -> std::result::Result<(), String> {
    static S: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    S.get_or_init(|| rusty_air_sdr_libiio::version().map(|_| ()))
        .clone()
}

struct NativeCtl(Context);

impl Ctl for NativeCtl {
    fn read(
        &mut self,
        dev: &str,
        chan: Option<(&str, bool)>,
        attr: &str,
    ) -> std::result::Result<String, String> {
        self.0.read_attr(dev, chan, attr)
    }
    fn write(
        &mut self,
        dev: &str,
        chan: Option<(&str, bool)>,
        attr: &str,
        v: &str,
    ) -> std::result::Result<(), String> {
        self.0.write_attr(dev, chan, attr, v)
    }
}

struct NativeStream(RxBuffer);

impl ByteStream for NativeStream {
    fn next_block(&mut self, sink: &mut dyn FnMut(&[u8])) -> std::result::Result<(), String> {
        self.0.refill(sink)
    }
}

/// The libiio URI for the arguments: `uri=` as given, `host=` as "ip:",
/// `serial=` from libiio's USB scan, else the first Pluto on USB, else 192.168.2.1.
fn uri_for(args: &Args) -> Result<String> {
    if let Some(u) = args.get("uri").map(str::trim).filter(|u| !u.is_empty()) {
        return Ok(u.to_owned());
    }
    if let Some(h) = args.get("host").map(str::trim).filter(|h| !h.is_empty()) {
        return Ok(format!("ip:{h}"));
    }
    let usb = rusty_air_sdr_libiio::scan("usb");
    if let Some(s) = args.get("serial").map(str::trim).filter(|s| !s.is_empty()) {
        let s = s.to_ascii_lowercase();
        return usb
            .iter()
            .find(|(_, d)| d.to_ascii_lowercase().contains(&s))
            .map(|(u, _)| u.clone())
            .ok_or_else(|| {
                Error::Device(format!(
                    "libiio finds no PlutoSDR with serial number {s} on USB"
                ))
            });
    }
    let pluto = usb
        .iter()
        .find(|(_, d)| d.contains("Pluto") || d.contains("PLUTO"))
        .or(usb.first());
    Ok(pluto.map_or_else(|| format!("ip:{DEFAULT_HOST}"), |(u, _)| u.clone()))
}

pub fn open(args: &Args, rate: f64) -> Result<PlutoSource> {
    status().map_err(|e| Error::Device(format!("PlutoSDR (libiio): {e}")))?;
    let uri = uri_for(args)?;
    let name = format!("PlutoSDR {uri}");
    let ctx = Context::open(&uri).map_err(|e| Error::Device(format!("{name}: {e}")))?;
    ctx.set_timeout(3000);
    let model = ctx.attr("hw_model").unwrap_or_else(|| "PlutoSDR".into());
    let version = rusty_air_sdr_libiio::version().unwrap_or_default();
    // one context: on USB a second one could not claim the interface
    let stream_ctx = ctx.clone();
    let n2 = name.clone();
    PlutoSource::start(
        name,
        format!("{model}, libiio {version}"),
        Box::new(NativeCtl(ctx)),
        rate,
        Box::new(move |samples| {
            let b = stream_ctx
                .rx_buffer(RX, &["voltage0", "voltage1"], samples)
                .map_err(|e| Error::Device(format!("{n2}: {e}")))?;
            let c = b.canceller();
            Ok((
                Box::new(NativeStream(b)) as Box<dyn ByteStream>,
                Some(Box::new(move || c.cancel()) as Box<dyn Fn() + Send>),
            ))
        }),
    )
}
