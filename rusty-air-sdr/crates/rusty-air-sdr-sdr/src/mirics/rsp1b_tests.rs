// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

use super::rsp1b::*;
use super::tests::regs;
use super::*;
use crate::feed::lock;
use crate::usb::fake::{ChanStream, Log, Req, log_of};
use std::sync::mpsc;

/// A bridge that answers reads: the SPI master is always done, and the
/// tuner's readback carries IF filter code 19.
struct ReadingBridge(Log);

impl Control for ReadingBridge {
    fn vendor_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        len: usize,
    ) -> std::result::Result<Vec<u8>, String> {
        lock(&self.0).push(Req {
            dir_in: true,
            request,
            value,
            index,
            data: Vec::new(),
        });
        Ok(match index {
            0x14 => vec![0x30, 0, 0, 0],
            0x10 => 0x0c00_0013u32.to_le_bytes().to_vec(),
            _ => vec![0; len],
        })
    }
    fn vendor_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
    ) -> std::result::Result<(), String> {
        super::tests::FakeBridge(self.0.clone()).vendor_out(request, value, index, data)
    }
}

/// The expander register writes in a log: (register, value).
fn expander(l: &[Req]) -> Vec<(u8, u8)> {
    let r = regs(l);
    r.windows(2)
        .filter(|p| p[1].reg == 0x0d && p[0].reg == 0x0c)
        .map(|p| ((p[1].value & 0xff) as u8, (p[0].value >> 8) as u8))
        .collect()
}

/// The IODIR word the expander ends on.
fn iodir(e: &[(u8, u8)], mut w: u16) -> u16 {
    for &(reg, v) in e {
        match reg {
            0 => w = (w & 0xff00) | u16::from(v),
            1 => w = (w & 0x00ff) | u16::from(v) << 8,
            _ => {}
        }
    }
    w
}

fn open(args: &str) -> (MiricsSource, Log, mpsc::Sender<Vec<u8>>) {
    let log: Log = Default::default();
    let (tx, rx) = mpsc::channel();
    let cfg = Config::from_args(&Args::parse(args), 2e6, Flavour::Rsp1b).unwrap();
    let src = MiricsSource::start(
        Box::new(ReadingBridge(log.clone())),
        Box::new(ChanStream(rx)),
        "SDRplay RSP1B".into(),
        cfg,
    )
    .unwrap();
    (src, log, tx)
}

#[test]
fn plan_and_low_side_rows() {
    // every row lands on its frequency; 255-420 MHz goes low side
    for f in [
        0.2e6, 7.1e6, 14.2e6, 50.3e6, 98e6, 145.5e6, 252e6, 270e6, 300.1e6, 392.775e6, 410e6,
        433.92e6, 1296.001e6,
    ] {
        let t = tune_regs(f, 1_536_000, Flavour::Rsp1b);
        assert!((t.tuned_hz - f).abs() < 2.0, "{f} -> {}", t.tuned_hz);
        assert_eq!(t.writes[0], w(8, GPIO));
    }
    let t = tune_regs(392.775e6, 0, Flavour::Rsp1b);
    assert_eq!((t.band, t.xsel, t.expander), (Band::Am, 0, 0x3c5f));
    assert_eq!(tune_regs(410e6, 0, Flavour::Rsp1b).expander, 0x3e5f);
    assert_eq!((t.reg0 >> 17) & 7, 0);
    assert_eq!(tune_regs(260e6, 0, Flavour::Rsp1b).xsel, 1);
    assert_eq!(tune_regs(145e6, 0, Flavour::Rsp1b).xsel, 2);
    assert_eq!(tune_regs(145e6, 0, Flavour::Rsp1b).expander, 0x7fdf);
    assert_eq!(tune_regs(145e6, 0, Flavour::Rsp1).expander, 0);
    assert_eq!(dc_word(2), w(9, 6 | 0x1f << 4 | 0x800 << 10));
    assert_eq!(filter_hold(true, Some(19)), w(9, 13 | (1 | 19 << 1) << 4));
    assert_eq!(filter_hold(false, Some(19)), w(9, 13));
}

#[test]
fn front_end_words() {
    let mut fe = FrontEnd::default();
    // amplifier off by default: its bypass released
    assert_eq!(fe.word(0x7fdf), 0x7fff);
    fe.amp = true;
    assert_eq!(fe.word(0x7fdf), 0x7fdf);
    fe.bias = true;
    fe.fm_notch = true;
    fe.dab_notch = true;
    fe.att = 13;
    assert_eq!(
        fe.word(0x7fdf),
        0x7fdf & !(A1_BIAS | A4_FM_NOTCH | A6_DAB_NOTCH | 1 << 11)
    );
    assert_eq!(fe.word(0), 0);
    assert_eq!(pad_for(5.0), 6);
    assert_eq!(pad_for(16.5), 19);
    assert_eq!(pad_for(-3.0), 0);
}

#[test]
fn rsp1b_start_switches_and_close() {
    let (mut src, log, _tx) = open("rate=2M,freq=392.775M,gain=50");
    let l = log_of(&log);
    assert_eq!(l.last().unwrap().request, REQ_START);
    // register 8 never leaves the expander board's word (MISO an input)
    assert!(
        regs(&l)
            .iter()
            .filter(|x| x.reg == 8)
            .all(|x| x.value == GPIO || x.value == GPIO & !(1 << 11))
    );
    // the filter code was read on a normal band and is held on the low side row
    assert_eq!(src.fe.filter_cal, Some(19));
    assert!(regs(&l).contains(&filter_hold(true, Some(19))));
    // the expander set up, then on the 300-380 filter (380-420 from 403 MHz) with the amplifier bypassed
    let e = expander(&l);
    assert!(e.len() >= 16, "{e:?}");
    assert_eq!(iodir(&e, 0), 0x3c5f | A5_AMP);
    let st = src.gain_stages();
    assert_eq!(st.last().unwrap().key, "mirics.pad");
    assert!(src.controls().amp && src.controls().bias_tee);
    // the user's amplifier switch: one byte of the expander changes
    lock(&log).clear();
    src.set_amp(true).unwrap();
    let e = expander(&log_of(&log));
    assert_eq!(e, [(0, 0x5f)]);
    // a pad: the other byte
    lock(&log).clear();
    src.set_gain_stage("mirics.pad", -13.0).unwrap();
    assert_eq!(expander(&log_of(&log)), [(1, 0x34)]);
    assert_eq!(src.gain_stages().last().unwrap().value, -13.0);
    // a retune to another path
    lock(&log).clear();
    src.set_center_frequency(145e6).unwrap();
    assert_eq!(iodir(&expander(&log_of(&log)), 0x345f), 0x7fdf & !(1 << 11));
    // closing lets go of the amplifier, bias-T, notches and pads
    lock(&log).clear();
    drop(src);
    let e = expander(&log_of(&log));
    let off = iodir(&e, 0x7fdf & !(1 << 11));
    assert_eq!(
        off & (A1_BIAS | A4_FM_NOTCH | A5_AMP | A6_DAB_NOTCH | 7 << 10),
        A1_BIAS | A4_FM_NOTCH | A5_AMP | A6_DAB_NOTCH | 7 << 10
    );
}

#[test]
fn amp_from_args_only_and_not_on_rsp1() {
    let (src, log, _tx) = open("freq=100M,amp=on");
    assert_eq!(iodir(&expander(&log_of(&log)), 0), 0xbfdf);
    drop(src);
    let log: Log = Default::default();
    let (_tx, rx) = mpsc::channel();
    let cfg = Config::from_args(&Args::parse("freq=100M"), 2e6, Flavour::Rsp1).unwrap();
    let mut s = MiricsSource::start(
        Box::new(ReadingBridge(log.clone())),
        Box::new(ChanStream(rx)),
        "SDRplay RSP1".into(),
        cfg,
    )
    .unwrap();
    assert!(s.set_amp(true).is_err());
    assert!(!s.controls().amp);
    assert!(expander(&log_of(&log)).is_empty());
    assert_eq!(s.gain_stages().len(), 3);
}

#[test]
fn notch_switches_from_radio_settings() {
    use rusty_air_sdr_core::RadioSettings;
    let (mut src, log, _tx) = open("freq=100M");
    let c = src.controls();
    assert!(c.fm_notch && c.dab_notch);
    let start = iodir(&expander(&log_of(&log)), 0);
    assert_eq!(
        start & (A4_FM_NOTCH | A6_DAB_NOTCH),
        A4_FM_NOTCH | A6_DAB_NOTCH
    );
    // the FM notch on: its pin pulled low, nothing else moves
    lock(&log).clear();
    let mut r = RadioSettings {
        fm_notch: true,
        ..Default::default()
    };
    src.apply_radio_settings(&r).unwrap();
    let now = iodir(&expander(&log_of(&log)), start);
    assert_eq!(now, start & !A4_FM_NOTCH);
    // the same settings again send nothing
    lock(&log).clear();
    src.apply_radio_settings(&r).unwrap();
    assert!(log_of(&log).is_empty());
    // DAB on, FM off
    (r.fm_notch, r.dab_notch) = (false, true);
    src.apply_radio_settings(&r).unwrap();
    assert!(src.fe.dab_notch && !src.fe.fm_notch);
    drop(src);
    // `fmnotch=on` keeps the FM notch whatever the switch says
    let (mut src, _log, _tx) = open("freq=100M,fmnotch=on");
    src.apply_radio_settings(&RadioSettings::default()).unwrap();
    assert!(src.fe.fm_notch);
}
