// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The PlutoSDR driver against a fake IIOD server on TCP, which answers as
//! libiio's iiod does (checked against libiio's `iio_info` and
//! `iio_readdev`, see the PR), with the attributes of a Pluto.

use super::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub const XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<context name="network" description="fake" >
<context-attribute name="hw_model" value="Analog Devices PlutoSDR Rev.C (Z7010-AD9363A)" />
<device id="iio:device0" name="ad9361-phy" >
<channel id="altvoltage1" name="TX_LO" type="output" ><attribute name="frequency" filename="out_altvoltage1_TX_LO_frequency" /></channel>
<channel id="voltage0" type="input" ><attribute name="hardwaregain" filename="in_voltage0_hardwaregain" /><attribute name="gain_control_mode" filename="in_voltage0_gain_control_mode" /><attribute name="sampling_frequency" filename="in_voltage_sampling_frequency" /><attribute name="rf_bandwidth" filename="in_voltage_rf_bandwidth" /><attribute name="hardwaregain_available" filename="in_voltage0_hardwaregain_available" /></channel>
<channel id="voltage0" type="output" ><attribute name="hardwaregain" filename="out_voltage0_hardwaregain" /></channel>
<channel id="altvoltage0" name="RX_LO" type="output" ><attribute name="frequency" filename="out_altvoltage0_RX_LO_frequency" /><attribute name="frequency_available" filename="out_altvoltage0_RX_LO_frequency_available" /></channel>
<attribute name="xo_correction" />
</device>
<device id="iio:device3" name="cf-ad9361-dds-core-lpc" >
<channel id="voltage0" type="output" ><scan-element index="0" format="le:S16/16&gt;&gt;0" /></channel>
</device>
<device id="iio:device4" name="cf-ad9361-lpc" >
<channel id="voltage1" type="input" ><scan-element index="1" format="le:S12/16&gt;&gt;0" scale="1.000000" /><attribute name="sampling_frequency" filename="in_voltage_sampling_frequency" /><attribute name="sampling_frequency_available" filename="in_voltage_sampling_frequency_available" /></channel>
<channel id="voltage0" type="input" ><scan-element index="0" format="le:S12/16&gt;&gt;0" scale="1.000000" /><attribute name="sampling_frequency" filename="in_voltage_sampling_frequency" /><attribute name="sampling_frequency_available" filename="in_voltage_sampling_frequency_available" /></channel>
</device>
</context>
"#;

/// The fake radio: its attributes and every command it got.
#[derive(Default)]
pub struct Fake {
    pub attrs: HashMap<String, String>,
    pub log: Vec<String>,
    /// Stop answering READBUF after this many (None: never).
    pub die_after: Option<usize>,
    pub readbufs: usize,
    pub xml: String,
}

pub type Shared = Arc<Mutex<Fake>>;

fn key(dev: &str, chan: Option<(&str, &str)>, attr: &str) -> String {
    let dev = match dev {
        "iio:device0" => "ad9361-phy",
        "iio:device4" => "cf-ad9361-lpc",
        d => d,
    };
    match chan {
        Some((dir, c)) => format!("{dev}/{dir}/{c}/{attr}"),
        None => format!("{dev}/{attr}"),
    }
}

impl Fake {
    pub fn pluto() -> Shared {
        let mut f = Fake {
            xml: XML.into(),
            ..Fake::default()
        };
        for (k, v) in [
            ("ad9361-phy/OUTPUT/altvoltage0/frequency", "2400000000"),
            (
                "ad9361-phy/OUTPUT/altvoltage0/frequency_available",
                "[70000000 1 6000000000]",
            ),
            ("ad9361-phy/INPUT/voltage0/sampling_frequency", "30720000"),
            ("ad9361-phy/INPUT/voltage0/hardwaregain", "71.000000 dB"),
            (
                "ad9361-phy/INPUT/voltage0/hardwaregain_available",
                "[-3 1 71]",
            ),
            // left so by another program
            ("ad9361-phy/INPUT/voltage0/gain_control_mode", "manual"),
            ("ad9361-phy/INPUT/voltage0/rf_bandwidth", "18000000"),
            ("ad9361-phy/xo_correction", "40000017"),
            (
                "cf-ad9361-lpc/INPUT/voltage0/sampling_frequency",
                "30720000",
            ),
        ] {
            f.attrs.insert(k.into(), v.into());
        }
        Arc::new(Mutex::new(f))
    }

    /// The written value of an attribute ("ad9361-phy/INPUT/voltage0/hardwaregain").
    pub fn get(sh: &Shared, k: &str) -> String {
        sh.lock().unwrap().attrs.get(k).cloned().unwrap_or_default()
    }

    fn read(&self, k: &str) -> Option<String> {
        if k == "cf-ad9361-lpc/INPUT/voltage0/sampling_frequency_available" {
            let phy: f64 = self
                .attrs
                .get("ad9361-phy/INPUT/voltage0/sampling_frequency")?
                .parse()
                .ok()?;
            return Some(format!("{phy:.0} {:.0}", phy / 8.0));
        }
        self.attrs.get(k).cloned()
    }

    fn write(&mut self, k: &str, v: &str) -> i64 {
        if k.ends_with("voltage0/sampling_frequency") && k.starts_with("ad9361-phy") {
            match v.parse::<f64>() {
                Ok(r) if (2_083_333.0..=61_440_000.0).contains(&r) => {}
                _ => return -22,
            }
        }
        if !self.attrs.contains_key(k) && !k.ends_with("sampling_frequency") {
            return -2;
        }
        self.attrs.insert(k.into(), v.into());
        v.len() as i64
    }
}

/// One connection, answered as iiod does.
fn serve(sh: Shared, s: TcpStream) {
    let mut w = s.try_clone().unwrap();
    let mut r = BufReader::new(s);
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let t: Vec<&str> = line.split_whitespace().collect();
        if t.is_empty() {
            continue;
        }
        sh.lock().unwrap().log.push(t.join(" "));
        let out = match (t[0], t.len()) {
            ("PRINT", _) => {
                let x = sh.lock().unwrap().xml.clone();
                format!("{}\n{x}\n", x.len()).into_bytes()
            }
            ("TIMEOUT", _) | ("CLOSE", _) => b"0\n".to_vec(),
            ("VERSION", _) => b"0.25 deadbee\n".to_vec(),
            ("READ", 3 | 5) => {
                let k = if t.len() == 5 {
                    key(t[1], Some((t[2], t[3])), t[4])
                } else {
                    key(t[1], None, t[2])
                };
                match sh.lock().unwrap().read(&k) {
                    Some(v) => format!("{}\n{v}\n", v.len()).into_bytes(),
                    None => b"-2\n".to_vec(),
                }
            }
            ("WRITE", 4 | 6) => {
                let n: usize = t[t.len() - 1].parse().unwrap_or(0);
                let mut b = vec![0; n];
                if r.read_exact(&mut b).is_err() {
                    return;
                }
                let v = String::from_utf8_lossy(&b)
                    .trim_end_matches('\0')
                    .to_owned();
                let k = if t.len() == 6 {
                    key(t[1], Some((t[2], t[3])), t[4])
                } else {
                    key(t[1], None, t[2])
                };
                let mut f = sh.lock().unwrap();
                f.log.push(format!("= {k} {v}"));
                format!("{}\n", f.write(&k, &v)).into_bytes()
            }
            ("OPEN", 4 | 5) if t[3] == "00000003" => b"0\n".to_vec(),
            ("READBUF", 3) => {
                let n: usize = t[2].parse().unwrap_or(0);
                {
                    let mut f = sh.lock().unwrap();
                    f.readbufs += 1;
                    if f.die_after.is_some_and(|d| f.readbufs > d) {
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
                let mut b = format!("{n}\n00000003\n").into_bytes();
                for _ in 0..n / 4 {
                    b.extend_from_slice(&100i16.to_le_bytes());
                    b.extend_from_slice(&(-200i16).to_le_bytes());
                }
                b
            }
            _ => b"-22\n".to_vec(),
        };
        if w.write_all(&out).is_err() {
            return;
        }
    }
}

/// Starts the fake server; returns its port.
pub fn start(sh: &Shared) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let sh = Arc::clone(sh);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let sh = Arc::clone(&sh);
            std::thread::spawn(move || serve(sh, s));
        }
    });
    port
}

fn read_some(s: &mut dyn Source, n: usize) -> Result<Vec<Complex32>> {
    let mut got = Vec::new();
    let mut buf = vec![Complex32::default(); 65536];
    let until = Instant::now() + Duration::from_secs(10);
    while got.len() < n && Instant::now() < until {
        let k = s.read(&mut buf)?;
        got.extend_from_slice(&buf[..k]);
        if k == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    Ok(got)
}

fn open_fake(sh: &Shared, rate: f64) -> Result<PlutoSource> {
    let port = start(sh);
    PlutoSource::open(&Args::parse(&format!("host=127.0.0.1:{port}")), rate)
}

#[test]
fn receives_tunes_and_sets_gain() {
    let sh = Fake::pluto();
    let mut s = open_fake(&sh, 2.4e6).unwrap();
    assert_eq!(s.sample_rate(), 2.4e6);
    assert!(s.describe().contains("PlutoSDR Rev.C"), "{}", s.describe());
    assert_eq!(
        Fake::get(&sh, "ad9361-phy/INPUT/voltage0/rf_bandwidth"),
        "2400000"
    );
    assert_eq!(
        Fake::get(&sh, "cf-ad9361-lpc/INPUT/voltage0/sampling_frequency"),
        "2400000"
    );
    let v = read_some(&mut s, 50_000).unwrap();
    assert!(v.len() >= 50_000);
    assert_eq!(v[1], Complex32::new(100.0 / 2048.0, -200.0 / 2048.0));

    assert_eq!(s.set_center_frequency(433.92e6).unwrap(), 433.92e6);
    assert_eq!(
        Fake::get(&sh, "ad9361-phy/OUTPUT/altvoltage0/frequency"),
        "433920000"
    );
    s.set_center_frequency(10e6).unwrap();
    assert_eq!(
        Fake::get(&sh, "ad9361-phy/OUTPUT/altvoltage0/frequency"),
        "70000000"
    );
    assert!(s.notes().iter().any(|n| n.contains("70 to 6000 MHz")));

    assert_eq!(
        Fake::get(&sh, "ad9361-phy/INPUT/voltage0/gain_control_mode"),
        "slow_attack"
    );
    s.set_gain(Some(30.4)).unwrap();
    assert_eq!(
        Fake::get(&sh, "ad9361-phy/INPUT/voltage0/gain_control_mode"),
        "manual"
    );
    assert_eq!(
        Fake::get(&sh, "ad9361-phy/INPUT/voltage0/hardwaregain"),
        "30"
    );
    let st = s.gain_stages();
    assert_eq!((st[0].min, st[0].max, st[0].value), (-3.0, 71.0, 30.0));
    s.set_gain_stage("pluto.gain", 99.0).unwrap();
    assert_eq!(
        Fake::get(&sh, "ad9361-phy/INPUT/voltage0/hardwaregain"),
        "71"
    );
    s.set_gain(None).unwrap();
    assert_eq!(
        Fake::get(&sh, "ad9361-phy/INPUT/voltage0/gain_control_mode"),
        "slow_attack"
    );

    assert!(s.controls().ppm && !s.controls().amp);
    s.set_ppm(10.0).unwrap();
    assert_eq!(Fake::get(&sh, "ad9361-phy/xo_correction"), "40000417");
    drop(s);

    // receive only: nothing of the transmitter is written or opened
    let log = sh.lock().unwrap().log.clone();
    for l in &log {
        assert!(
            !l.contains("altvoltage1")
                && !l.contains("OUTPUT/voltage0")
                && !l.contains("iio:device3"),
            "{l}"
        );
    }
}

#[test]
fn low_rates_use_the_fpga_decimator() {
    let sh = Fake::pluto();
    let s = open_fake(&sh, 300e3).unwrap();
    assert_eq!(s.sample_rate(), 300e3);
    assert_eq!(
        Fake::get(&sh, "ad9361-phy/INPUT/voltage0/sampling_frequency"),
        "2400000"
    );
    assert_eq!(
        Fake::get(&sh, "cf-ad9361-lpc/INPUT/voltage0/sampling_frequency"),
        "300000"
    );
    assert_eq!(plan(1e6, false), (MIN_PHY_RATE, 1));
    assert_eq!(plan(100e3, true), (MIN_PHY_RATE, 8));
    assert_eq!(plan(f64::NAN, true), (2.4e6, 1));
    assert_eq!(plan(100e6, true), (MAX_PHY_RATE, 1));
}

#[test]
fn a_lost_radio_is_an_error_not_a_crash() {
    let sh = Fake::pluto();
    sh.lock().unwrap().die_after = Some(3);
    let mut s = open_fake(&sh, 2.4e6).unwrap();
    let mut buf = vec![Complex32::default(); 4096];
    let until = Instant::now() + Duration::from_secs(10);
    let err = loop {
        match s.read(&mut buf) {
            Err(e) => break e,
            Ok(_) if Instant::now() > until => panic!("no error"),
            Ok(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    assert!(
        matches!(err, Error::Device(ref m) if m.contains("closed")),
        "{err}"
    );
    let t = Instant::now();
    drop(s);
    assert!(t.elapsed() < Duration::from_secs(2));
}

#[test]
fn other_iio_devices_and_dead_hosts_are_refused() {
    let sh = Fake::pluto();
    sh.lock().unwrap().xml =
        r#"<context name="x"><device id="iio:device0" name="adm1177" /></context>"#.into();
    let e = open_fake(&sh, 2.4e6).err().unwrap();
    assert!(
        matches!(e, Error::Device(ref m) if m.contains("not a PlutoSDR")),
        "{e}"
    );
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let e = PlutoSource::open(&Args::parse(&format!("host=127.0.0.1:{port}")), 2.4e6)
        .err()
        .unwrap();
    assert!(
        matches!(e, Error::Device(ref m) if m.contains("cannot connect")),
        "{e}"
    );
    assert!(PlutoSource::open(&Args::parse("host=127.0.0.1:1,use=nonsense"), 2.4e6).is_err());
}

#[test]
fn arguments_pick_the_place() {
    let p = |a: &str, usb| place(&Args::parse(a), usb).unwrap();
    assert_eq!(
        p("", false),
        Place::Net {
            host: DEFAULT_HOST.into(),
            port: 30431
        }
    );
    assert_eq!(
        p("", true),
        Place::Usb {
            serial: None,
            fallback: true
        }
    );
    assert_eq!(
        p("serial=a1b2", false),
        Place::Usb {
            serial: Some("a1b2".into()),
            fallback: false
        }
    );
    assert_eq!(
        p("uri=ip:10.0.0.5", true),
        Place::Net {
            host: "10.0.0.5".into(),
            port: 30431
        }
    );
    assert_eq!(
        p("host=pluto.local:1234", true),
        Place::Net {
            host: "pluto.local".into(),
            port: 1234
        }
    );
    assert_eq!(
        p("uri=usb:1.2.5", false),
        Place::Usb {
            serial: None,
            fallback: false
        }
    );
    assert!(place(&Args::parse("host=x:y"), false).is_err());
    assert_eq!(numbers("[70000000 1 6000000000]"), vec![70e6, 1.0, 6e9]);
    assert_eq!(numbers("71.000000 dB"), vec![71.0]);
}

/// The libiio driver against the same fake server, where libiio 0.x is installed.
#[test]
fn libiio_driver_runs_where_libiio_is_installed() {
    if native::status().is_err() {
        eprintln!("libiio not installed: skipped");
        return;
    }
    let sh = Fake::pluto();
    let port = start(&sh);
    let mut s = PlutoSource::open(
        &Args::parse(&format!("uri=ip:127.0.0.1:{port},use=vendor")),
        2.4e6,
    )
    .unwrap();
    assert!(s.describe().contains("libiio"), "{}", s.describe());
    let v = read_some(&mut s, 50_000).unwrap();
    assert!(v.len() >= 50_000, "{}", v.len());
    assert_eq!(v[3], Complex32::new(100.0 / 2048.0, -200.0 / 2048.0));
    s.set_center_frequency(100e6).unwrap();
    assert_eq!(
        Fake::get(&sh, "ad9361-phy/OUTPUT/altvoltage0/frequency"),
        "100000000"
    );
    let t = Instant::now();
    drop(s);
    assert!(t.elapsed() < Duration::from_secs(4));
}
