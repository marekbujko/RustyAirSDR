// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Who transmits in the SimTX world, for the list in the top bar and the marks on the spectrum
//! (port of OnAir's `simtx_stations.cpp`): an anonymous control session to a SimTX game server
//! that asks for the station list with live sessions every few seconds (ListStations), on its own
//! thread. The app reads the latest list.

use super::conn::Conn;
use super::proto::{self, Kind, TxMark};
use crate::feed::lock;
use std::io::Write;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Default)]
struct State {
    marks: Vec<TxMark>,
    status: String,
    updated: Option<Instant>,
    sock: Option<TcpStream>,
}

/// Polls a server's station list on a thread; stops on drop.
#[derive(Default)]
pub struct StationPoller {
    st: Arc<Mutex<State>>,
    run: Arc<AtomicBool>,
    th: Option<JoinHandle<()>>,
    target: Option<(String, u16)>,
}

impl StationPoller {
    /// Starts polling `host:port` every `every` (3 s at least: the server asks for a few seconds
    /// between polls). `plain`: no TLS, a development server on this computer only.
    pub fn start(&mut self, host: &str, port: u16, every: Duration, plain: bool) {
        self.stop();
        self.run = Arc::new(AtomicBool::new(true));
        {
            let mut s = lock(&self.st);
            *s = State {
                status: format!("connecting to {host}"),
                ..State::default()
            };
        }
        let (st, run, host2) = (Arc::clone(&self.st), Arc::clone(&self.run), host.to_owned());
        let every = every.max(Duration::from_secs(3));
        self.th = std::thread::Builder::new()
            .name("rusty-air-sdr-simtx-list".into())
            .spawn(move || poll_loop(&st, &run, &host2, port, every, plain))
            .ok();
        self.target = Some((host.to_owned(), port));
    }

    pub fn stop(&mut self) {
        self.run.store(false, Ordering::Relaxed);
        if let Some(s) = lock(&self.st).sock.take() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        if let Some(t) = self.th.take() {
            let _ = t.join();
        }
        self.target = None;
    }

    /// The server polled now, if any.
    pub fn target(&self) -> Option<(&str, u16)> {
        self.target.as_ref().map(|(h, p)| (h.as_str(), *p))
    }

    pub fn running(&self) -> bool {
        self.th.is_some()
    }

    /// The transmitters of the latest list, by frequency.
    pub fn marks(&self) -> Vec<TxMark> {
        lock(&self.st).marks.clone()
    }

    /// "12 transmitters in SimTX", or why there is no list.
    pub fn status(&self) -> String {
        lock(&self.st).status.clone()
    }

    /// When the latest list came.
    pub fn updated(&self) -> Option<Instant> {
        lock(&self.st).updated
    }
}

impl Drop for StationPoller {
    fn drop(&mut self) {
        self.stop();
    }
}

fn sleep_for(run: &AtomicBool, d: Duration) {
    let until = Instant::now() + d;
    while run.load(Ordering::Relaxed) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn poll_loop(
    st: &Mutex<State>,
    run: &AtomicBool,
    host: &str,
    port: u16,
    every: Duration,
    plain: bool,
) {
    let set_status = |s: String| lock(st).status = s;
    let stop = || !run.load(Ordering::Relaxed);
    let mut backoff = Duration::from_secs(5);
    let mut req = 0i64;
    while run.load(Ordering::Relaxed) {
        let mut conn = match Conn::open(host, port, plain) {
            Ok(c) => c,
            Err(e) => {
                set_status(format!("no station list: {e}"));
                sleep_for(run, backoff);
                backoff = (backoff * 2).min(Duration::from_secs(120));
                continue;
            }
        };
        lock(st).sock = conn.socket();
        let mut fr = proto::Framer::default();
        let mut body = Vec::new();
        let mut hello = proto::preface().to_vec();
        hello.extend(proto::hello_frame(
            proto::Role::Control,
            proto::CLIENT_NAME,
            env!("CARGO_PKG_VERSION"),
            &[],
            proto::PROTOCOL_REVISION,
            "",
        ));
        let mut ok = conn.write_all(&hello).and_then(|()| conn.flush()).is_ok();
        let mut accepted = false;
        while ok && run.load(Ordering::Relaxed) && !accepted {
            ok = super::read_frame(
                &mut conn,
                &mut fr,
                &mut body,
                Duration::from_secs(15),
                &stop,
            )
            .is_ok();
            let Some(m) = ok.then(|| proto::parse_server_frame(&body)).flatten() else {
                ok = false;
                break;
            };
            if m.kind == Kind::Hello {
                if m.status != 1 {
                    set_status(format!(
                        "no station list: {}",
                        proto::hello_status_text(m.status)
                    ));
                    ok = false;
                    if m.status != 7 {
                        backoff = Duration::from_secs(120);
                    }
                } else {
                    accepted = true;
                }
            }
        }
        if accepted {
            backoff = Duration::from_secs(5);
        }
        while ok && run.load(Ordering::Relaxed) {
            req += 1;
            if conn
                .write_all(&proto::list_stations_frame(req, true))
                .and_then(|()| conn.flush())
                .is_err()
            {
                break;
            }
            loop {
                if super::read_frame(
                    &mut conn,
                    &mut fr,
                    &mut body,
                    Duration::from_secs(15),
                    &stop,
                )
                .is_err()
                {
                    ok = false;
                    break;
                }
                let Some(m) = proto::parse_server_frame(&body) else {
                    ok = false;
                    break;
                };
                if m.kind == Kind::Stations && m.request_id == req {
                    let marks = proto::tx_marks(&m.stations);
                    let n = marks.len();
                    let mut s = lock(st);
                    s.marks = marks;
                    s.status = format!(
                        "{n} {} in SimTX",
                        if n == 1 {
                            "transmitter"
                        } else {
                            "transmitters"
                        }
                    );
                    s.updated = Some(Instant::now());
                    break;
                }
                if m.kind == Kind::Error && m.request_id == req {
                    set_status(format!("no station list: {}", m.text));
                    break;
                }
            }
            if ok {
                sleep_for(run, every);
            }
        }
        conn.shutdown();
        lock(st).sock = None;
        if run.load(Ordering::Relaxed) {
            sleep_for(run, backoff);
        }
    }
}
