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

const MORE: &str = "NOAA 19\n1 33591U 20001A   20194.50000000  .00000100  00000-0  10000-3 0  9990\n2 33591  99.1000  80.0000 0013000  90.0000 100.0000 14.12500000 10008\nORBCOMM FM110\n1 41187U 20001A   20194.50000000  .00000100  00000-0  10000-3 0  9990\n2 41187  47.0000 200.0000 0010000  90.0000 100.0000 14.40000000 10007\nSOMESAT\n1 99001U 20001A   20194.50000000  .00000100  00000-0  10000-3 0  9998\n2 99001  97.5000 300.0000 0010000  90.0000 100.0000 15.00000000 10003\n";

#[test]
fn the_groups_retired_switch_and_antenna_choose_the_satellites() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(&format!("{ISS}{MORE}"));
    assert_eq!(p.sh.borrow().sats.len(), 4, "{}", p.message);
    // downlinks come from the catalogue (ISS, NOAA 19, Orbcomm by name), none for an unknown satellite
    assert_eq!(p.downlink(25544), Some(145.8e6));
    assert_eq!(p.downlink(41187), Some(137.25e6));
    assert_eq!(p.downlink(99001), None);
    assert_eq!(p.mode_of(25544), "nfm");
    assert_eq!(p.mode_of(41187), "orbcomm");
    // older settings held the built-in downlinks as typed ones
    p.load("{\"downlinks\": [[25544, 145800000.0], [57166, 137100000.0]]}");
    assert_eq!(p.s.downlinks, [(57166, 137.1e6)]);
    p.s.downlinks.clear();
    assert!(p.shown(25544, "ISS (ZARYA)"));
    assert!(!p.shown(33591, "NOAA 19"), "retired: hidden");
    assert!(!p.shown(41187, "ORBCOMM FM110"), "Orbcomm is off by default");
    p.s.show_retired = true;
    p.s.show[pass_catalog::ORBCOMM] = true;
    assert!(p.shown(33591, "NOAA 19") && p.shown(41187, "ORBCOMM FM110"));
    p.s.antenna = 2; // UHF only: the 145.8 MHz and 137 MHz downlinks are not heard
    assert!(!p.shown(25544, "ISS (ZARYA)") && !p.shown(41187, "ORBCOMM FM110"));
    p.s.only_hearable = false;
    assert!(p.shown(25544, "ISS (ZARYA)"));
    // a typed downlink wins over the catalogue's, and the group's priority applies until the satellite has its own
    p.s.downlinks.push((25544, 437.8e6));
    assert_eq!(p.downlink(25544), Some(437.8e6));
    assert_eq!(p.priority_of(25544), 2);
    p.s.sched.priorities.push((25544, 7));
    assert_eq!(p.priority_of(25544), 7);
}

#[test]
fn the_next_pass_panel_shows_the_clicked_then_the_selected_then_the_planned_pass() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let (a, b) = (iss_pass(&p, 0), iss_pass(&p, 1));
    let now = a.aos - 600.0;
    p.run.rows = vec![pass_sched::SRow { norad: 25544, pass: a }, pass_sched::SRow { norad: 25544, pass: b }];
    assert_eq!(p.next_pass(now).map(|r| r.pass.aos), Some(a.aos), "nothing chosen: the next good pass");
    p.focus_row(pass_sched::SRow { norad: 25544, pass: b });
    assert_eq!(p.s.selected, Some(25544));
    assert_eq!(p.next_pass(now).map(|r| r.pass.aos), Some(b.aos), "the clicked pass");
    assert!(p.next_pass(b.los + 1.0).is_none_or(|r| r.pass.aos != b.aos), "a pass that ended is not shown");
    let o = Observer { lat_deg: 54.69, lon_deg: 25.28, alt_km: 0.0 };
    let (q, why) = p.quality(&pass_sched::SRow { norad: 25544, pass: a }, &o);
    assert!((1..=5).contains(&q) && why.contains("max"), "{q} {why}");
}

/// Press Tune for a satellite at a time; gives the requests.
fn tune_at(p: &mut PassesPanel, norad: u64, now: f64) -> Requests {
    let snap = Snapshot::default();
    let st = Station::default().at(54.69, 25.28);
    let mut r = Requests::default();
    let mut cx = PanelCtx {
        snapshot: &snap,
        new_decodes: &[],
        new_text: &[],
        mode: ModeId("fm"),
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
    p.tune_to(&mut cx, norad, now);
    r
}

#[test]
fn tune_sets_the_mode_and_the_shifted_downlink_and_follows_without_arming() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let pass = iss_pass(&p, 0);
    // at 145.8 MHz the shift is never more than 4 kHz
    let r = tune_at(&mut p, 25544, pass.aos + 30.0);
    assert_eq!(r.mode.map(|m| m.0), Some("nfm"));
    let c = r.center.unwrap();
    assert!((c - 145.8e6).abs() < 4_000.0 && c != 145.8e6, "{c}");
    assert_eq!(r.offset, Some(0.0));
    assert!(!r.start && r.record_iq.is_none() && p.s.sched.armed.is_empty(), "nothing armed, started or recorded");
    assert!(p.follower.is_some() && p.s.selected == Some(25544));
    // no downlink known: nothing is tuned
    let r = tune_at(&mut p, 99999, pass.aos);
    assert!(r.center.is_none() && p.message.contains("No downlink"));
}

#[test]
fn cancelling_a_pass_under_way_stops_it_puts_the_receiver_back_and_it_is_not_taken_again() {
    for take_all in [false, true] {
        let mut p = PassesPanel::new(Rc::default());
        p.load_text(ISS);
        let pass = iss_pass(&p, 0);
        p.s.sched.take_all = take_all;
        if !take_all {
            p.arm(25544, &pass);
        }
        let r = tick_at(&mut p, pass.aos - 10.0, false, "fm");
        assert!(r.start, "take_all {take_all}: starts");
        let _ = tick_at(&mut p, pass.aos + 5.0, true, "nfm");
        assert!(p.run.runner.active() && p.taken(25544, &pass));
        // the Cancel button of the table or the next-pass panel
        p.disarm(25544, &pass);
        let r = tick_at(&mut p, pass.aos + 6.0, true, "nfm");
        assert!(!p.run.runner.active(), "take_all {take_all}: stopped");
        assert_eq!((r.mode, r.center), (Some(ModeId("fm")), Some(100e6)), "the mode and the frequency are put back");
        // no more retuning to the satellite for the rest of the pass
        for t in [10.0, 60.0, 200.0] {
            let r = tick_at(&mut p, pass.aos + t, true, "fm");
            assert!(r.center.is_none() && r.mode.is_none() && !r.start, "take_all {take_all}, +{t} s: {:?}", r.center);
        }
        assert!(!p.taken(25544, &pass));
        // arming it again takes it again
        p.arm(25544, &pass);
        assert!(p.wanted(25544, &pass));
    }
}

#[test]
fn a_satellite_clicked_on_the_map_window_is_selected_in_satellite_passes() {
    let sh: SharedRc = Rc::default();
    let mut p = PassesPanel::new(sh.clone());
    p.load_text(ISS);
    sh.borrow_mut().pick_sat = Some(25544);
    let snap = Snapshot::default();
    let st = Station::default().at(54.69, 25.28);
    let mut r = Requests::default();
    let mut cx = PanelCtx {
        snapshot: &snap,
        new_decodes: &[],
        new_text: &[],
        mode: ModeId("fm"),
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
    p.tick(&mut cx);
    assert_eq!(p.s.selected, Some(25544));
    assert!(sh.borrow().pick_sat.is_none(), "taken once");
    p.tick(&mut cx);
    assert_eq!(sh.borrow().selected_sat, Some(25544), "the Map window marks the selected one");
}

#[test]
fn record_every_pass_takes_each_pass_of_the_ticked_satellites_and_old_follow_moves_there() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let (a, b) = (iss_pass(&p, 0), iss_pass(&p, 1));
    p.s.sched.set_auto(25544, true);
    assert!(p.wanted(25544, &a) && p.wanted(25544, &b), "every pass, without arming");
    let r = tick_at(&mut p, a.aos - 10.0, false, "fm");
    assert!(r.start && r.mode == Some(ModeId("nfm")), "starts at the rise");
    let _ = tick_at(&mut p, a.aos + 1.0, true, "nfm");
    let r = tick_at(&mut p, a.los + 1.0, true, "nfm");
    assert_eq!(r.mode, Some(ModeId("fm")), "put back at the set");
    assert!(p.s.sched.armed.is_empty() && p.s.sched.auto_sats == [25544], "still ticked for the next pass");
    p.s.sched.set_auto(25544, false);
    assert!(!p.wanted(25544, &b));
    // the one followed satellite of older settings
    p.load("{\"sched\": {\"follow\": 33591}}");
    assert_eq!(p.s.sched.auto_sats, [33591]);
    assert!(p.s.sched.follow.is_none());
}

#[test]
fn weather_only_shows_the_weather_group_alone() {
    let p = PassesPanel::new(Rc::default());
    let only: [bool; 7] = std::array::from_fn(|g| g == pass_catalog::WEATHER);
    assert!(only[pass_catalog::WEATHER] && only.iter().filter(|x| **x).count() == 1);
    assert_ne!(p.s.show, only, "the usual groups are more than weather");
}

/// A frame's context with the receiver on `center` (no offset), and what the panel asked for.
fn with_cx(center: f64, placed: bool, f: impl FnOnce(&mut PanelCtx<'_>)) -> Requests {
    let snap = Snapshot { running: true, ..Snapshot::default() };
    let st = if placed { Station::default().at(54.69, 25.28) } else { Station::default() };
    let mut r = Requests::default();
    let mut cx = PanelCtx {
        snapshot: &snap,
        new_decodes: &[],
        new_text: &[],
        mode: ModeId("nfm"),
        center,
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
    f(&mut cx);
    r
}

#[test]
fn the_search_box_and_the_peak_filter_do_not_stop_a_pass_under_way() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let pass = iss_pass(&p, 0);
    p.s.sched.take_all = true;
    let _ = tick_at(&mut p, pass.aos - 10.0, false, "fm");
    let _ = tick_at(&mut p, pass.aos + 5.0, true, "nfm");
    assert!(p.run.runner.active());
    // looking for another satellite, and a higher peak: the choice of the passes to come
    p.find = "noaa".into();
    p.s.min_peak_deg = 89.0;
    p.run.plan_dirty = true;
    for t in [6.0, 30.0, 60.0] {
        let r = tick_at(&mut p, pass.aos + t, true, "nfm");
        assert!(p.run.runner.active() && r.mode.is_none() && r.record_iq != Some(false), "+{t} s: the pass goes on");
    }
    assert!(p.taken(25544, &pass), "the pass under way still offers Cancel");
    // Cancel still stops it, and so does turning the switch off
    p.disarm(25544, &pass);
    let _ = tick_at(&mut p, pass.aos + 61.0, true, "nfm");
    assert!(!p.run.runner.active());
}

#[test]
fn following_by_hand_ends_when_the_user_tunes_away_or_a_scheduled_pass_starts() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let pass = iss_pass(&p, 0);
    let t = pass.aos + 30.0;
    let c = tune_at(&mut p, 25544, t).center.unwrap();
    // the receiver is where Tune put it: the shift is followed
    let r = with_cx(c, true, |cx| p.follow_tick(cx, t + 1.0));
    assert!(p.follower.is_some());
    let c = r.center.unwrap_or(c);
    let r = with_cx(c, true, |cx| p.follow_tick(cx, t + 120.0));
    let c2 = r.center.expect("retuned for the shift");
    assert!(c2 < c && p.follower.is_some());
    // the user tunes to something else: the receiver is not pulled back
    let r = with_cx(433.5e6, true, |cx| p.follow_tick(cx, t + 240.0));
    assert!(r.center.is_none() && p.follower.is_none() && p.message.contains("by hand"), "{}", p.message);

    // a scheduled pass takes the receiver: following by hand ends, and does not come back after it
    let c = tune_at(&mut p, 25544, t).center.unwrap();
    p.arm(25544, &pass);
    let _ = tick_at(&mut p, t, true, "nfm");
    assert!(p.run.runner.active());
    let r = with_cx(c, true, |cx| p.follow_tick(cx, t + 1.0));
    assert!(r.center.is_none() && p.follower.is_none());
}

#[test]
fn the_next_pass_panel_keeps_the_real_times_of_a_pass_under_way() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let pass = iss_pass(&p, 0);
    let o = Observer { lat_deg: 54.69, lon_deg: 25.28, alt_km: 0.0 };
    p.select(25544);
    // late in the pass, after its peak
    let now = pass.los - 20.0;
    p.refresh_list(&o, now);
    let shown = p.next_pass(now).expect("the pass under way").pass;
    assert!((shown.aos - pass.aos).abs() < 2.0 && (shown.tca - pass.tca).abs() < 30.0 && (shown.max_el_deg - pass.max_el_deg).abs() < 1.0, "{shown:?} / {pass:?}");
    // so its button acts on the pass the schedule runs
    p.arm(25544, &pass);
    assert!(p.s.sched.armed_index(25544, &shown).is_some());
}

#[test]
fn a_pass_under_way_ends_when_the_position_is_taken_away() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let pass = iss_pass(&p, 0);
    p.arm(25544, &pass);
    let _ = tick_at(&mut p, pass.aos - 10.0, false, "fm");
    let r = tick_at(&mut p, pass.aos + 1.0, true, "nfm");
    assert_eq!(r.record_iq, Some(true));
    let r = with_cx(145.8e6, false, |cx| p.sched_tick(cx, pass.aos + 2.0));
    assert!(!p.run.runner.active() && r.record_iq == Some(false), "the recording is stopped");
}

#[test]
fn a_receiver_that_follows_the_shift_itself_is_not_retuned() {
    let mut p = PassesPanel::new(Rc::default());
    p.load_text(ISS);
    let pass = iss_pass(&p, 0);
    p.s.sched.modes.push((25544, "iridium".into()));
    p.arm(25544, &pass);
    let r = tick_at(&mut p, pass.aos - 10.0, false, "fm");
    assert_eq!(r.center, Some(145.8e6), "the nominal downlink");
    for t in [1.0, 100.0, 300.0] {
        let r = tick_at(&mut p, pass.aos + t, true, "iridium");
        assert!(r.center.is_none(), "+{t} s");
    }
}
