// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! AC-4 sound (DVB: sync frames in PES; ATSC 3.0: the remux sends the MP4 samples as sync frames too): frames cut by
//! `rusty_air_sdr_ac4::input::SyncSplitter`, decoded by the Rust port of libac4dec and rendered to stereo by its own
//! downmix (the stream's custom downmix coefficients, else Lo/Ro), loudness normalised to -24 dB with the stream's DRC.

use rusty_air_sdr_ac4::decoder::{Config, Decoder, Frame, LAYOUT_2_0, Status};
use rusty_air_sdr_ac4::input::SyncSplitter;
use std::collections::VecDeque;

/// Frames of delay in the decoder (its rules look ahead: sequence counter, TOC changes, the output guard's level
/// check). The decoder's minimum is 8; 12 is about 0.4 s and gives the guard ten frames after each one it judges.
pub(super) const LOOKAHEAD: i32 = 12;
/// Programme loudness the sound is normalised to (dB, ATSC A/85 and EBU R 128 use -24 / -23).
pub(super) const TARGET_LEVEL: f64 = -24.0;

pub(super) struct Ac4 {
    split: SyncSplitter,
    dec: Decoder,
    out: Frame,
    /// frames fed to the decoder
    fed: i64,
    /// (frame index, PTS) of the frames that started a PES packet with a PTS
    pts: VecDeque<(i64, f64)>,
    pending_pts: Option<f64>,
}

impl Ac4 {
    pub(super) fn new() -> Ac4 {
        let cfg = Config {
            layout: LAYOUT_2_0,
            loudness: true,
            target_level: TARGET_LEVEL,
            lookahead: LOOKAHEAD,
            ..Default::default()
        };
        Ac4 {
            split: SyncSplitter::new(),
            dec: Decoder::new(&cfg).expect("AC-4 decoder config"),
            out: Frame::default(),
            fed: 0,
            pts: VecDeque::new(),
            pending_pts: None,
        }
    }

    /// Data was lost: drop the partial frame (the decoder sees the gap in the sequence counter).
    pub(super) fn loss(&mut self) {
        self.split.loss();
    }

    /// Elementary stream bytes of one PES packet; `emit` gets each output frame (stereo, full scale 1.0) with its PTS.
    pub(super) fn push(
        &mut self,
        es: &[u8],
        pts: Option<f64>,
        mut emit: impl FnMut(&Frame, Option<f64>),
    ) {
        if pts.is_some() {
            self.pending_pts = pts;
        }
        let Ac4 {
            split,
            dec,
            out,
            fed,
            pts: q,
            pending_pts,
        } = self;
        split.push(es, |f| {
            if let Some(p) = pending_pts.take() {
                q.push_back((*fed, p));
                if q.len() > 4096 {
                    q.pop_front();
                }
            }
            *fed += 1;
            if dec.decode_frame(f, out) {
                while q.front().is_some_and(|&(i, _)| i < out.index) {
                    q.pop_front();
                }
                let p = q.front().filter(|&&(i, _)| i == out.index).map(|&(_, p)| p);
                emit(out, p);
            }
        });
    }
}

/// Was the frame decoded as sent?
pub(super) fn frame_ok(f: &Frame) -> bool {
    f.status == Status::Ok
}
