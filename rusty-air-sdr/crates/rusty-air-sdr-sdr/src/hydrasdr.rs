// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The HydraSDR RFOne through the vendor's libhydrasdr: driver "hydrasdr"
//! with `use=vendor` (the FFI is the crate `rusty-air-sdr-hydrasdr`). Our
//! own driver for the RFOne, the default, is [`crate::airspy`] with
//! [`Board::HydraSdr`](crate::airspy::Board); the Source section's Driver
//! list (see [`crate::choice`]) lets the user fall back on the vendor's code.
//!
//! Arguments as the own driver: `serial=`, `gain=`, `gainmode=`, `lna=`,
//! `mixer=`, `vga=`, `bias=on`, `port=ant|cable1|cable2`, `ppm=`, `freq=`.

use crate::airspy::{self, AirspyConfig, AirspyGain, Board, hydra, pick_rate, stages_for};
use crate::args::Args;
use crate::feed::{DEFAULT_QUEUE, Feed};
use crate::usb::Found;
use rusty_air_sdr_core::{Complex32, Error, GainStage, Hz, Result, Source};
use rusty_air_sdr_hydrasdr::Device;
use std::sync::Arc;

/// The Radio list name of an RFOne on the app's own driver.
pub fn picker_name(f: &Found) -> String {
    let tail = &f.serial[f.serial.len().saturating_sub(4)..];
    format!("HydraSDR RFOne {tail}").trim().to_owned()
}

/// Whether libhydrasdr loads, for the Driver list (cached by the loader).
pub fn vendor_status() -> std::result::Result<(), String> {
    match rusty_air_sdr_hydrasdr::load_problem() {
        None => Ok(()),
        Some(p) => Err(p),
    }
}

/// `serial=` as libhydrasdr's number: the hex digits after "HYDRASDR SN:".
pub fn parse_serial(s: &str) -> Result<u64> {
    let t = s.trim();
    let t = t
        .strip_prefix("HYDRASDR SN:")
        .unwrap_or(t)
        .trim_start_matches("0x");
    u64::from_str_radix(t, 16)
        .map_err(|_| Error::Format(format!("HydraSDR: serial={s} is not a hex serial number")))
}

fn dev(e: String) -> Error {
    Error::Device(e)
}

/// An RFOne receiving through libhydrasdr.
pub struct HydraLibSource {
    dev: Device,
    feed: Arc<Feed>,
    cfg: AirspyConfig,
    rate: f64,
    center: Hz,
}

pub fn open(a: &Args, rate: f64) -> Result<HydraLibSource> {
    if let Some(p) = rusty_air_sdr_hydrasdr::load_problem() {
        return Err(Error::Device(format!("HydraSDR: {p}")));
    }
    let mut cfg = AirspyConfig::from_args(a, rate)?;
    cfg.board = Board::HydraSdr;
    let serial = a.get("serial").map_or(Ok(0), parse_serial)?;
    let mut d = Device::open(serial).map_err(dev)?;
    let rates = d.samplerates();
    let (_, r) = pick_rate(&rates, cfg.rate)
        .ok_or_else(|| Error::Device("HydraSDR: libhydrasdr lists no sample rates".into()))?;
    d.set_samplerate(r).map_err(dev)?;
    if cfg.bias && cfg.port != 0 {
        log::warn!("HydraSDR: antenna power is on the ANT input only; left off");
        cfg.bias = false;
    }
    d.set_port(cfg.port).map_err(dev)?;
    d.set_freq(airspy::freq_word(cfg.center, cfg.ppm))
        .map_err(dev)?;
    gain(&mut d, cfg.gain)?;
    if cfg.bias {
        d.set_bias(true).map_err(dev)?;
    }
    let version = d.version();
    let tail = format!("{serial:016X}");
    let name = format!("HydraSDR RFOne {} (library)", &tail[12..]);
    if !version.is_empty() {
        log::info!("{name}: firmware {version}");
    }
    let feed = Feed::new(name, DEFAULT_QUEUE);
    let f = feed.clone();
    d.start(Box::new(move |s: &[Complex32]| f.push(s)))
        .map_err(dev)?;
    Ok(HydraLibSource {
        dev: d,
        feed,
        rate: f64::from(r),
        center: cfg.center,
        cfg,
    })
}

fn gain(d: &mut Device, g: AirspyGain) -> Result<()> {
    match g {
        AirspyGain::Auto => d.set_agc(5),
        AirspyGain::Step { step, sensitivity } => {
            let (l, m, v) = stages_for(step, sensitivity);
            d.set_stages(l, m, v)
        }
        AirspyGain::Stages { lna, mixer, vga } => d.set_stages(lna, mixer, vga),
    }
    .map_err(dev)
}

impl HydraLibSource {
    fn set_hydra_gain(&mut self, g: AirspyGain) -> Result<()> {
        gain(&mut self.dev, g)?;
        self.cfg.gain = g;
        Ok(())
    }

    fn stage_values(&self) -> (u8, u8, u8) {
        match self.cfg.gain {
            AirspyGain::Auto => (8, 8, 5),
            AirspyGain::Step { step, sensitivity } => stages_for(step, sensitivity),
            AirspyGain::Stages { lna, mixer, vga } => (lna, mixer, vga),
        }
    }

    pub fn set_bias_tee(&mut self, on: bool) -> Result<()> {
        if on && self.cfg.port != 0 {
            return Err(Error::Unsupported(
                "HydraSDR: antenna power is on the ANT input only".into(),
            ));
        }
        self.dev.set_bias(on).map_err(dev)
    }
}

impl Source for HydraLibSource {
    fn sample_rate(&self) -> f64 {
        self.rate
    }

    fn center_frequency(&self) -> Hz {
        self.center
    }

    fn set_center_frequency(&mut self, f: Hz) -> Result<Hz> {
        self.dev
            .set_freq(airspy::freq_word(f, self.cfg.ppm))
            .map_err(dev)?;
        self.center = if self.cfg.ppm == 0.0 {
            airspy::freq_word(f, 0.0) as f64
        } else {
            f
        };
        Ok(self.center)
    }

    /// As the own driver: a step 0..21 of the linearity table, None = AGC.
    fn set_gain(&mut self, db: Option<f32>) -> Result<()> {
        let g = match db {
            None => AirspyGain::Auto,
            Some(d) => AirspyGain::Step {
                step: if d.is_finite() { d.round() as i32 } else { 0 },
                sensitivity: false,
            },
        };
        self.set_hydra_gain(g)
    }

    fn gain_stages(&self) -> Vec<GainStage> {
        let (l, m, v) = self.stage_values();
        vec![
            GainStage::new("hydrasdr.lna", "LNA", (0.0, 14.0), 1.0, "", f32::from(l)),
            GainStage::new(
                "hydrasdr.mixer",
                "Mixer",
                (0.0, 15.0),
                1.0,
                "",
                f32::from(m),
            ),
            GainStage::new("hydrasdr.vga", "VGA", (0.0, 15.0), 1.0, "", f32::from(v)),
        ]
    }

    fn set_gain_stage(&mut self, key: &str, value: f32) -> Result<()> {
        let stages = self.gain_stages();
        let Some(st) = stages.iter().find(|s| s.key == key) else {
            return Err(Error::Unsupported(format!("HydraSDR: gain stage {key}")));
        };
        let x = st.snap(value) as u8;
        let (mut lna, mut mixer, mut vga) = self.stage_values();
        match key {
            "hydrasdr.lna" => lna = x,
            "hydrasdr.mixer" => mixer = x,
            _ => vga = x,
        }
        self.set_hydra_gain(AirspyGain::Stages { lna, mixer, vga })
    }

    fn read(&mut self, out: &mut [Complex32]) -> Result<usize> {
        let n = self.feed.read(out)?;
        if n == 0 && !self.dev.is_streaming() {
            self.feed
                .fail("libhydrasdr stopped the stream (the radio unplugged, or a USB error)");
        }
        Ok(n)
    }

    fn is_realtime(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        let (l, m, v) = self.stage_values();
        let g = match self.cfg.gain {
            AirspyGain::Auto => "AGC".to_owned(),
            AirspyGain::Step { step, .. } => format!("gain {step}"),
            AirspyGain::Stages { .. } => format!("LNA {l} mixer {m} VGA {v}"),
        };
        let port = hydra::PORTS[usize::from(self.cfg.port.min(2))];
        self.feed
            .describe(&format!("{} Msps, {g}, {port}", self.rate / 1e6))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serials_and_ports() {
        assert_eq!(
            parse_serial("HYDRASDR SN:0123456789ABCDEF").unwrap(),
            0x0123_4567_89ab_cdef
        );
        assert_eq!(parse_serial("0x1f").unwrap(), 0x1f);
        assert!(parse_serial("zz").is_err());
        assert_eq!(hydra::parse_port("cable2").unwrap(), 2);
        assert_eq!(hydra::parse_port("1").unwrap(), 1);
        assert!(hydra::parse_port("3").is_err());
    }

    #[test]
    fn missing_library_is_an_error_not_a_crash() {
        // no libhydrasdr in CI: opening says so; on a machine with it and no
        // radio, the library's own error
        assert!(open(&Args::parse("serial=1"), 2.4e6).is_err());
        assert!(crate::open("hydrasdr", "serial=1,use=vendor", 2.4e6).is_err());
        assert_eq!(crate::choice::driver_choices("hydrasdr").len(), 2);
    }
}
