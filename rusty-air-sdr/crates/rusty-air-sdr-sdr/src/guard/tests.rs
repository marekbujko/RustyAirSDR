// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;
use rusty_air_sdr_core::Error;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

/// Counts all that reaches the device.
struct Counter(Arc<Mutex<usize>>);

impl Control for Counter {
    fn vendor_in(
        &mut self,
        _: u8,
        _: u16,
        _: u16,
        len: usize,
    ) -> std::result::Result<Vec<u8>, String> {
        *self.0.lock().unwrap() += 1;
        Ok(vec![1; len])
    }
    fn vendor_out(&mut self, _: u8, _: u16, _: u16, _: &[u8]) -> std::result::Result<(), String> {
        *self.0.lock().unwrap() += 1;
        Ok(())
    }
}

impl Port for Counter {
    fn select_alt(&mut self, _: u8) -> Result<()> {
        Ok(())
    }
    fn clear_rx_halt(&mut self) -> Result<()> {
        Ok(())
    }
    fn rx_stream(&mut self, _: usize, _: usize) -> Result<Box<dyn ByteStream>> {
        Err(Error::Unsupported("no stream".into()))
    }
}

fn guarded(rules: &'static Rules) -> (Guarded, Arc<Mutex<usize>>) {
    let n = Arc::new(Mutex::new(0));
    (Guarded::new(Box::new(Counter(n.clone())), rules), n)
}

/// Request and direction of each line of a list, which has none twice.
pub(crate) fn listed(rules: &Rules) -> BTreeSet<(u8, Dir)> {
    let s: BTreeSet<_> = rules.allow.iter().map(|a| (a.request, a.dir)).collect();
    assert_eq!(s.len(), rules.allow.len(), "{}: listed twice", rules.radio);
    s
}

/// The requests that change a radio for good, or that a receiver never needs,
/// by the numbers of the makers' headers (airspy_commands.h,
/// hydrasdr_commands.h, airspyhf_commands.h).
#[test]
fn dangerous_requests_never_reach_the_radio() {
    let airspy: &[(u8, &str)] = &[
        (0, "reset (AIRSPY_INVALID)"),
        (2, "SI5351C_WRITE"),
        (4, "R820T_WRITE"),
        (6, "SPIFLASH_ERASE"),
        (7, "SPIFLASH_WRITE"),
        (20, "SET_RF_BIAS_CMD (antenna power goes by its GPIO)"),
        (23, "GPIODIR_WRITE"),
        (27, "SPIFLASH_ERASE_SECTOR"),
    ];
    let hydra: &[(u8, &str)] = &[
        (0, "RESET"),
        (2, "CLOCKGEN_WRITE"),
        (4, "RF_FRONTEND_WRITE"),
        (6, "SPIFLASH_ERASE"),
        (7, "SPIFLASH_WRITE"),
        (21, "GPIO_WRITE"),
        (23, "GPIODIR_WRITE"),
        (27, "SPIFLASH_ERASE_SECTOR"),
    ];
    let hf: &[(u8, &str)] = &[(0, "INVALID"), (6, "CONFIG_WRITE"), (8, "SET_USER_OUTPUT")];
    for (rules, bad) in [(&AIRSPY, airspy), (&HYDRASDR, hydra), (&AIRSPYHF, hf)] {
        let (mut g, sent) = guarded(rules);
        for &(r, name) in bad {
            for value in [0, 1, 2, 13, 0x100, u16::MAX] {
                for index in [0, 1, 0x2d, 0x100, u16::MAX] {
                    let i = g.vendor_in(r, value, index, 4).unwrap_err();
                    let o = g.vendor_out(r, value, index, &[0; 4]).unwrap_err();
                    assert!(
                        i.contains("was not sent") && o.contains(rules.radio),
                        "{name}"
                    );
                }
            }
        }
        assert_eq!(*sent.lock().unwrap(), 0, "{}", rules.radio);
    }
}

#[test]
fn a_request_goes_only_in_its_own_direction_and_range() {
    for rules in [&AIRSPY, &HYDRASDR, &AIRSPYHF] {
        let known = listed(rules);
        let (mut g, sent) = guarded(rules);
        let mut want = 0;
        for r in 0..=u8::MAX {
            let of = |d| rules.allow.iter().find(|a| (a.request, a.dir) == (r, d));
            let start =
                |a: Option<&Allow>| a.map_or((0, 0), |a| (*a.value.start(), *a.index.start()));
            let (v, i) = start(of(In));
            assert_eq!(g.vendor_in(r, v, i, 1).is_ok(), known.contains(&(r, In)));
            let (v, i) = start(of(Out));
            // the flash of this one was never read
            let flash = of(Out).is_some_and(|a| a.from_flash);
            assert_eq!(
                g.vendor_out(r, v, i, &[]).is_ok(),
                known.contains(&(r, Out)) && !flash
            );
            let out = of(Out).is_some_and(|a| !a.from_flash);
            want += usize::from(of(In).is_some()) + usize::from(out);
        }
        let flash = rules.allow.iter().filter(|a| a.from_flash).count();
        assert_eq!(*sent.lock().unwrap(), want);
        assert_eq!(known.len(), want + flash);
    }
}

#[test]
fn antenna_power_is_the_only_output_pin() {
    use crate::airspy::{BIAS_GPIO, hydra, req};
    let (mut g, sent) = guarded(&AIRSPY);
    for pin in 0..=u16::MAX {
        assert_eq!(
            g.vendor_out(req::GPIO_WRITE, 0, pin, &[]).is_ok(),
            pin == BIAS_GPIO
        );
    }
    assert!(g.vendor_out(req::GPIO_WRITE, 1, BIAS_GPIO, &[]).is_ok());
    assert!(g.vendor_out(req::GPIO_WRITE, 2, BIAS_GPIO, &[]).is_err());
    assert_eq!(*sent.lock().unwrap(), 2);
    let (mut g, sent) = guarded(&HYDRASDR);
    for (v, i) in [(1, 0), (0, 2), (1, 1), (0, BIAS_GPIO)] {
        assert!(g.vendor_out(hydra::SET_RF_BIAS, v, i, &[]).is_err());
    }
    assert!(g.vendor_out(hydra::SET_RF_BIAS, 0, 1, &[]).is_ok());
    assert_eq!(*sent.lock().unwrap(), 1);
}

/// A radio whose flash holds what the test puts there.
struct Flash(Arc<Mutex<Vec<u8>>>);

impl Control for Flash {
    fn vendor_in(
        &mut self,
        _: u8,
        _: u16,
        _: u16,
        _: usize,
    ) -> std::result::Result<Vec<u8>, String> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn vendor_out(&mut self, _: u8, _: u16, _: u16, _: &[u8]) -> std::result::Result<(), String> {
        Ok(())
    }
}

impl Port for Flash {
    fn select_alt(&mut self, _: u8) -> Result<()> {
        Ok(())
    }
    fn clear_rx_halt(&mut self) -> Result<()> {
        Ok(())
    }
    fn rx_stream(&mut self, _: usize, _: usize) -> Result<Box<dyn ByteStream>> {
        Err(Error::Unsupported("no stream".into()))
    }
}

#[test]
fn the_calibration_is_only_that_of_the_flash() {
    use crate::airspyhf::{CALIBRATION_MAGIC, req};
    let flash = |magic: u32, vctcxo: u32, frontend: u32| {
        let mut v = [magic, 0, vctcxo, frontend].map(u32::to_le_bytes).concat();
        v.resize(256, 0xff);
        v
    };
    let held = Arc::new(Mutex::new(flash(CALIBRATION_MAGIC, 0x8123, 0x0002_0005)));
    let mut g = Guarded::new(Box::new(Flash(held.clone())), &AIRSPYHF);
    let (cal, front) = (req::SET_VCTCXO_CALIBRATION, req::SET_FRONTEND_OPTIONS);
    let mut ok = |read: bool, r, v, i| {
        if read {
            g.vendor_in(req::CONFIG_READ, 0, 0, 256).unwrap();
        }
        g.vendor_out(r, v, i, &[]).is_ok()
    };
    // not before it is read
    assert!(!ok(false, cal, 0x8123, 0) && !ok(false, front, 5, 2));
    assert!(ok(true, cal, 0x8123, 0) && ok(false, front, 5, 2));
    for (r, v, i) in [
        (cal, 0x8124, 0),
        (cal, 0, 0),
        (cal, 0x8123, 1),
        (cal, 5, 2),
        (front, 5, 0),
        (front, 4, 2),
        (front, 0x8123, 0),
    ] {
        assert!(!ok(false, r, v, i), "{r} {v:#x} {i}");
    }
    // the last read counts
    *held.lock().unwrap() = flash(CALIBRATION_MAGIC, 7, 0);
    assert!(ok(true, cal, 7, 0) && !ok(false, cal, 0x8123, 0) && !ok(false, front, 5, 2));
    // a flash without a calibration, or a short answer: none
    for bad in [
        flash(1, 7, 0),
        flash(CALIBRATION_MAGIC, 7, 0)[..16].to_vec(),
    ] {
        *held.lock().unwrap() = bad;
        assert!(!ok(true, cal, 7, 0) && !ok(false, front, 0, 0));
    }
}
