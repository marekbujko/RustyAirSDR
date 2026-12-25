// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! DMR (ETSI TS 102 361): receiver, test signal and LRRP positions. The frame layer is `rusty_air_sdr_dmr`.

pub mod lrrp;
pub mod rx;
pub mod signal;

#[cfg(test)]
mod tests;

use rusty_air_sdr_core::{Complex32, Generator, ModeId, Param, Receiver, Result, RxOutput, RxStatus};

pub use rx::DmrReceiver;
pub use signal::{DmrGen, GenOptions};

pub const ID: ModeId = ModeId("dmr");

impl Receiver for DmrReceiver {
    fn mode(&self) -> ModeId {
        ID
    }
    fn process(&mut self, iq: &[Complex32], out: &mut RxOutput) {
        DmrReceiver::process(self, iq, out);
    }
    fn status(&self) -> RxStatus {
        DmrReceiver::status(self)
    }
    fn voice_active(&self) -> bool {
        DmrReceiver::voice_active(self)
    }
    fn flush(&mut self) -> RxOutput {
        DmrReceiver::flush(self)
    }
    fn reset(&mut self) {
        let (slot, group) = (self.want_slot, self.want_group);
        *self = DmrReceiver::new();
        self.want_slot = slot;
        self.want_group = group;
    }
    fn params(&self) -> Vec<Param> {
        DmrReceiver::params(self)
    }
    fn set_param(&mut self, key: &str, value: &str) -> Result<()> {
        DmrReceiver::set_param(self, key, value)
    }
}

pub fn receiver() -> Box<dyn Receiver> {
    Box::new(DmrReceiver::new())
}

pub fn generator() -> Box<dyn Generator> {
    Box::new(DmrGen::new(GenOptions::default()))
}
