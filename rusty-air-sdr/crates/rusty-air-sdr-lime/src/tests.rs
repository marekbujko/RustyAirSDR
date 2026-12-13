// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tests of the parts that need no library or radio.

use super::*;
use board::*;
use std::ffi::c_char;

const MINI: &str = "LimeSDR Mini, media=USB 3.0, module=FT601, addr=24607:1027, serial=1D40CA8B2ED29A";
const MINI_USB2: &str = "LimeSDR Mini, media=USB 2.0, module=FT601, addr=24607:1027, serial=1D40CA8B2ED29B";
const MINI2: &str = "LimeSDR Mini v2.4, media=USB 3.0, module=FT601, addr=24607:1027, serial=1D59F3A3D2E4F1";
const USB: &str = "LimeSDR-USB, media=USB 3.0, module=FX3, addr=1d50:6108, serial=0009060B00471B22";

#[test]
fn boards_are_read_from_the_list_text() {
    let m = board(MINI);
    assert!(m.mini && !m.v2 && m.usb3);
    assert_eq!((m.model.as_str(), m.serial.as_str()), ("LimeSDR Mini", "1D40CA8B2ED29A"));
    assert!(!board(MINI_USB2).usb3);
    let m2 = board(MINI2);
    assert!(m2.mini && m2.v2);
    assert_eq!(m2.model, "LimeSDR Mini 2.0");
    assert!(board("LimeSDR-Mini_v2, media=USB 3.0, serial=1").v2);
    let u = board(USB);
    assert!(!u.mini && u.usb3);
    assert_eq!(u.model, "LimeSDR-USB");
    assert!(has_ext_ref(&u) && !has_ext_ref(&m));
    assert_eq!(field(USB, "SERIAL").as_deref(), Some("0009060B00471B22"));
    assert_eq!(field(USB, "nope"), None);
}

#[test]
fn rates_stay_within_the_board() {
    let m = board(MINI);
    assert_eq!(rate_for(&m, 2.4e6, (0.0, 0.0)), 2.4e6);
    assert_eq!(rate_for(&m, 61.44e6, (0.1e6, 61.44e6)), 30.72e6);
    assert_eq!(rate_for(&m, 240e3, (0.1e6, 61.44e6)), 1e6);
    assert_eq!(rate_for(&m, 0.0, (0.0, 0.0)), 10e6);
    let u = board(USB);
    assert_eq!(rate_for(&u, 240e3, (0.1e6, 61.44e6)), 240e3);
    assert_eq!(rate_for(&u, 80e6, (0.1e6, 61.44e6)), 61.44e6);
    assert_eq!(fifo_size(2.4e6), 1 << 20);
    assert_eq!(fifo_size(30.72e6), 4 << 20);
    assert_eq!(fifo_size(1e9), 8 << 20);
}

#[test]
fn inputs_follow_the_frequency() {
    let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mini = board(MINI);
    let ml = names(&["NONE", "LNAH", "LNAL_NC", "LNAW"]);
    assert_eq!(auto_antenna(&mini, 100e6, &ml), Some(3), "LNAL_NC never taken");
    assert_eq!(auto_antenna(&mini, 2.4e9, &ml), Some(1));
    let usb = board(USB);
    let ul = names(&["NONE", "LNAH", "LNAL", "LNAW"]);
    assert_eq!(auto_antenna(&usb, 100e6, &ul), Some(2));
    assert_eq!(auto_antenna(&usb, 1.6e9, &ul), Some(1));
    assert_eq!(auto_antenna(&usb, 100e6, &names(&["NONE"])), None);
}

#[test]
fn hf_goes_through_the_nco() {
    // the NCO reaches about twice the rate: 7.1 MHz needs 20 Msps to get to an LO at 30 MHz
    assert!(!hf_plan(7.1e6, 30e6, 2e6).nco);
    let p = hf_plan(7.1e6, 30e6, 20e6);
    assert!(p.nco && p.lo_hz == 30e6 && (p.nco_hz - 22.9e6).abs() < 1.0);
    let p = hf_plan(25e6, 30e6, 10e6);
    assert!(p.nco && p.lo_hz == 30e6 && (p.nco_hz - 5e6).abs() < 1.0);
    assert!(!hf_plan(100e6, 30e6, 10e6).nco);
    assert!(!hf_plan(7e6, 0.0, 10e6).nco);
}

#[test]
fn recalibration_rules() {
    assert!(!recal_needed(100e6, 0.0, 1.5e9, false));
    assert!(!recal_needed(105e6, 100e6, 1.5e9, false));
    assert!(recal_needed(120e6, 100e6, 1.5e9, false));
    assert!(recal_needed(1.6e9, 1.45e9, 1.5e9, false));
    assert!(!recal_needed(400e6, 100e6, 1.5e9, true));
    assert!(recal_needed(1.6e9, 100e6, 1.5e9, true));
    assert_eq!(ppm_corrected(100e6, 0.0), 100e6);
    assert!((ppm_corrected(100e6, 10.0) - 100e6 / 1.00001).abs() < 1e-3);
}

#[test]
fn gain_codes_match_the_chip() {
    assert_eq!(gain::overall(-3.0), 0);
    assert_eq!(gain::overall(80.0), 73);
    assert_eq!(gain::overall(40.4), 40);
    assert_eq!((gain::lna_code(30.0), gain::lna_code(29.5), gain::lna_code(23.0), gain::lna_code(0.0)), (15, 14, 8, 1));
    assert_eq!(gain::lna_db(gain::lna_code(17.0)), 15.0);
    assert_eq!((gain::tia_code(12.0), gain::tia_code(10.0), gain::tia_code(3.0)), (3, 2, 1));
    assert_eq!(gain::tia_db(2), 9.0);
    assert_eq!((gain::pga_code(-12.0), gain::pga_code(0.0), gain::pga_code(19.0), gain::pga_code(40.0)), (0, 12, 31, 31));
    assert_eq!(gain::pga_db(12), 0.0);
    // LimeSuite's own numbers at the ends and at the default code 11
    assert_eq!(gain::pga_compensation(0), (31, 3));
    assert_eq!(gain::pga_compensation(11), (23, 2));
    assert_eq!(gain::pga_compensation(31).1, 0);
}

#[test]
fn antenna_names_of_both_libraries() {
    let mut old = vec![0 as c_char; ffi::MAX_NAMES * ffi::NAME_LEN_MAX];
    let mut ng = old.clone();
    for (i, n) in ["NONE", "LNAH", "LNAL", "LNAW"].iter().enumerate() {
        for (k, b) in n.bytes().enumerate() {
            old[i * 16 + k] = b as c_char;
            ng[i * 64 + k] = b as c_char;
        }
    }
    assert_eq!(api::names(&old, 4, false), ["NONE", "LNAH", "LNAL", "LNAW"]);
    assert_eq!(api::names(&ng, 4, true), ["NONE", "LNAH", "LNAL", "LNAW"]);
    // an LimeSuiteNG list from a library under another name is still read right
    assert_eq!(api::names(&ng, 4, false), ["NONE", "LNAH", "LNAL", "LNAW"]);
}

#[test]
fn radio_list_entries() {
    let v = radios(&[(false, MINI.into()), (true, MINI2.into()), (false, USB.into())]);
    let names: Vec<&str> = v.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names[0], "LimeSDR Mini");
    assert_eq!(names[1], "LimeSDR Mini LNAW");
    assert_eq!(names[3], "LimeSDR Mini 2.0");
    assert_eq!(v[3].args, "serial=1D59F3A3D2E4F1,lib=limesuiteng");
    assert_eq!(v[5].args, "serial=1D59F3A3D2E4F1,lib=limesuiteng,port=LNAH");
    assert_eq!(names[6], "LimeSDR-USB");
    assert_eq!(v.len(), 3 + 3 + 4);
    // two of one model: the serial's end tells them apart
    let two = radios(&[(false, MINI.into()), (false, MINI_USB2.into())]);
    assert_eq!(two[0].name, "LimeSDR Mini D29A");
    assert_eq!(two[3].name, "LimeSDR Mini D29B");
}

/// With LimeSuite installed (`cargo test -p rusty-air-sdr-lime -- --ignored`):
/// the library loads, every symbol is found, and a missing radio is a clear
/// error. With a LimeSDR plugged in it is listed and opened, and samples come.
#[test]
#[ignore]
fn real_library() {
    let apis = api::apis();
    assert!(!apis.is_empty(), "no LimeSuite library found");
    for a in apis {
        println!("{} (ng {}): {:?}", a.path, a.ng, a.devices());
        assert!(a.read_param.is_some() && a.write_param.is_some() && a.get_lo_range.is_some());
    }
    let radios = list();
    println!("{radios:?}");
    match LimeSource::open(&Options { calibrate: true, ..Default::default() }, 2.4e6) {
        Err(e) => {
            println!("{e}");
            assert!(radios.is_empty() && e.to_string().contains("no LimeSDR found"), "{e}");
        }
        Ok(mut s) => {
            use rusty_air_sdr_core::Source;
            println!("{} {:?} {:?}", s.describe(), s.gain_stages(), s.notes());
            std::thread::sleep(std::time::Duration::from_millis(500));
            let mut buf = vec![rusty_air_sdr_core::Complex32::default(); 1 << 16];
            assert!(s.read(&mut buf).expect("samples") > 0);
        }
    }
}

#[test]
fn no_library_is_a_clear_error() {
    // SAFETY of the test: only this process's environment
    unsafe { std::env::set_var("RUSTYAIRSDR_NO_LIMESUITE", "1") };
    assert!(list().is_empty());
    assert!(problem().is_some());
    let e = LimeSource::open(&Options::default(), 2.4e6).err().expect("must fail");
    let t = e.to_string();
    assert!(t.contains("LimeSuite") && t.contains("limesuiteng"), "{t}");
}
