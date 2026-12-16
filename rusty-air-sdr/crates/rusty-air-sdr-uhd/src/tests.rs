// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::*;
use rusty_air_sdr_core::Error;

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(k, x)| ((*k).to_owned(), (*x).to_owned()))
        .collect()
}

#[test]
fn found_b210_is_listed_by_serial() {
    let r = radio_of("type=b200,name=,serial=30C6B1F,product=B210");
    assert_eq!(r.args, "serial=30C6B1F");
    assert_eq!(r.name, "USRP B210 6B1F");
}

#[test]
fn network_usrp_without_serial_is_listed_by_address() {
    let r = radio_of("type=usrp2,addr=192.168.10.2,name=");
    assert_eq!(r.args, "addr=192.168.10.2");
    assert_eq!(r.name, "USRP usrp2 192.168.10.2");
    assert_eq!(radio_of("").name, "USRP");
}

#[test]
fn field_reads_one_key() {
    let a = "type=b200, serial=31 ,product=B200mini";
    assert_eq!(field(a, "serial"), "31");
    assert_eq!(field(a, "product"), "B200mini");
    assert_eq!(field(a, "addr"), "");
}

#[test]
fn network_usrp_gets_bigger_buffers_unless_set() {
    let a = device_args(&pairs(&[("addr", "192.168.10.2")]));
    assert!(a.starts_with("addr=192.168.10.2"), "{a}");
    assert!(a.contains("num_recv_frames=512"), "{a}");
    assert_eq!(
        cfg!(target_os = "linux"),
        a.contains("recv_buff_size=50000000"),
        "{a}"
    );
    let a = device_args(&pairs(&[
        ("addr", "10.0.0.2"),
        ("num_recv_frames", "64"),
        ("recv_buff_size", "1000"),
    ]));
    assert_eq!(a, "addr=10.0.0.2,num_recv_frames=64,recv_buff_size=1000");
}

#[test]
fn b200_gets_more_usb_frames() {
    assert_eq!(
        device_args(&pairs(&[("type", "b200"), ("serial", "31")])),
        "type=b200,serial=31,num_recv_frames=128"
    );
    assert_eq!(device_args(&pairs(&[("serial", "31")])), "serial=31");
}

#[test]
fn missing_images_say_what_to_run() {
    let t = source::open_failure(
        "LookupError: KeyError: No devices found ... Could not find path for image: usrp_b210_fpga.bin ... uhd_images_downloader",
    );
    assert!(
        t.contains("uhd_images_downloader") && t.contains("not found"),
        "{t}"
    );
    let t = source::open_failure("");
    assert!(t.contains("in use"), "{t}");
    let t = source::open_failure("KeyError: No devices found for ----->\nEmpty Device Address");
    assert!(
        t.starts_with("USRP: cannot open the radio: KeyError"),
        "{t}"
    );
}

#[test]
fn stage_keys_carry_the_family() {
    assert_eq!(source::stage_key("PGA0"), "usrp.pga0");
}

#[test]
fn install_note_names_the_downloader() {
    let n = install_note("A USRP");
    assert!(
        n.contains("UHD") && n.contains("uhd_images_downloader"),
        "{n}"
    );
}

#[test]
fn one_line_joins_and_cuts() {
    let b: Vec<std::ffi::c_char> = b"a\nb\t c\0junk"
        .iter()
        .map(|c| *c as std::ffi::c_char)
        .collect();
    assert_eq!(api::one_line(&b), "a b c");
    let long: Vec<std::ffi::c_char> = std::iter::repeat_n(b'x' as std::ffi::c_char, 600)
        .chain([0])
        .collect();
    assert_eq!(api::one_line(&long).len(), 403);
}

/// No USRP is connected where the tests run: with UHD installed or not,
/// opening one fails with a reason and never panics or hangs.
#[test]
fn open_without_a_radio_fails_cleanly() {
    let o = Options {
        device: pairs(&[("serial", "doesnotexist0")]),
        ..Default::default()
    };
    match UsrpSource::open(&o, 2.4e6) {
        Ok(_) => panic!("opened a USRP that does not exist"),
        Err(Error::Unsupported(t)) => assert!(t.contains("UHD"), "{t}"),
        Err(Error::Device(t)) => assert!(t.starts_with("USRP:"), "{t}"),
        Err(e) => panic!("unexpected error {e:?}"),
    }
    // and the list is empty, not an error
    assert!(list().iter().all(|r| r.name.starts_with("USRP")));
}

#[test]
fn b2xx_fpga_names_follow_uhd() {
    assert_eq!(images::fpga_name("B210"), Some("usrp_b210_fpga.bin"));
    assert_eq!(images::fpga_name("B200"), Some("usrp_b200_fpga.bin"));
    assert_eq!(
        images::fpga_name("B206mini"),
        Some("usrp_b205mini_fpga.bin")
    );
    assert_eq!(images::fpga_name("B2??"), None);
}

/// Images in one of the folders go to UHD by full path, the first folder
/// wins, the user's own fw=/fpga= and UHD_IMAGES_DIR are left alone.
#[test]
fn images_in_the_folders_go_to_uhd() {
    let base = std::env::temp_dir().join(format!("rusty-air-sdr-uhd-img-{}", std::process::id()));
    let (a, b) = (base.join("a"), base.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(b.join(images::FW), "fw").unwrap();
    std::fs::write(b.join("usrp_b210_fpga.bin"), "fpga").unwrap();
    std::fs::write(a.join("usrp_b210_fpga.bin"), "fpga").unwrap();
    let dirs = vec![a.clone(), b.clone()];

    let mut p = pairs(&[("serial", "31")]);
    images::add_from(&mut p, None, &dirs, false);
    assert_eq!(
        p[1],
        (
            "fw".into(),
            b.join(images::FW).to_string_lossy().into_owned()
        )
    );
    images::add_from(&mut p, Some("B210"), &dirs, false);
    assert_eq!(p.len(), 3, "{p:?}");
    assert_eq!(p[2].1, a.join("usrp_b210_fpga.bin").to_string_lossy());

    // a B200's file is not there: UHD looks for it itself
    let mut p = Vec::new();
    images::add_from(&mut p, Some("B200"), &dirs, false);
    assert_eq!(p.len(), 1);

    let mut p = pairs(&[("fw", "/x/fw.hex")]);
    images::add_from(&mut p, Some("B210"), &dirs, false);
    assert_eq!(p[0].1, "/x/fw.hex");
    assert_eq!(p.len(), 2);

    let mut p = Vec::new();
    images::add_from(&mut p, Some("B210"), &dirs, true);
    assert!(p.is_empty());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn missing_images_name_the_files_and_folders() {
    let t = source::open_failure(
        "Could not find the image 'usrp_b210_fpga.bin' in the image directory /usr/share/uhd/images",
    );
    assert!(
        t.contains("usrp_b200_fw.hex")
            && t.contains("usrp_b210_fpga.bin")
            && t.contains("RustyAirSDR"),
        "{t}"
    );
    let t = source::open_failure("RuntimeError: Expected FPGA compatibility number 16, but got 14");
    assert!(t.contains("same UHD"), "{t}");
}
