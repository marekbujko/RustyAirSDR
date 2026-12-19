// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Adapted from nrsc5 (GPL-3.0, Theori, Clayton Smith and contributors, https://github.com/theori-io/nrsc5): the elastic buffer of
// src/output.c (output_align, output_push, output_advance) and the packet numbering of src/frame.c (calc_avg_packets).

//! The audio packets of each program put back in order (nrsc5's elastic buffer): every PDU says where its packets belong (sequence
//! number, the PDU number and the latency); a packet cut by a PDU boundary is joined from its two halves; once per L1 block the next
//! packets are taken out, two per block on FM and four on AM, or a gap where a packet is missing or failed its CRC.

use super::*;

/// Slots of the elastic buffer.
pub(super) const ELASTIC_LEN: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Shape {
    #[default]
    None,
    /// The first part of a packet that goes on in the next PDU.
    HalfFront,
    /// The rest of a packet begun in the last PDU.
    HalfBack,
    Full,
}

#[derive(Clone, Debug, Default)]
struct Slot {
    data: Vec<u8>,
    shape: Shape,
    crc_bad: bool,
}

/// The elastic buffer of stream 0 of one program.
#[derive(Clone, Debug)]
pub(super) struct Elastic {
    slots: Vec<Slot>,
    offset: Option<usize>,
}

impl Default for Elastic {
    fn default() -> Self {
        Elastic {
            slots: vec![Slot::default(); ELASTIC_LEN],
            offset: None,
        }
    }
}

/// One audio packet slot taken out of the elastic buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioPacket {
    /// HD1 is 0.
    pub program: i32,
    /// The HDC packet (without its CRC byte); `None` when it is missing, cut or failed its CRC.
    pub data: Option<Vec<u8>>,
}

/// nrsc5 calc_avg_packets(): packets per PDU on average, by codec mode and stream.
pub(super) fn avg_packets(codec: i32, stream: i32) -> usize {
    match codec {
        1..=3 if stream == 0 => 4,
        10 if stream != 0 => 4,
        13 => 4,
        _ => 32,
    }
}

impl L2Decoder {
    /// nrsc5 output_align(): where stream 0 of `program` is taken out next.
    pub(super) fn audio_align(&mut self, program: i32, offset: usize) {
        self.elastic.entry(program).or_default().offset = Some(offset % ELASTIC_LEN);
    }

    /// nrsc5 output_push(): one packet (or half of one) of stream 0.
    pub(super) fn audio_push(
        &mut self,
        program: i32,
        seq: usize,
        data: &[u8],
        shape: Shape,
        crc_bad: bool,
    ) {
        let e = self.elastic.entry(program).or_default();
        let s = &mut e.slots[seq % ELASTIC_LEN];
        if shape == Shape::HalfBack && s.shape == Shape::HalfFront {
            s.crc_bad |= crc_bad;
            s.shape = Shape::Full;
            if s.crc_bad {
                s.data.clear();
            } else {
                s.data.extend_from_slice(data);
            }
        } else {
            if shape == Shape::HalfBack {
                return;
            }
            s.crc_bad = crc_bad;
            s.shape = shape;
            s.data.clear();
            if !crc_bad {
                s.data.extend_from_slice(data);
            }
        }
    }

    /// nrsc5 output_advance(): once per L1 block, `frames` packets of every program (2 on FM, 4 on AM) into [`Self::audio`].
    pub fn audio_advance(&mut self, frames: usize) {
        for (&program, e) in self.elastic.iter_mut() {
            let Some(mut at) = e.offset else { continue };
            for _ in 0..frames {
                let s = &mut e.slots[at];
                let data =
                    (s.shape == Shape::Full && !s.crc_bad).then(|| std::mem::take(&mut s.data));
                *s = Slot {
                    data: std::mem::take(&mut s.data),
                    ..Default::default()
                };
                s.data.clear();
                if self.audio.len() < 4096 {
                    self.audio.push(AudioPacket { program, data });
                }
                at = (at + 1) % ELASTIC_LEN;
            }
            e.offset = Some(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::l2enc::{AudioPduSpec, audio_pdu};
    use super::*;

    fn pdu(seq: i32, pdu_seq: i32, data: Vec<Vec<u8>>, pfirst: bool, plast: bool) -> Vec<u8> {
        let s = AudioPduSpec {
            codec_mode: 1,
            program: 1,
            pdu_seq,
            latency: 2,
            seq,
            packet_bytes: data.iter().map(|d| d.len()).collect(),
            psd_room: 8,
            data,
            pfirst,
            plast,
            ..Default::default()
        };
        let mut o = audio_pdu(&s, &mut Vec::new());
        o.resize(600, 0);
        o
    }

    /// Packets come out in order, a packet cut by a PDU boundary is joined, one with a bad CRC is a gap.
    #[test]
    fn elastic_buffer_orders_and_joins() {
        let p: Vec<Vec<u8>> = (0..9u8)
            .map(|k| (0..40 + k).map(|i| i.wrapping_mul(7) ^ k).collect())
            .collect();
        let mut l2 = L2Decoder::new();
        // PDU 0: P0 P1 P2 and the first 15 bytes of P3
        let mut a = pdu(
            0,
            0,
            vec![
                p[0].clone(),
                p[1].clone(),
                p[2].clone(),
                p[3][..15].to_vec(),
            ],
            false,
            true,
        );
        l2.frame_process(&mut a, 0, PCI_AUDIO);
        l2.audio_advance(4);
        assert!(l2.audio.iter().all(|x| x.program == 1 && x.data.is_none()));
        l2.audio.clear();
        // PDU 1: the rest of P3, P4, P5 (its CRC broken below), P6
        let mut b = pdu(
            4,
            1,
            vec![
                p[3][15..].to_vec(),
                p[4].clone(),
                p[5].clone(),
                p[6].clone(),
            ],
            true,
            false,
        );
        let n = b.len();
        let at = b[..n]
            .windows(p[5].len())
            .rposition(|w| w == p[5].as_slice())
            .unwrap();
        b[at] ^= 1;
        l2.frame_process(&mut b, 0, PCI_AUDIO);
        l2.audio_advance(4);
        let got: Vec<Option<Vec<u8>>> = l2.audio.drain(..).map(|x| x.data).collect();
        assert_eq!(
            got,
            vec![
                Some(p[0].clone()),
                Some(p[1].clone()),
                Some(p[2].clone()),
                Some(p[3].clone())
            ]
        );
        l2.audio_advance(4);
        let got: Vec<Option<Vec<u8>>> = l2.audio.drain(..).map(|x| x.data).collect();
        assert_eq!(
            got,
            vec![Some(p[4].clone()), None, Some(p[6].clone()), None]
        );
    }
}
