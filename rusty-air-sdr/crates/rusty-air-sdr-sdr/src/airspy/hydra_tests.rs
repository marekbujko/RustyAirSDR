// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The HydraSDR RFOne on the Airspy driver, against a fake radio that
//! answers as `hydrasdr_shared.c` expects of the firmware.

use super::*;
use crate::usb::fake::{ChanStream, Log, Req, log_of};
use std::sync::mpsc;

struct FakeHydra {
    log: Log,
    rates: Vec<u32>,
    caps: Option<u32>,
    /// (adc bits, data format) of each rate, for CAP_EXTENDED_SAMPLERATES
    formats: Vec<(u8, u8)>,
    bws: Vec<u32>,
}

impl Control for FakeHydra {
    fn vendor_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        len: usize,
    ) -> std::result::Result<Vec<u8>, String> {
        lock(&self.log).push(Req {
            dir_in: true,
            request,
            value,
            index,
            data: vec![],
        });
        let words = |v: &[u32], n: u16| -> Vec<u8> {
            if n == 0 {
                (v.len() as u32).to_le_bytes().to_vec()
            } else {
                v.iter()
                    .take(n as usize)
                    .flat_map(|r| r.to_le_bytes())
                    .collect()
            }
        };
        Ok(match request {
            req::VERSION_STRING_READ => b"HydraSDR RFOne v1.1.0".to_vec(),
            req::GET_SAMPLERATES if value == 1 => self
                .rates
                .iter()
                .zip(&self.formats)
                .flat_map(|(r, (b, f))| {
                    let mut e = r.to_le_bytes().to_vec();
                    e.extend([*b, *f, 0, 0]);
                    e
                })
                .collect(),
            req::GET_SAMPLERATES => words(&self.rates, index),
            hydra::GET_CAPABILITIES => match self.caps {
                Some(c) if index == 0 => c.to_le_bytes().to_vec(),
                _ => return Err("stall".into()),
            },
            hydra::GET_BANDWIDTHS => words(&self.bws, index),
            _ => vec![1; len.min(1)],
        })
    }
    fn vendor_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> std::result::Result<(), String> {
        lock(&self.log).push(Req {
            dir_in: false,
            request,
            value,
            index,
            data: data.to_vec(),
        });
        Ok(())
    }
}

fn reqs(l: &[Req], r: u8) -> Vec<&Req> {
    l.iter().filter(|x| x.request == r).collect()
}

fn hydra_cfg(args: &str, rate: f64) -> AirspyConfig {
    let mut c = AirspyConfig::from_args(&Args::parse(args), rate).unwrap();
    c.board = Board::HydraSdr;
    c
}

#[test]
fn old_firmware_like_an_airspy_with_its_own_requests() {
    let log = Log::default();
    let dev = Box::new(FakeHydra {
        log: log.clone(),
        rates: vec![10_000_000, 2_500_000],
        caps: None,
        formats: vec![],
        bws: vec![],
    });
    let (_tx, rx) = mpsc::channel();
    let cfg = hydra_cfg("gain=21,bias=on,freq=1090M", 2.4e6);
    let mut s =
        AirspySource::start(dev, Box::new(ChanStream(rx)), "HydraSDR 1234".into(), cfg).unwrap();
    assert_eq!((s.model(), s.sample_rate()), ("RFOne", 2.5e6));
    assert!(
        s.describe()
            .starts_with("HydraSDR RFOne 1234 (2.5 Msps, gain 21"),
        "{}",
        s.describe()
    );
    assert!(s.describe().contains("ANT"));
    let l = log_of(&log);
    // the frequency is 64 bits; the bias tee its own request, not a GPIO
    assert_eq!(
        reqs(&l, req::SET_FREQ)[0].data,
        1_090_000_000u64.to_le_bytes()
    );
    assert_eq!(reqs(&l, hydra::SET_RF_BIAS)[0].index, 1);
    assert!(reqs(&l, req::GPIO_WRITE).is_empty());
    assert_eq!(reqs(&l, hydra::SET_RF_PORT)[0].index, 0);
    // no bandwidth request to firmware that has none
    assert!(reqs(&l, hydra::SET_BANDWIDTH).is_empty());
    s.set_center_frequency(1.7e9).unwrap();
    assert_eq!(
        reqs(&log_of(&log), req::SET_FREQ)[1].data,
        1_700_000_000u64.to_le_bytes()
    );
    // its own stage keys, so that its sliders are kept apart from an Airspy's
    let keys: Vec<_> = s.gain_stages().iter().map(|g| g.key.clone()).collect();
    assert_eq!(keys, ["hydrasdr.lna", "hydrasdr.mixer", "hydrasdr.vga"]);
    s.set_gain_stage("hydrasdr.mixer", 3.0).unwrap();
    assert_eq!(
        reqs(&log_of(&log), req::SET_MIXER_GAIN)
            .last()
            .unwrap()
            .index,
        3
    );
    assert!(s.set_gain_stage("airspy.lna", 3.0).is_err());
    drop(s);
    let l = log_of(&log);
    assert_eq!(reqs(&l, req::RECEIVER_MODE).last().unwrap().value, 0);
    assert_eq!(reqs(&l, hydra::SET_RF_BIAS).last().unwrap().index, 0);
}

#[test]
fn new_firmware_rates_inputs_and_bandwidth() {
    let log = Log::default();
    let dev = Box::new(FakeHydra {
        log: log.clone(),
        // 20 Msps sends 8-bit samples: not used here
        rates: vec![20_000_000, 10_000_000, 2_500_000],
        caps: Some(hydra::CAP_EXTENDED_SAMPLERATES | hydra::CAP_BANDWIDTH),
        formats: vec![(8, 0), (12, 0), (12, 0)],
        bws: vec![1_700_000, 6_000_000, 10_000_000, 12_000_000],
    });
    let (_tx, rx) = mpsc::channel();
    // bias on a CABLE input: left off, the bias tee is on ANT only
    let cfg = hydra_cfg("port=cable1,bias=on", 15e6);
    let s = AirspySource::start(dev, Box::new(ChanStream(rx)), "HydraSDR".into(), cfg).unwrap();
    assert_eq!(s.sample_rate(), 10e6);
    assert!(s.describe().contains("CABLE1"), "{}", s.describe());
    let l = log_of(&log);
    assert_eq!(reqs(&l, req::SET_SAMPLERATE)[0].index, 1);
    assert_eq!(reqs(&l, hydra::SET_RF_PORT)[0].index, 1);
    assert!(reqs(&l, hydra::SET_RF_BIAS).is_empty());
    // the narrowest filter that passes 10 Msps, set once streaming
    let bw = reqs(&l, hydra::SET_BANDWIDTH);
    assert_eq!(bw.len(), 1);
    assert_eq!(bw[0].index, 2);
    let on = l
        .iter()
        .position(|r| r.request == req::RECEIVER_MODE && r.value == 1)
        .unwrap();
    assert!(
        l.iter()
            .position(|r| r.request == hydra::SET_BANDWIDTH)
            .unwrap()
            > on
    );
}

#[test]
fn firmware_with_no_raw_rate_is_an_error() {
    let dev = Box::new(FakeHydra {
        log: Log::default(),
        rates: vec![10_000_000],
        caps: Some(hydra::CAP_EXTENDED_SAMPLERATES),
        formats: vec![(16, 1)],
        bws: vec![],
    });
    let (_tx, rx) = mpsc::channel();
    let e = AirspySource::start(
        dev,
        Box::new(ChanStream(rx)),
        "HydraSDR".into(),
        hydra_cfg("", 2e6),
    )
    .err()
    .unwrap()
    .to_string();
    assert!(e.contains("HydraSDR library"), "{e}");
    assert!(!e.contains("Airspy"), "{e}");
}

#[test]
fn ids_and_arguments() {
    assert!(hydra::is_hydra_id(0x38af, 0x0001, ""));
    assert!(hydra::is_hydra_id(
        0x1d50,
        0x60a1,
        "HYDRASDR SN:00000000DEADBEEF"
    ));
    assert!(!hydra::is_hydra_id(
        0x1d50,
        0x60a1,
        "AIRSPY SN:0000000000001234"
    ));
    assert!(AirspyConfig::from_args(&Args::parse("port=4"), 1e6).is_err());
    assert_eq!(
        AirspyConfig::from_args(&Args::parse("port=CABLE2"), 1e6)
            .unwrap()
            .port,
        2
    );
}
