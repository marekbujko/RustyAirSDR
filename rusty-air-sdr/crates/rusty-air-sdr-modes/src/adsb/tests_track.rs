// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
//! Tracker tests from an outside review: CPR pairs across an NL zone boundary, surface and airborne frames never pairing, and heading / track /
//! airspeed / surface movement kept apart.

use super::signal;
use super::track::Tracker;
use rusty_air_sdr_core::Decode;

fn field<'a>(d: &'a Decode, k: &str) -> Option<&'a str> {
    d.fields
        .iter()
        .find(|(a, _)| a == k)
        .map(|(_, v)| v.as_str())
}

/// Review finding 1: an even and an odd frame on either side of an NL zone boundary, with no earlier fix, gave a position 22 degrees east. Now the
/// pair gives no position (both arrival orders) and the next frame inside one zone gives the right one.
#[test]
fn cpr_pair_across_a_zone_boundary_gives_no_first_fix() {
    for odd_last in [true, false] {
        let mut t = Tracker::default();
        let e = signal::encode_position(0xABCDEF, 55.44, 25.0, 35000.0, false);
        let o = signal::encode_position(0xABCDEF, 55.45, 25.0, 35000.0, true);
        let (first, second) = if odd_last { (e, o) } else { (o, e) };
        assert!(
            t.accept(&first, 112, 1.0, 0, 20.0)
                .unwrap()
                .position
                .is_none()
        );
        let d = t.accept(&second, 112, 1.5, 0, 20.0).unwrap();
        assert!(
            d.position.is_none(),
            "odd last {odd_last}: {:?}",
            d.position
        );
        assert!(t.aircraft[&0xABCDEF].pos.is_none());
        // a third frame inside the second one's zone pairs with it (north of the boundary after the odd one, south of it after the even one)
        let lat3 = if odd_last { 55.46 } else { 55.43 };
        let third = signal::encode_position(0xABCDEF, lat3, 25.0, 35000.0, !odd_last);
        let (la, lo) = t
            .accept(&third, 112, 2.0, 0, 20.0)
            .unwrap()
            .position
            .expect("position");
        assert!(
            (la - lat3).abs() < 0.01 && (lo - 25.0).abs() < 0.01,
            "{la} {lo}"
        );
    }
}

/// Review finding 2: a surface and an airborne frame were stored in the same slots and paired: a surface even with an airborne odd at 52 N 4 E
/// decoded to 76 E. Take-off and landing with no earlier fix must give no position until two frames of one format arrive, then the right one.
#[test]
fn surface_and_airborne_frames_never_pair() {
    let (lat, lon) = (52.0, 4.0);
    // landing: airborne even, then surface odd, no reference
    let mut t = Tracker::default();
    t.accept(
        &signal::encode_position(0x4840D6, lat, lon, 1000.0, false),
        112,
        1.0,
        0,
        20.0,
    );
    let d = t
        .accept(
            &signal::encode_surface_position(0x4840D6, lat, lon, 49, 90.0, true),
            112,
            2.0,
            0,
            20.0,
        )
        .unwrap();
    assert!(d.position.is_none(), "landing: {:?}", d.position);
    // take-off: surface even, then airborne odd, no reference (the review's pair)
    let mut t = Tracker::default();
    let se = signal::encode_surface_position(0x4840D6, lat, lon, 49, 90.0, false);
    assert_eq!(
        rusty_air_sdr_adsb::cpr::encode_surface(lat, lon, false),
        (87381, 78643)
    );
    assert_eq!(
        rusty_air_sdr_adsb::cpr::encode_airborne(lat, lon, true),
        (68449, 50972)
    );
    t.accept(&se, 112, 1.0, 0, 20.0);
    let d = t
        .accept(
            &signal::encode_position(0x4840D6, lat, lon, 1000.0, true),
            112,
            2.0,
            0,
            20.0,
        )
        .unwrap();
    assert!(d.position.is_none(), "take-off: {:?}", d.position);
    // the next airborne frame pairs with the airborne odd one
    let d = t
        .accept(
            &signal::encode_position(0x4840D6, lat, lon, 1000.0, false),
            112,
            3.0,
            0,
            20.0,
        )
        .unwrap();
    let (la, lo) = d.position.expect("airborne pair");
    assert!(
        rusty_air_sdr_adsb::geo::distance_nm(la, lo, lat, lon) < 0.1,
        "{la} {lo}"
    );
    // with that fix as the reference, landing decodes locally on the first surface frame, and a surface pair globally
    let d = t
        .accept(
            &signal::encode_surface_position(0x4840D6, lat, lon, 49, 90.0, true),
            112,
            4.0,
            0,
            20.0,
        )
        .unwrap();
    let (la, lo) = d.position.expect("surface local");
    assert!(
        rusty_air_sdr_adsb::geo::distance_nm(la, lo, lat, lon) < 0.1,
        "{la} {lo}"
    );
    let d = t
        .accept(
            &signal::encode_surface_position(0x4840D6, lat, lon, 49, 90.0, false),
            112,
            5.0,
            0,
            20.0,
        )
        .unwrap();
    let (la, lo) = d.position.expect("surface global");
    assert!(
        rusty_air_sdr_adsb::geo::distance_nm(la, lo, lat, lon) < 0.1,
        "{la} {lo}"
    );
}

/// Review finding 9: heading (where the nose points) was stored as the ground track, airspeed as ground speed, and surface movement was ignored,
/// so a taxiing aircraft kept its flight speed.
#[test]
fn heading_track_airspeed_and_surface_movement_are_kept_apart() {
    let icao = 0x484506;
    let mut t = Tracker::default();
    // airborne: ground speed 300 kt on track 90, then IAS 250 kt with heading 80
    t.accept(
        &signal::encode_position(icao, 52.0, 4.0, 10000.0, false),
        112,
        0.5,
        0,
        20.0,
    );
    let d = t
        .accept(
            &signal::encode_velocity(icao, 300.0, 90.0, 1000.0),
            112,
            1.0,
            0,
            20.0,
        )
        .unwrap();
    assert_eq!(field(&d, "speed_kt"), Some("300"));
    assert_eq!(field(&d, "track_deg"), Some("90"));
    let d = t
        .accept(
            &signal::encode_airspeed(icao, 250.0, false, 80.0),
            112,
            2.0,
            0,
            20.0,
        )
        .unwrap();
    assert_eq!(
        field(&d, "speed_kt"),
        Some("300"),
        "airspeed is not ground speed"
    );
    assert_eq!(field(&d, "track_deg"), Some("90"), "heading is not track");
    assert_eq!(field(&d, "ias_kt"), Some("250"));
    assert_eq!(field(&d, "heading_deg"), Some("80"));
    assert_eq!(field(&d, "on_ground"), Some("false"));
    // landing: the first surface frame drops the flight values and takes the surface movement (code 49 = 25 kt) and ground track
    let d = t
        .accept(
            &signal::encode_surface_position(icao, 52.0, 4.0, 49, 180.0, true),
            112,
            3.0,
            0,
            20.0,
        )
        .unwrap();
    assert_eq!(field(&d, "speed_kt"), Some("25"));
    assert_eq!(field(&d, "track_deg"), Some("180"));
    assert_eq!(field(&d, "ias_kt"), None);
    assert_eq!(field(&d, "heading_deg"), None);
    assert_eq!(field(&d, "vrate_fpm"), None);
    assert_eq!(field(&d, "altitude_ft"), None);
    assert_eq!(field(&d, "on_ground"), Some("true"));
    // an ident while taxiing still says ground, and keeps the taxi speed
    let d = t
        .accept(&signal::encode_ident(icao, "KLM1023"), 112, 4.0, 0, 20.0)
        .unwrap();
    assert_eq!(field(&d, "speed_kt"), Some("25"));
    assert_eq!(field(&d, "on_ground"), Some("true"));
    // take-off: the first airborne position drops the taxi speed
    let d = t
        .accept(
            &signal::encode_position(icao, 52.0, 4.0, 1000.0, false),
            112,
            5.0,
            0,
            20.0,
        )
        .unwrap();
    assert_eq!(field(&d, "speed_kt"), None);
    assert_eq!(field(&d, "track_deg"), None);
    assert_eq!(field(&d, "on_ground"), Some("false"));
}
