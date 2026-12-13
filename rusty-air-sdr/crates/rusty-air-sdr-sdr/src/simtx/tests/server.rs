// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A fake SimTX game server on this computer (no TLS: the loopback development path) for the
//! receiver source and the station-list poller.

use super::super::proto::{self, Kind, Next};
use super::super::stations::StationPoller;
use super::super::*;
use super::{Pw, body_of, field, server_frame, start_refusal, unhex};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32};

/// A fake game server on this computer: hands each connection to `handler`.
struct Fake {
    port: u16,
    run: Arc<AtomicBool>,
    th: Option<std::thread::JoinHandle<()>>,
}

impl Fake {
    fn start(handler: impl Fn(&mut TcpStream, &AtomicBool) + Send + 'static) -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let port = l.local_addr().unwrap().port();
        let run = Arc::new(AtomicBool::new(true));
        let r2 = Arc::clone(&run);
        let th = std::thread::spawn(move || {
            while r2.load(Ordering::Relaxed) {
                match l.accept() {
                    Ok((mut c, _)) => {
                        c.set_nonblocking(false).unwrap();
                        c.set_read_timeout(Some(Duration::from_millis(200)))
                            .unwrap();
                        handler(&mut c, &r2);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        });
        Fake {
            port,
            run,
            th: Some(th),
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.run.store(false, Ordering::Relaxed);
        if let Some(t) = self.th.take() {
            let _ = t.join();
        }
    }
}

/// The next client frame within `ms` (None: closed or time out).
fn client_frame(
    c: &mut TcpStream,
    fr: &mut proto::Framer,
    run: &AtomicBool,
    ms: u64,
) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    let mut b = [0u8; 4096];
    let until = Instant::now() + Duration::from_millis(ms);
    while run.load(Ordering::Relaxed) && Instant::now() < until {
        if fr.next(&mut body) == Next::Frame {
            return Some(body);
        }
        match c.read(&mut b) {
            Ok(0) => return None,
            Ok(n) => fr.feed(&b[..n]),
            Err(_) => {}
        }
    }
    None
}

#[derive(Default)]
struct Seen {
    preface: Vec<u8>,
    hello: Vec<u8>,
    start: Vec<u8>,
    retune: Vec<u8>,
}

#[test]
fn receiver_session() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = Arc::clone(&seen);
    let srv = Fake::start(move |c, run| {
        let mut pre = [0u8; 8];
        if c.read_exact(&mut pre).is_err() {
            return;
        }
        let mut fr = proto::Framer::default();
        let Some(hello) = client_frame(c, &mut fr, run, 5000) else {
            return;
        };
        let Some(start) = client_frame(c, &mut fr, run, 5000) else {
            return;
        };
        let no = start_refusal(&start);
        {
            let mut g = lock(&s2);
            g.preface = pre.to_vec();
            g.hello = hello;
            g.start = start;
        }
        if !no.is_empty() {
            let mut f = server_frame(1, &Pw::default().u(1, 1));
            f.extend(server_frame(10, &Pw::default().u(1, 2).str(2, no).u(3, 1)));
            let _ = c.write_all(&f);
            return;
        }
        let mut out = server_frame(1, &Pw::default().u(1, 1));
        out.extend(server_frame(10, &Pw::default().u(1, 1).dbl(6, 7.1e6)));
        out.extend(server_frame(
            11,
            &Pw::default().u(1, 48000).dbl(2, 7.1e6).u(3, 1920),
        ));
        let _ = c.write_all(&out);
        let iq: Vec<u8> = (0..1920).flat_map(|_| unhex("40 00 C0 00")).collect(); // 0.25, -0.25 at scale 0.5
        let mut seq = 0;
        c.set_read_timeout(Some(Duration::from_millis(40))).unwrap();
        while run.load(Ordering::Relaxed) {
            seq += 1;
            let blk = server_frame(12, &Pw::default().flt(1, 0.5).bytes(2, &iq).f64(5, seq));
            if c.write_all(&blk).is_err() {
                break;
            }
            let mut b = [0u8; 512];
            match c.read(&mut b) {
                Ok(0) => break,
                Ok(n) => {
                    fr.feed(&b[..n]);
                    let mut body = Vec::new();
                    while fr.next(&mut body) == Next::Frame {
                        lock(&s2).retune = body.clone();
                    }
                }
                Err(_) => {}
            }
        }
    });
    let args = Args::parse(&format!(
        "host=127.0.0.1:{},plain=1,call=LY0TEST,lat=54.7,lon=25.3,freq=7.1e6",
        srv.port
    ));
    let mut src = SimTxSource::open(&args, 48000.0).expect("the fake server takes the receiver");
    assert!((src.sample_rate() - 48000.0).abs() < 1.0);
    {
        let g = lock(&seen);
        assert_eq!(g.preface, proto::preface());
        assert_eq!(
            g.hello,
            body_of(&proto::hello_frame(
                proto::Role::Receiver,
                proto::CLIENT_NAME,
                VERSION,
                &[],
                proto::PROTOCOL_REVISION,
                ""
            ))
        );
        let rs = proto::ReceiverStart {
            callsign: "LY0TEST".into(),
            lat_deg: 54.7,
            lon_deg: 25.3,
            center_hz: 7.1e6,
            sample_rate: 48000,
            bandwidth_hz: 48000.0,
            ..Default::default()
        };
        assert_eq!(g.start, body_of(&proto::receiver_start_frame(&rs)));
    }
    let mut buf = vec![Complex32::default(); 4000];
    let mut got = 0;
    for _ in 0..300 {
        if got >= buf.len() {
            break;
        }
        got += src.read(&mut buf[got..]).unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(got, buf.len());
    assert!(
        buf.iter()
            .all(|z| (z.re - 0.25).abs() < 1e-3 && (z.im + 0.25).abs() < 1e-3)
    );
    src.set_center_frequency(7.2e6).unwrap();
    let mut retuned = false;
    for _ in 0..300 {
        retuned = !lock(&seen).retune.is_empty();
        if retuned {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(retuned, "the retune reached the server");
    assert_eq!(lock(&seen).retune, body_of(&proto::retune_frame(7.2e6, 1)));
    assert!(src.describe().contains("nothing is transmitted"));
    drop(src);
}

#[test]
fn refused_session_says_why() {
    let srv = Fake::start(|c, run| {
        let mut pre = [0u8; 8];
        if c.read_exact(&mut pre).is_err() {
            return;
        }
        let mut fr = proto::Framer::default();
        if client_frame(c, &mut fr, run, 5000).is_none() {
            return;
        }
        let _ = c.write_all(&server_frame(
            1,
            &Pw::default().u(1, 6).str(2, "receivers are closed"),
        ));
    });
    let e = SimTxSource::open(
        &Args::parse(&format!("host=127.0.0.1:{},plain=1", srv.port)),
        48000.0,
    )
    .err()
    .expect("refused");
    let t = e.to_string();
    assert!(
        t.contains("not allowed") && t.contains("receivers are closed"),
        "{t}"
    );
    // no plain connection to another computer
    let e = SimTxSource::open(&Args::parse("host=192.0.2.1:5556,plain=1"), 48000.0)
        .err()
        .expect("refused");
    assert!(e.to_string().contains("only allowed"), "{e}");
    // an antenna SimTX does not have
    assert!(
        SimTxSource::open(
            &Args::parse("host=127.0.0.1:1,plain=1,antenna=dish"),
            48000.0
        )
        .is_err()
    );
}

/// One TX and one RX session at a station, and an ad-hoc TX.
fn station_list_frame(req: u64) -> Vec<u8> {
    let gp = Pw::default().dbl(1, 54.7).dbl(2, 25.3);
    let core = Pw::default()
        .u(3, 1)
        .str(4, "Hill site")
        .str(5, "LY1ABC")
        .msg(8, &gp);
    let tx = Pw::default()
        .u(2, 1)
        .str(4, "LY1ABC")
        .dbl(5, 7_074_000.0)
        .str(6, "FT8")
        .flt(7, 50.0)
        .flt(8, 2500.0);
    let rx = Pw::default().u(2, 2).str(4, "LY1ABC").dbl(5, 7_100_000.0);
    let st = Pw::default().msg(1, &core).msg(2, &tx).msg(2, &rx);
    let ah = Pw::default()
        .u(2, 1)
        .str(4, "N0CALL")
        .dbl(5, 3_573_000.0)
        .str(6, "USB");
    let st2 = Pw::default().msg(1, &Pw::default().u(3, 2)).msg(2, &ah);
    let sl = Pw::default()
        .u(1, req)
        .u(2, 1_793_000_000_000)
        .msg(3, &st)
        .msg(3, &st2);
    server_frame(30, &sl)
}

#[test]
fn station_list_marks() {
    let body = body_of(&station_list_frame(7));
    let m = proto::parse_server_frame(&body).unwrap();
    assert_eq!(
        (m.kind, m.request_id, m.stations.len()),
        (Kind::Stations, 7, 2)
    );
    let marks = proto::tx_marks(&m.stations);
    assert_eq!(marks.len(), 2, "the RX session is not a transmitter");
    assert_eq!(
        (
            marks[0].frequency_hz,
            marks[0].callsign.as_str(),
            marks[0].modulation.as_str()
        ),
        (3_573_000.0, "N0CALL", "USB")
    );
    assert_eq!(
        (
            marks[1].callsign.as_str(),
            marks[1].station.as_str(),
            marks[1].power_w
        ),
        ("LY1ABC", "Hill site", 50.0)
    );
    assert_eq!(
        marks[1].pos,
        Some((54.7, 25.3)),
        "the station's place when the session has none"
    );

    let role = Arc::new(AtomicU32::new(0));
    let lists = Arc::new(AtomicI64::new(0));
    let (r2, l2) = (Arc::clone(&role), Arc::clone(&lists));
    let srv = Fake::start(move |c, run| {
        let mut pre = [0u8; 8];
        if c.read_exact(&mut pre).is_err() {
            return;
        }
        let mut fr = proto::Framer::default();
        let Some(hello) = client_frame(c, &mut fr, run, 5000) else {
            return;
        };
        let (h, _) = field(&hello, 1).unwrap_or_default();
        r2.store(field(&h, 1).map_or(0, |x| x.1 as u32), Ordering::Relaxed);
        let _ = c.write_all(&server_frame(1, &Pw::default().u(1, 1)));
        while let Some(body) = client_frame(c, &mut fr, run, 20000) {
            let Some((ls, _)) = field(&body, 30) else {
                continue;
            };
            let req = field(&ls, 1).map_or(0, |x| x.1);
            l2.fetch_add(1, Ordering::Relaxed);
            let _ = c.write_all(&station_list_frame(req));
        }
    });
    let mut p = StationPoller::default();
    p.start("127.0.0.1", srv.port, Duration::from_secs(3), true);
    let mut n = 0;
    for _ in 0..500 {
        n = p.marks().len();
        if n > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(n, 2);
    assert_eq!(role.load(Ordering::Relaxed), proto::Role::Control as u32);
    assert!(p.status().starts_with("2 transmitters"), "{}", p.status());
    assert!(lists.load(Ordering::Relaxed) >= 1);
    p.stop();
    assert!(!p.running());
}

/// TLS to a real server (network needed): `SIMTX_TLS_HOST=host:port`, github.com:443 by default.
#[test]
#[ignore]
fn tls_handshake() {
    let hp = std::env::var("SIMTX_TLS_HOST").unwrap_or_else(|_| "github.com:443".into());
    let (h, p) = hp.rsplit_once(':').unwrap();
    let mut c = conn::Conn::open(h, p.parse().unwrap(), false).expect("TLS handshake");
    c.shutdown();
}
