// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;

fn r(minimum: f64, maximum: f64, step: f64) -> Range {
    Range {
        minimum,
        maximum,
        step,
    }
}

fn el(name: &str, lo: f64, hi: f64, step: f64) -> Element {
    Element {
        name: name.into(),
        range: r(lo, hi, step),
    }
}

#[test]
fn rate_exact_above_or_fastest() {
    let airspy = [r(2.5e6, 2.5e6, 0.0), r(10e6, 10e6, 0.0)];
    assert_eq!(choose_rate(&airspy, 2.5e6), 2.5e6);
    // a slower rate would cut the channel
    assert_eq!(choose_rate(&airspy, 4e6), 10e6);
    assert_eq!(choose_rate(&airspy, 20e6), 10e6);
    let lime = [r(100e3, 61.44e6, 0.0)];
    assert_eq!(choose_rate(&lime, 2.4e6), 2.4e6);
    let stepped = [r(1e6, 10e6, 1e6)];
    assert_eq!(choose_rate(&stepped, 2.4e6), 3e6);
    assert_eq!(choose_rate(&[], 2.4e6), 2.4e6);
}

#[test]
fn bandwidth_nearest() {
    assert_eq!(choose_bandwidth(&[r(1.5e6, 28e6, 0.0)], 2.4e6), Some(2.4e6));
    assert_eq!(
        choose_bandwidth(&[r(5e6, 5e6, 0.0), r(1e6, 1e6, 0.0)], 2.4e6),
        Some(1e6)
    );
    assert_eq!(choose_bandwidth(&[], 2.4e6), None);
}

#[test]
fn amp_elements_are_never_driven() {
    assert!(is_amp("AMP") && is_amp("amp") && is_amp("PREAMP") && is_amp("RF_AMP"));
    assert!(!is_amp("LNA") && !is_amp("VGA") && !is_amp("IAMP") && !is_amp("TIA"));
    let hackrf = [
        el("AMP", 0.0, 14.0, 14.0),
        el("LNA", 0.0, 40.0, 8.0),
        el("VGA", 0.0, 62.0, 2.0),
    ];
    assert_eq!(overall_span(&hackrf), 102.0);
    for db in [0.0, 30.0, 102.0, 500.0] {
        let s = split(&hackrf, db);
        assert!(s.iter().all(|(n, _)| n != "AMP"), "{s:?}");
    }
    assert_eq!(
        split(&hackrf, 102.0),
        vec![("LNA".into(), 40.0), ("VGA".into(), 62.0)]
    );
    assert_eq!(
        split(&hackrf, 0.0),
        vec![("LNA".into(), 0.0), ("VGA".into(), 0.0)]
    );
}

#[test]
fn reductions_turned_around() {
    let rsp = [el("IFGR", 20.0, 59.0, 1.0), el("RFGR", 0.0, 9.0, 1.0)];
    assert!(is_reduction("IFGR") && !is_reduction("GR"));
    let top = split(&rsp, overall_span(&rsp));
    assert_eq!(top, vec![("IFGR".into(), 20.0), ("RFGR".into(), 0.0)]);
    let low = split(&rsp, 0.0);
    assert_eq!(low, vec![("IFGR".into(), 59.0), ("RFGR".into(), 9.0)]);
}

#[test]
fn modules_left_out() {
    let p = "/usr/lib/x86_64-linux-gnu/SoapySDR/modules0.8/libsdrPlaySupport.so";
    assert!(module_unwanted(p, false).is_some());
    assert!(module_unwanted(p, true).is_none());
    assert!(module_unwanted("C:\\x\\miriSupport.dll", true).is_some());
    assert!(module_unwanted("/m/libLMS7Support.so", false).is_none());
}

#[test]
fn args_split_and_found() {
    let (dev, own) =
        split_args("driver=lime, serial=00090726074F2A1C ,rate=2e6;Antenna=LNAW,remote:driver=x");
    assert_eq!(dev, "driver=lime,serial=00090726074F2A1C,remote:driver=x");
    assert_eq!(
        own,
        vec![
            ("rate".into(), "2e6".into()),
            ("antenna".into(), "LNAW".into())
        ]
    );
    let found: Vec<(String, String)> = [
        ("driver", "lime"),
        ("label", "LimeSDR Mini [USB 3.0] 1D3AC"),
        ("serial", "1D3AC"),
        ("odd", "a,b"),
    ]
    .iter()
    .map(|(k, v)| ((*k).into(), (*v).into()))
    .collect();
    assert_eq!(args_of(&found), "driver=lime,serial=1D3AC");
    assert_eq!(name_of(&found), "LimeSDR Mini [USB 3.0] 1D3AC (SoapySDR)");
    let hackrf: Vec<(String, String)> = vec![
        ("driver".into(), "hackrf".into()),
        ("serial".into(), "925f".into()),
    ];
    assert_eq!(name_of(&hackrf), "hackrf 925f via SoapySDR");
}

#[test]
fn names_made_unique() {
    let mut v = vec!["A".to_owned(), "B".into(), "A".into(), "A".into()];
    unique_names(&mut v);
    assert_eq!(v, ["A", "B", "A (2)", "A (3)"]);
}

#[test]
fn busy_errors_explained() {
    assert!(busy_hint("LIBUSB_ERROR_BUSY").is_some());
    assert!(busy_hint("no such device").is_none());
}
