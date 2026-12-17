// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The network servers (KiwiSDR, OpenWebRX ...) that the Source section
//! remembers: the last used and the user's favourites.

use crate::settings::{SourceForm, SourceType};
use serde::{Deserialize, Serialize};

/// A network server the user opened or starred.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SavedServer {
    /// Driver key ("kiwisdr", "openwebrx" ...).
    pub driver: String,
    /// Its arguments ("host=kiwi.example.org:8073").
    pub args: String,
    /// A favourite: kept however many other servers are used after it.
    pub favourite: bool,
}

/// How many servers of one driver that are not favourites are kept.
pub const RECENT_SERVERS: usize = 12;

impl SourceForm {
    /// The saved servers of `driver`: the favourites first, then the
    /// others, each group with the last used first.
    pub fn servers_of<'a>(&'a self, driver: &'a str) -> impl Iterator<Item = &'a SavedServer> + 'a {
        let of = move |fav: bool| self.servers.iter().filter(move |v| v.driver == driver && v.favourite == fav);
        of(true).chain(of(false))
    }

    /// Put the server now in the form (a network radio with an address) at
    /// the top of the saved servers. A favourite stays one; only the last
    /// [`RECENT_SERVERS`] other servers of a driver are kept.
    pub fn remember_server(&mut self, network: impl Fn(&str) -> bool) {
        let (driver, args) = (self.device_driver.trim(), self.device_args.trim());
        if self.kind != SourceType::Device || args.is_empty() || !network(driver) {
            return;
        }
        let favourite = match self.servers.iter().position(|v| v.driver == driver && v.args.trim() == args) {
            Some(i) => self.servers.remove(i).favourite,
            None => false,
        };
        self.servers.insert(0, SavedServer { driver: driver.to_owned(), args: args.to_owned(), favourite });
        let mut kept = 0;
        let driver = driver.to_owned();
        self.servers.retain(|v| {
            if v.driver != driver || v.favourite {
                return true;
            }
            kept += 1;
            kept <= RECENT_SERVERS
        });
    }

    /// Make a server a favourite or not of `driver` (saved when it was not yet).
    pub fn set_favourite(&mut self, driver: &str, args: &str, favourite: bool) {
        let args = args.trim();
        if args.is_empty() {
            return;
        }
        match self.servers.iter_mut().find(|v| v.driver == driver && v.args.trim() == args) {
            Some(v) => v.favourite = favourite,
            None if favourite => self.servers.insert(0, SavedServer { driver: driver.to_owned(), args: args.to_owned(), favourite }),
            None => {}
        }
    }

    /// Remove a saved server.
    pub fn forget_server(&mut self, driver: &str, args: &str) {
        self.servers.retain(|v| !(v.driver == driver && v.args.trim() == args.trim()));
    }
}
