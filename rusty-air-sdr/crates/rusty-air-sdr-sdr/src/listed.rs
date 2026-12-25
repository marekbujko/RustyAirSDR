// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Which radio of a list a driver opens for an argument text.

use crate::DeviceInfo;
use crate::args::Args;
use crate::usb::serial_matches;

/// The options that name one radio. A listed radio without one that is given is another radio.
const NAMING: [&str; 7] = ["serial", "host", "uri", "addr", "resource", "driver", "remote"];

/// The radio of `list` that `driver` opens with `args`: the one they name (the end of its serial number is enough), and
/// without a name the one at `index=`, else the first, as the drivers do. Other options do not matter.
pub fn chosen<'a>(list: &'a [DeviceInfo], driver: &str, args: &str) -> Option<&'a DeviceInfo> {
    let want = Args::parse(args);
    // how many options the radio has in common with `args`; None when one differs
    let common = |d: &DeviceInfo| {
        let has = Args::parse(&d.args);
        if NAMING.iter().any(|k| want.get(k).is_some() && has.get(k).is_none()) {
            return None;
        }
        let mut n = 0;
        for (k, v) in has.pairs() {
            match want.get(k) {
                None => {}
                Some(w) if v.eq_ignore_ascii_case(w) || (k == "serial" && serial_matches(v, w)) => n += 1,
                Some(_) => return None,
            }
        }
        // SoapySDR without arguments opens what its modules find first, which this list does not know
        (n > 0 || driver != "soapy").then_some(n)
    };
    let fits: Vec<_> = list.iter().filter(|d| d.driver == driver).filter_map(|d| Some((d, common(d)?))).collect();
    let most = fits.iter().map(|f| f.1).max()?;
    let numbered = fits.iter().any(|f| Args::parse(&f.0.args).get("index").is_some());
    let index = if numbered || want.get("serial").is_some() { 0 } else { want.num_or("index", 0.0).ok()?.max(0.0) as usize };
    fits.iter().filter(|f| f.1 == most).nth(index).map(|f| f.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(list: &[(&str, &str, &str)], driver: &str, args: &str) -> Option<String> {
        let list: Vec<_> = list.iter().map(|(d, a, n)| DeviceInfo { driver: (*d).into(), args: (*a).into(), name: (*n).into() }).collect();
        chosen(&list, driver, args).map(|d| d.name.clone())
    }

    #[test]
    fn a_radio_without_a_serial_is_the_one_that_the_driver_opens() {
        let l = [("hackrf", "serial=11aa", "H"), ("airspyhf", "serial=AB01", "A"), ("airspyhf", "serial=AB02", "B")];
        let of = |args| name(&l, "airspyhf", args);
        assert_eq!(of("").as_deref(), Some("A"));
        assert_eq!(of("use=vendor,bias=off").as_deref(), Some("A"));
        assert_eq!(of("index=1").as_deref(), Some("B"));
        assert_eq!(of("index=2"), None);
        // the end of the serial, in any case
        assert_eq!(of("serial=ab02").as_deref(), Some("B"));
        assert_eq!(of("agc=off, serial=02").as_deref(), Some("B"));
        assert_eq!(of("serial=ffff"), None);
        assert_eq!(name(&l, "airspy", ""), None);
    }

    #[test]
    fn a_radio_listed_for_each_input_is_the_one_with_the_input() {
        let l = [("limesdr", "serial=1", "L"), ("limesdr", "serial=1,port=LNAL", "L LNAL"), ("limesdr", "serial=1,port=LNAH", "L LNAH")];
        assert_eq!(name(&l, "limesdr", "").as_deref(), Some("L"));
        assert_eq!(name(&l, "limesdr", "serial=1,port=LNAH").as_deref(), Some("L LNAH"));
        assert_eq!(name(&l, "limesdr", "port=LNAH").as_deref(), Some("L LNAH"));
        let l = [("bladerf", "serial=1,port=0", "RX1"), ("bladerf", "serial=1,port=1", "RX2")];
        assert_eq!(name(&l, "bladerf", "gain=20").as_deref(), Some("RX1"));
        assert_eq!(name(&l, "bladerf", "port=1").as_deref(), Some("RX2"));
        let l = [("perseus", "index=0", "P1"), ("perseus", "index=1", "P2")];
        assert_eq!(name(&l, "perseus", "").as_deref(), Some("P1"));
        assert_eq!(name(&l, "perseus", "index=1").as_deref(), Some("P2"));
    }

    #[test]
    fn a_radio_named_by_its_address_is_not_one_on_usb() {
        let l = [("pluto", "serial=1", "P"), ("usrp", "type=b200,serial=2", "U"), ("soapy", "driver=lime,serial=3", "S")];
        assert_eq!(name(&l, "pluto", "host=10.0.0.5"), None);
        assert_eq!(name(&l, "usrp", "addr=192.168.10.2"), None);
        assert_eq!(name(&l, "usrp", "").as_deref(), Some("U"));
        assert_eq!(name(&l, "soapy", "driver=remote,remote=host"), None);
        assert_eq!(name(&l, "soapy", "driver=lime").as_deref(), Some("S"));
        assert_eq!(name(&l, "soapy", ""), None);
    }
}
