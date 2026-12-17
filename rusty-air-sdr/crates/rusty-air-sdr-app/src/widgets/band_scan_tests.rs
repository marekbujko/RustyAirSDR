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
    offset: f64,
    tunes: Vec<f64>,
    done: Option<f64>,
}

const RADIO: &str = "RtlUsb|0";

/// The input of one frame: the radio where the scan asked it to be.
fn input<'a>(
    mode: &'a str,
    center: f64,
    st: &'a RxStatus,
    decodes: &'a [Decode],
    now: f64,
) -> Input<'a> {
    Input {
        mode,
        source: RADIO,
        running: true,
        center,
        offset: 0.0,
        want_center: center,
        want_offset: 0.0,
        status: st,
        decodes,
        now,
    }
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
            offset: 25e3,
            tunes: Vec::new(),
            done: None,
        };
        let a = s.scan.start(mode, RADIO, (100e6, 25e3), 0.0);
        s.apply(a);
        s
    }

    fn apply(&mut self, a: Option<Action>) {
        match a {
            Some(Action::Tune(hz)) => {
                self.tunes.push(hz);
                (self.center, self.offset) = (hz, 0.0);
            }
            Some(Action::Done(hz)) => {
                self.done = Some(hz);
                (self.center, self.offset) = (hz, 0.0);
            }
            Some(Action::Restore { center, offset }) => {
                self.done = Some(center);
                (self.center, self.offset) = (center, offset);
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
            let inp = input(mode, self.center, &status, &decodes, self.now);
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
    assert_eq!(
        (sim.center, sim.offset),
        (100e6, 25e3),
        "back where the radio was, offset too"
    );
    assert!(sim.scan.note.contains("nothing found"));

    // another mode: the scan ends and leaves the tuning to the mode pick
    let mut sim = Sim::new("dab");
    let st = searching();
    let inp = input("dvb", sim.center, &st, &[], 1.0);
    assert_eq!(sim.scan.step(&inp), None);
    assert!(!sim.scan.running() && sim.scan.note.contains("mode changed"));
    // another radio: the same
    let mut sim = Sim::new("dab");
    let inp = Input {
        source: "RtlTcp|1",
        ..input("dab", sim.center, &st, &[], 1.0)
    };
    assert_eq!(sim.scan.step(&inp), None);
    assert!(!sim.scan.running() && sim.scan.note.contains("another radio"));
    // the user's Stop: back to the centre and the offset of before, also after a multiplex was found
    let mut sim = Sim::new("dab");
    sim.scan.found.push(Found {
        hz: 174.928e6,
        name: "Ens".into(),
        ..Default::default()
    });
    assert_eq!(
        sim.scan.stop("Stopped."),
        Some(Action::Restore {
            center: 100e6,
            offset: 25e3
        })
    );
    // a radio that never gets to the channel: skipped after a while, not stuck
    let mut sim = Sim::new("dab");
    let inp = Input {
        center: 1e6,
        ..input("dab", 174.928e6, &st, &[], 5.0)
    };
    assert_eq!(sim.scan.step(&inp), Some(Action::Tune(176.64e6)));
}

#[test]
fn tuning_away_during_a_visit_stops_the_scan_without_a_retune() {
    let st = RxStatus {
        locked: true,
        snr_db: Some(12.0),
        ..Default::default()
    };
    let ens = [dec("dab", "Ensemble First", &[])];
    // on 5A for a second, an ensemble heard; then the user tunes to 100.7 MHz (centre) or 300 kHz beside (offset)
    for (want_c, want_o) in [(100.7e6, 0.0), (174.928e6, 300e3)] {
        let mut sim = Sim::new("dab");
        let mut t = 0.0;
        while t < 1.0 {
            t += 0.05;
            let d: &[Decode] = if t > 0.5 { &ens } else { &[] };
            assert_eq!(sim.scan.step(&input("dab", 174.928e6, &st, d, t)), None);
        }
        let next = [dec("dab", "Ensemble Second", &[])];
        let inp = Input {
            want_center: want_c,
            want_offset: want_o,
            ..input("dab", 174.928e6, &st, &next, 1.05)
        };
        assert_eq!(sim.scan.step(&inp), None, "no retune over the user's");
        assert!(!sim.scan.running(), "{}", sim.scan.note);
        assert!(sim.scan.note.contains("tuned away"));
        assert!(
            sim.scan.found.iter().all(|f| f.name != "Second"),
            "the next station's name is not put on 5A"
        );
    }
    // the engine on another frequency than the scan's channel after the visit started: the same
    let mut sim = Sim::new("dab");
    sim.scan.step(&input("dab", 174.928e6, &st, &[], 0.05));
    sim.scan.step(&input("dab", 174.928e6, &st, &[], 0.5));
    let inp = Input {
        offset: 200e3,
        ..input("dab", 174.928e6, &st, &[], 0.6)
    };
    assert_eq!(sim.scan.step(&inp), None);
    assert!(!sim.scan.running());
}

#[test]
fn a_name_in_the_first_moments_on_a_channel_is_kept() {
    // DAB announces the ensemble and services once: here all in the second frame on the channel, before the settle
    // time; the frame that showed the radio on the channel has a name of the channel before, which is not counted
    let mut sim = Sim::new("dab");
    sim.run("dab", |c, t| {
        if (c - 174.928e6).abs() > 1.0 {
            return (searching(), Vec::new());
        }
        let st = RxStatus {
            locked: true,
            snr_db: Some(9.0),
            ..Default::default()
        };
        let d = match (t * 20.0).round() as i32 {
            1 => vec![dec("dab", "Ensemble Of before", &[])],
            2 => vec![
                dec("dab", "Ensemble Early", &[]),
                dec("dab", "Service Early One", &[("SId", "E001")]),
            ],
            _ => Vec::new(),
        };
        (st, d)
    });
    let f = &sim.scan.found;
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!((f[0].label.as_str(), f[0].name.as_str()), ("5A", "Early"));
    assert_eq!(f[0].services.len(), 1);
}

#[test]
fn results_show_only_for_the_mode_radio_and_band_of_the_scan() {
    let mut sim = Sim::new("dab");
    sim.scan.found.push(Found {
        label: "12C".into(),
        hz: 227.36e6,
        name: "Ens".into(),
        ..Default::default()
    });
    let s = &mut sim.scan;
    assert_eq!(s.results("dab", RADIO).map(<[_]>::len), Ok(1));
    assert!(s.results("dab", "RtlTcp|1").is_err(), "another radio");
    assert!(s.results("dvb", RADIO).is_err(), "another mode");
    // to DVB and back: still shown
    assert_eq!(s.results("dab", RADIO).map(<[_]>::len), Ok(1));

    // another band of the same mode (DVB has several): hidden; to DAB and back: the band of the scan again
    let mut sim = Sim::new("dvb");
    sim.scan.found.push(Found::default());
    let s = &mut sim.scan;
    let pick = s.band;
    s.band = (0..s.bands("dvb").len()).find(|i| *i != pick).unwrap();
    assert!(s.results("dvb", RADIO).unwrap_err().band.contains("VHF"));
    s.band = pick;
    assert!(s.results("dab", RADIO).is_err());
    assert_eq!(s.results("dvb", RADIO).map(<[_]>::len), Ok(1));
    assert_eq!(s.band, pick);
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
