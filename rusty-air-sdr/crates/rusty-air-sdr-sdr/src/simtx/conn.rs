// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The connection to a SimTX game server (port of OnAir's `tls_stream.cpp` as SimTX uses it): TLS
//! (rustls, the Mozilla roots of webpki-roots) to the server, or plain TCP to a development server
//! on this computer only. Reads wait at most [`POLL`], so a reader can look at its stop flag.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Shutdown, TcpStream};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// How long a read waits before it returns WouldBlock.
pub const POLL: Duration = Duration::from_millis(100);
/// Time to connect and to finish the TLS handshake.
pub const CONNECT: Duration = Duration::from_secs(8);

/// An open connection.
pub enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

/// True for an address of this computer (where a plain connection is allowed).
pub fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|a| a.is_loopback())
}

// ring's provider is marked deprecated only for the post-quantum key exchange; it is the provider
// without C build tools (as in the update check and rusty-air-sdr-geo).
#[allow(deprecated)]
fn tls_config() -> Arc<rustls::ClientConfig> {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map(|b| b.with_root_certificates(roots).with_no_client_auth())
        .unwrap_or_else(|_| {
            // the ring provider has every default protocol version: never here
            rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("TLS 1.3 with ring")
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth()
        });
        Arc::new(cfg)
    })
    .clone()
}

impl Conn {
    /// Connects to `host:port`. `plain`: no TLS, only to this computer.
    pub fn open(host: &str, port: u16, plain: bool) -> Result<Conn, String> {
        if plain && !is_loopback(host) {
            return Err(format!(
                "a connection without TLS is only allowed to this computer, not to {host}"
            ));
        }
        let s = crate::net::connect(host.trim_matches(['[', ']']), port, CONNECT)?;
        let _ = s.set_write_timeout(Some(Duration::from_secs(4)));
        if plain {
            let _ = s.set_read_timeout(Some(POLL));
            return Ok(Conn::Plain(s));
        }
        let name =
            rustls::pki_types::ServerName::try_from(host.trim_matches(['[', ']']).to_owned())
                .map_err(|e| format!("{host} is not a server name: {e}"))?;
        let mut c =
            rustls::ClientConnection::new(tls_config(), name).map_err(|e| format!("TLS: {e}"))?;
        let mut s = s;
        let _ = s.set_read_timeout(Some(CONNECT));
        while c.is_handshaking() {
            c.complete_io(&mut s)
                .map_err(|e| format!("the TLS handshake with {host} failed: {e}"))?;
        }
        let _ = s.set_read_timeout(Some(POLL));
        Ok(Conn::Tls(Box::new(rustls::StreamOwned::new(c, s))))
    }

    /// A handle that can end the connection from another thread.
    pub fn socket(&self) -> Option<TcpStream> {
        match self {
            Conn::Plain(s) => s.try_clone().ok(),
            Conn::Tls(t) => t.sock.try_clone().ok(),
        }
    }

    pub fn set_read_timeout(&self, d: Duration) {
        let _ = match self {
            Conn::Plain(s) => s.set_read_timeout(Some(d)),
            Conn::Tls(t) => t.sock.set_read_timeout(Some(d)),
        };
    }

    pub fn shutdown(&mut self) {
        if let Conn::Tls(t) = self {
            t.conn.send_close_notify();
            let _ = t.conn.complete_io(&mut t.sock);
        }
        let _ = match self {
            Conn::Plain(s) => s.shutdown(Shutdown::Both),
            Conn::Tls(t) => t.sock.shutdown(Shutdown::Both),
        };
    }
}

impl Read for Conn {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(b),
            Conn::Tls(t) => t.read(b),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(b),
            Conn::Tls(t) => t.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(t) => t.flush(),
        }
    }
}

/// A read that found nothing yet (the poll timeout), as opposed to a failed one.
pub fn is_wait(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}
