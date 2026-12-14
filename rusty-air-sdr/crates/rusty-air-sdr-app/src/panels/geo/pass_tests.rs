// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Tests of the pass schedule and the satellite table of the passes window.

use super::*;
use crate::panels::Requests;
use rusty_air_sdr_core::Station;
use rusty_air_sdr_engine::Snapshot;

// ISS (ZARYA), elements of 2020-07-12 (the example of the sgp4 crate).
const ISS: &str = "ISS (ZARYA)\n1 25544U 98067A   20194.88612269 -.00002218  00000-0 -31515-4 0  9992\n2 25544  51.6461 221.2784 0001413  89.1723 280.4612 15.49507896236008\n";

/// Run one tick of the panel at a time with the receiver running or not; gives the requests.
fn tick_at(p: &mut PassesPanel, now: f64, running: bool, mode: &'static str) -> Requests {
    let snap = Snapshot { running, ..Snapshot::default() };
    let st = Station::default().at(54.69, 25.28);
    let mut r = Requests::default();
    let mut cx = PanelCtx {
        snapshot: &snap,
        new_decodes: &[],
        new_text: &[],
        mode: ModeId(mode),
        center: 100e6,
        offset: 0.0,
        station: &st,
        identify: None,
        identify_all: None,
        whole_span: false,
        follow_calls: false,
        muted: false,
        source: None,
        new_memories: &[],
        requests: &mut r,
    };
    p.sched_tick(&mut cx, now);
    r
}

fn iss_pass(p: &PassesPanel, n: usize) -> passes::Pass {
    let o = Observer { lat_deg: 54.69, lon_deg: 25.28, alt_km: 0.0 };
    let sh = p.sh.borrow();
    let s = &sh.sats[0];
    passes::find_passes_peak(s, &o, s.epoch_unix, s.epoch_unix + 86400.0, 0.0, 20.0)[n]
}

#[test]
fn an_armed_pass_starts_the_receiver_records_and_is_put_back() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let pass = iss_pass(&p, 0);
    p.arm(99, &pass);
    assert!(p.message.contains("downlink") && p.s.sched.armed.is_empty(), "no downlink: not armed");
    p.arm(25544, &pass);
    p.arm(25544, &pass);
    assert_eq!(p.s.sched.armed.len(), 1);

    let r = tick_at(&mut p, pass.aos - 60.0, false, "fm");
    assert!(r.center.is_none() && !r.start, "nothing before the warm-up");
    assert_eq!(p.status(&pass_sched::SRow { norad: 25544, pass }).map(|s| s.text()), Some("planned"));
    let r = tick_at(&mut p, pass.aos - 10.0, false, "fm");
    assert!(r.start && r.mode == Some(ModeId("nfm")), "the ISS's mode: {:?}", r.mode);
    let f = r.center.expect("tuned in the warm-up");
    assert!(f > 145.8e6 && f < 145.81e6 && r.offset == Some(0.0), "{f}");
    let r = tick_at(&mut p, pass.aos + 1.0, true, "nfm");
    assert_eq!(r.record_iq, Some(true), "records at the rise");
    assert!(p.run.banner.as_deref().is_some_and(|b| b.contains("under way")));
    let r = tick_at(&mut p, pass.los - 1.0, true, "nfm");
    assert!(r.center.is_some_and(|f| f < 145.8e6) && !r.start, "follows the Doppler shift");
    let r = tick_at(&mut p, pass.los + 1.0, true, "nfm");
    assert_eq!(r.record_iq, Some(false));
    assert!(r.commands.iter().any(|c| matches!(c, rusty_air_sdr_engine::Command::Stop)), "the receiver it started is stopped");
    assert_eq!(r.mode, Some(ModeId("fm")), "the mode is put back");
    assert_eq!(r.center, Some(100e6));
    assert!(p.s.sched.armed.is_empty());
    assert!(p.s.sched.history.last().is_some_and(|l| l.contains("ISS") && l.contains("received") && l.contains("IQ recorded")), "{:?}", p.s.sched.history);
}

#[test]
fn every_listed_pass_skips_the_free_hours_and_a_busy_receiver() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let pass = iss_pass(&p, 0);
    p.s.sched.take_all = true;
    let _ = tick_at(&mut p, pass.aos - 600.0, false, "fm");
    let row = pass_sched::SRow { norad: 25544, pass };
    assert_eq!(p.status(&row).map(|s| s.text()), Some("planned"));
    // the whole day kept free
    p.s.sched.keep_free = true;
    (p.s.sched.free_from, p.s.sched.free_to) = (0, 24);
    p.run.plan_dirty = true;
    let _ = tick_at(&mut p, pass.aos - 600.0, false, "fm");
    assert_eq!(p.status(&row).map(|s| s.text()), Some("skipped: SDR kept free"));
    p.s.sched.keep_free = false;
    p.run.plan_dirty = true;
    // a receiver the user runs in another mode is left alone
    let r = tick_at(&mut p, pass.aos - 5.0, true, "fm");
    assert!(r.mode.is_none() && r.center.is_none() && !r.start);
    assert!(p.s.sched.history.last().is_some_and(|l| l.contains("receiver in use")));
}

#[test]
fn schedule_settings_survive_and_old_settings_load() {
    let mut p = PassesPanel::new(Rc::default());
    p.s.sched.take_all = true;
    p.s.sched.modes.push((25544, "aprs".into()));
    p.s.sched.armed.push(pass_sched::ArmedPass { norad: 25544, aos: 1.0, los: 2.0, tca: 1.5, max_el: 30.0 });
    let saved = p.save().unwrap();
    let mut q = PassesPanel::new(Rc::default());
    q.load(&saved);
    assert!(q.s.sched == p.s.sched);
    assert_eq!(q.s.sched.mode(25544), "aprs");
    q.load("{\"min_peak_deg\": 15.0}");
    assert!(!q.s.sched.take_all && q.s.sched.record && q.s.auto_tle);
    assert_eq!(q.s.sched.mode(25544), "nfm");
}

#[test]
fn the_table_lists_the_names_that_match() {
    let mut p = PassesPanel::new(Rc::default());
    let rows: Vec<(u64, String, f64, f64)> = (0..500).map(|n| (n, format!("SAT {n}"), 0.0, 90.0)).collect();
    assert_eq!(p.listed(rows.clone()).len(), 200, "a long table is cut");
    p.s.selected = Some(450);
    let v = p.listed(rows.clone());
    assert!(v.len() == 201 && v.iter().any(|s| s.0 == 450), "the selected satellite stays");
    p.find = "sat 49".into();
    let v = p.listed(rows);
    assert_eq!(v.iter().filter(|s| s.1.starts_with("SAT 49")).count(), 11);
}

#[test]
fn the_map_hides_the_layers_that_are_off() {
    use rusty_air_sdr_core::Decode;
    use rusty_air_sdr_geo::layers::Layer;
    let sh: SharedRc = Rc::default();
    let mut m = MapPanel::new(sh.clone());
    for (mode, id) in [("adsb", "3C6444"), ("adsb", "4B1234"), ("ais", "211000000"), ("aprs", "LY2ABC")] {
        let d = Decode::new(ModeId(mode), format!("{id} here")).at(54.0, 25.0).field("mmsi", id);
        sh.borrow_mut().tracks.feed(&d);
    }
    let n = m.layer_counts();
    assert_eq!(n.iter().sum::<usize>(), 4, "{n:?}");
    assert_eq!((n[0], n[1], n[2]), (2, 1, 1));
    assert!(m.s.shows("adsb") && m.s.shows("ais"));
    m.set_layer(Layer::Aircraft, false);
    m.set_layer(Layer::Aircraft, false);
    assert!(!m.s.shows("adsb") && !m.s.shows("uat") && m.s.shows("ais"));
    assert_eq!(m.s.hidden_layers, ["aircraft"]);
    // the choice comes back from the settings; old settings show all
    let saved = m.save().unwrap();
    let mut m2 = MapPanel::new(Rc::default());
    m2.load(&saved);
    assert!(!m2.s.shows("adsb"));
    m2.load("{\"lat\": 54.0}");
    assert!(m2.s.shows("adsb"));
    m.set_layer(Layer::Aircraft, true);
    assert!(m.s.hidden_layers.is_empty());
}
