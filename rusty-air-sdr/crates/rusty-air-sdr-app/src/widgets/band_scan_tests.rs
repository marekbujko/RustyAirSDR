// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tests of the band scan logic with made-up receiver statuses and decodes.

use super::*;
use rusty_air_sdr_core::ModeId;

#[test]
fn dab_and_dvb_have_their_bands_from_the_band_plans() {
    let dab = bands_for("dab", "");
    let b3 = dab
        .iter()
        .find(|b| b.name.contains("Band III"))
        .expect("DAB Band III");
    assert_eq!(b3.channels.len(), 41);
    assert_eq!(b3.channels[0], ("5A".to_owned(), 174_928_000.0));
    assert!(
        b3.channels
            .iter()
            .any(|c| c == &("12C".to_owned(), 227_360_000.0))
    );

    let dvb = bands_for("dvb", "");
    assert!(
        dvb.iter()
            .any(|b| b.width_hz == 8e6 && b.channels.first().map(|c| c.1) == Some(474e6)),
        "UHF 21-"
    );
    assert!(
        dvb.iter()
            .any(|b| b.width_hz == 7e6 && b.name.contains("VHF")),
        "VHF band III"
    );
    // one band, many plans: listed once
    let uhf48 = dvb
        .iter()
        .filter(|b| b.width_hz == 8e6 && b.channels.len() == 28)
        .count();
    assert_eq!(uhf48, 1);
    // the band of the user's country comes first (Australia: 7 MHz UHF)
    assert_eq!(bands_for("dvb", "au")[0].width_hz, 7e6);
    // no country: the UHF band up to channel 69
    assert_eq!(
        bands_for("dvb", "")[0]
            .channels
            .last()
            .map(|c| c.0.as_str()),
        Some("69")
    );
    assert_eq!(bands_for("dvb", "de")[0].channels.len(), 28);
    assert!(
        bands_for("nfm", "").is_empty() && !supports("nfm") && supports("dab") && supports("dvb")
    );
    assert!(
        b3.title().contains("41 channels (5A-13F)"),
        "{}",
        b3.title()
    );
}

struct Sim {
    scan: BandScan,
    now: f64,
    center: f64,
    tunes: Vec<f64>,
    done: Option<f64>,
}

impl Sim {
    fn new(mode: &str) -> Sim {
        let mut scan = BandScan::default();
        scan.bands(mode);
        scan.band = scan
            .bands
            .iter()
            .position(|b| b.name.contains("Band III") || b.name.contains("VHF"))
            .unwrap();
        let mut s = Sim {
            scan,
            now: 0.0,
            center: 100e6,
            tunes: Vec::new(),
            done: None,
        };
        let a = s.scan.start(mode, 100e6, 0.0);
        s.apply(a);
        s
    }

    fn apply(&mut self, a: Option<Action>) {
        match a {
            Some(Action::Tune(hz)) => {
                self.tunes.push(hz);
                self.center = hz;
            }
            Some(Action::Done(hz)) => {
                self.done = Some(hz);
                self.center = hz;
            }
            None => {}
        }
    }

    /// Run the scan in 50 ms frames; `on_air(center, t_on_channel)` is what the receiver says.
    fn run(&mut self, mode: &str, on_air: impl Fn(f64, f64) -> (RxStatus, Vec<Decode>)) {
        let mut since = 0.0;
        let mut last = self.center;
        while self.done.is_none() && self.now < 3600.0 {
            self.now += 0.05;
            if self.center != last {
                (since, last) = (0.0, self.center);
            }
            since += 0.05;
            let (status, decodes) = on_air(self.center, since);
            let inp = Input {
                mode,
                running: true,
                center: self.center,
                status: &status,
                decodes: &decodes,
                now: self.now,
            };
            let a = self.scan.step(&inp);
            self.apply(a);
        }
    }
}

fn dec(mode: &str, text: &str, fields: &[(&str, &str)]) -> Decode {
    let mut d = Decode::new(ModeId(Box::leak(mode.to_owned().into_boxed_str())), text);
    for (k, v) in fields {
        d = d.field(*k, *v);
    }
    d
}

fn searching() -> RxStatus {
    RxStatus {
        text: "searching".into(),
        ..Default::default()
    }
}

#[test]
fn a_dab_scan_lists_the_ensembles_with_their_services() {
    let mut sim = Sim::new("dab");
    let on = |c: f64| (c - 227.36e6).abs() < 1.0 || (c - 202.928e6).abs() < 1.0;
    sim.run("dab", |c, t| {
        if !on(c) {
            return (searching(), Vec::new());
        }
        let st = RxStatus {
            locked: true,
            snr_db: Some(14.0),
            text: "sync, +120 Hz".into(),
            ..Default::default()
        };
        let name = if c > 220e6 {
            "BBC National DAB"
        } else {
            "D1 National"
        };
        // the decodes come once, a while after the radio is on the channel (as the receiver announces them)
        let d = match (t * 20.0).round() as i32 {
            20 => vec![dec("dab", &format!("Ensemble {name}"), &[("EId", "CE15")])],
            40 => vec![dec(
                "dab",
                "Service Radio 4",
                &[("SId", "C224"), ("type", "DAB+"), ("bit rate", "80 kbit/s")],
            )],
            60 => vec![
                dec(
                    "dab",
                    "Service Radio X",
                    &[("SId", "C225"), ("type", "DAB")],
                ),
                dec("nfm", "Service Not mine", &[]),
            ],
            _ => Vec::new(),
        };
        (st, d)
    });
    let f = &sim.scan.found;
    assert_eq!(f.len(), 2, "{f:?}");
    assert_eq!(
        (f[0].label.as_str(), f[0].name.as_str()),
        ("9A", "D1 National")
    );
    assert_eq!((f[1].label.as_str(), f[1].hz), ("12C", 227.36e6));
    assert_eq!(f[1].services.len(), 2);
    assert_eq!(
        f[1].services[0],
        Service {
            name: "Radio 4".into(),
            id: "C224".into(),
            info: "DAB+, 80 kbit/s".into()
        }
    );
    assert_eq!(f[1].snr_db, Some(14.0));
    assert_eq!(sim.tunes.len(), 41, "every channel once");
    assert_eq!(
        sim.done,
        Some(202.928e6),
        "the radio goes to the first multiplex found"
    );
    assert!(sim.scan.note.contains("2 multiplexes"), "{}", sim.scan.note);
    // 39 empty channels at about 2.9 s, 2 with names that end once the names stop coming (well under the 12 s cap)
    assert!(sim.now < 39.0 * 3.2 + 2.0 * 7.0, "took {} s", sim.now);
}

#[test]
fn a_dvb_signal_without_a_name_is_listed_from_its_status() {
    let mut sim = Sim::new("dvb");
    sim.run("dvb", |c, _| {
        if (c - 191.5e6).abs() > 1.0 {
            return (
                RxStatus {
                    text: "searching for DVB-T2 / DVB-T".into(),
                    ..Default::default()
                },
                Vec::new(),
            );
        }
        let st = RxStatus {
            snr_db: Some(6.0),
            text: "DVB-T2 32K | 44 matching P1s".into(),
            ..Default::default()
        };
        (st, Vec::new())
    });
    let f = &sim.scan.found;
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(
        (f[0].label.as_str(), f[0].name.as_str(), f[0].snr_db),
        ("7", "", Some(6.0))
    );
    assert!(f[0].status.contains("P1s"));
}

#[test]
fn nothing_found_goes_back_and_a_mode_change_stops() {
    let mut sim = Sim::new("dab");
    sim.run("dab", |_, _| (searching(), Vec::new()));
    assert!(sim.scan.found.is_empty() && !sim.scan.running());
    assert_eq!(sim.done, Some(100e6), "back where the radio was");
    assert!(sim.scan.note.contains("nothing found"));

    let mut sim = Sim::new("dab");
    let st = searching();
    let inp = Input {
        mode: "dvb",
        running: true,
        center: sim.center,
        status: &st,
        decodes: &[],
        now: 1.0,
    };
    assert_eq!(sim.scan.step(&inp), Some(Action::Done(100e6)));
    assert!(!sim.scan.running() && sim.scan.note.contains("mode changed"));
    // a radio that never gets to the channel: skipped after a while, not stuck
    let mut sim = Sim::new("dab");
    let inp = Input {
        mode: "dab",
        running: true,
        center: 1e6,
        status: &st,
        decodes: &[],
        now: 5.0,
    };
    assert_eq!(sim.scan.step(&inp), Some(Action::Tune(176.64e6)));
}

#[test]
fn the_same_ensemble_on_two_neighbouring_channels_is_listed_once() {
    let mut scan = BandScan::default();
    let f = |label: &str, hz: f64, snr: f32| Found {
        label: label.into(),
        hz,
        name: "Ens".into(),
        snr_db: Some(snr),
        ..Default::default()
    };
    scan.keep(f("10A", 209.936e6, 5.0));
    scan.keep(f("10N", 210.096e6, 12.0));
    scan.keep(f("11A", 216.928e6, 9.0));
    assert_eq!(scan.found.len(), 2);
    assert_eq!(scan.found[0].label, "10N");
}
