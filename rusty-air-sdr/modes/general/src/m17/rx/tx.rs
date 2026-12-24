// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Transmissions: LSF, stream and packet frames and voice.

use super::*;

impl M17Rx {
    pub(super) fn begin_tx(&mut self, packet: bool, s: i64) {
        if self.tx_on {
            self.end_tx();
        }
        self.tx_on = true;
        self.lsf_known = false;
        self.type_known = false;
        self.typ = 0;
        self.lich_mask = 0;
        self.text_blocks = [[b' '; 13]; 4];
        self.text_got = 0;
        self.pkt.clear();
        self.pkt_next = 0;
        self.last_fn_seen = -1;
        self.c2 = None;
        self.tx = Tx {
            packet,
            start: s,
            ..Tx::default()
        };
    }

    pub(super) fn end_tx(&mut self) {
        if !self.tx_on {
            return;
        }
        self.tx_on = false;
        self.polarity = 0;
        let t = std::mem::take(&mut self.tx);
        if t.done || (!t.told && t.src.is_empty() && t.frames == 0) {
            return;
        }
        let mut sum = format!(
            "{} -> {}, {}",
            if t.src.is_empty() { "?" } else { &t.src },
            if t.dst.is_empty() { "?" } else { &t.dst },
            if t.packet {
                "packet lost"
            } else if t.typ.is_empty() {
                "stream"
            } else {
                &t.typ
            }
        );
        if let Some(c) = t.can {
            sum += &format!(", CAN {c}");
        }
        if !t.enc.is_empty() {
            sum += &format!(", encrypted ({})", t.enc);
        }
        if !t.text.is_empty() {
            sum += &format!(": {}", t.text);
        }
        let mut d = Decode::new(ID, sum)
            .field("src", &t.src)
            .field("dst", &t.dst)
            .field("type", &t.typ)
            .field("encrypted", if t.enc.is_empty() { "no" } else { "yes" })
            .field("frames", t.frames)
            .field("bad_frames", t.bad_frames)
            .field("duration_s", format!("{:.2}", t.dur_s))
            .field(
                "ber_pct",
                format!(
                    "{:.2}",
                    if t.bits > 0 {
                        100.0 * t.corr as f64 / t.bits as f64
                    } else {
                        0.0
                    }
                ),
            );
        if t.packet {
            d = d.field("kind", "data");
        }
        if let Some(c) = t.can {
            d = d.field("can", c);
        }
        if !t.enc.is_empty() {
            d = d.field("encryption", &t.enc);
        }
        if !t.text.is_empty() {
            d = d.field("text", &t.text);
        }
        if !t.data.is_empty() {
            d = d.field("data", &t.data);
        }
        if !t.ext1.is_empty() {
            d = d.field("ext1", &t.ext1);
        }
        if !t.ext2.is_empty() {
            d = d.field("ext2", &t.ext2);
        }
        if t.lsf_from_lich {
            d = d.field("lsf", "from the LICH (late entry)");
        }
        if t.voice {
            d = d.field("voice", "Codec 2");
        }
        if let Some(g) = t.gnss {
            d = d
                .field("station", p::station_text(g.station))
                .at(g.lat, g.lon);
            if g.alt_valid {
                d = d.field("altitude_m", format!("{:.1}", g.alt_m));
            }
            if g.vel_valid {
                d = d
                    .field("speed_kmh", format!("{:.1}", g.speed_kmh))
                    .field("bearing", g.bearing);
            }
        }
        self.pending.push(d);
        self.decodes += 1;
    }

    /// The start of a voice call, at once when its link setup is known (the Calls tab shows the call while it is on the
    /// air, and its sound belongs to it). The decode with the length comes from [`Self::end_tx`].
    pub(super) fn tell_start(&mut self) {
        let voice = self.type_known && p::type_stream(self.typ) && p::type_data(self.typ) >= 2;
        let known = self.lsf_known || self.tx.frames >= START_WAIT;
        if !self.tx_on || self.tx.told || !voice || !known {
            return;
        }
        self.tx.told = true;
        let t = &self.tx;
        let mut d = Decode::new(
            ID,
            format!(
                "Call {} -> {}{} starts",
                if t.src.is_empty() { "?" } else { &t.src },
                if t.dst.is_empty() { "?" } else { &t.dst },
                if t.enc.is_empty() { "" } else { ", encrypted," }
            ),
        )
        .field("src", &t.src)
        .field("dst", &t.dst)
        .field("type", &t.typ)
        .field("encrypted", if t.enc.is_empty() { "no" } else { "yes" })
        .field("voice", "on");
        if let Some(c) = t.can {
            d = d.field("can", c);
        }
        self.pending.push(d);
        self.decodes += 1;
    }

    pub(super) fn set_type(&mut self, t: u16) {
        self.typ = t;
        self.type_known = true;
        self.tx.typ = p::type_text(t).to_owned();
        self.tx.enc = p::enc_text(t);
        self.tx.can = Some(p::type_can(t));
    }

    pub(super) fn apply_lsf(&mut self, l: &Lsf, from_lich: bool) {
        let first = !self.lsf_known;
        self.lsf_known = true;
        self.set_type(l.typ);
        self.tx.src = p::decode_callsign(l.src);
        self.tx.dst = p::decode_callsign(l.dst);
        if from_lich && first {
            self.tx.lsf_from_lich = true;
        }
        if !p::type_stream(l.typ) || p::type_enc(l.typ) != 0 {
            return;
        }
        match p::type_enc_sub(l.typ) {
            0 if l.meta[0] != 0 => {
                let need = u32::from(l.meta[0] >> 4);
                let which = u32::from(l.meta[0] & 15);
                for k in 0..4 {
                    if which & (1 << k) != 0 {
                        self.text_blocks[k].copy_from_slice(&l.meta[1..14]);
                        self.text_got |= 1 << k;
                    }
                }
                let mut s = Vec::new();
                for k in 0..4 {
                    if need & (1 << k) != 0 {
                        s.extend_from_slice(if self.text_got & (1 << k) != 0 {
                            &self.text_blocks[k]
                        } else {
                            &[b' '; 13]
                        });
                    }
                }
                self.tx.text = printable(&s).trim_end().to_owned();
            }
            1 => {
                let g = p::gnss_unpack(&l.meta);
                if g.pos_valid {
                    self.tx.gnss = Some(g);
                }
            }
            2 => {
                let (mut a, mut b) = (0u64, 0u64);
                for i in 0..6 {
                    a = (a << 8) | u64::from(l.meta[i]);
                    b = (b << 8) | u64::from(l.meta[6 + i]);
                }
                self.tx.ext1 = p::decode_callsign(a);
                self.tx.ext2 = p::decode_callsign(b);
            }
            _ => {}
        }
    }

    pub(super) fn on_lsf(&mut self, lsf: &[u8; 30], s: i64) {
        let (l, _) = p::lsf_unpack(lsf);
        self.begin_tx(!p::type_stream(l.typ), s);
        self.apply_lsf(&l, false);
        self.lich_buf = *lsf;
        self.tell_start();
    }

    pub(super) fn on_stream(&mut self, fr: &p::StreamFrame, s: i64) {
        if !self.tx_on {
            self.begin_tx(false, s);
        }
        self.tx.frames += 1;
        let fn_ = i64::from(fr.fn_ & 0x7FFF);
        self.tx.last_fn = fn_ as u32;
        self.tx.dur_s = (s + FRAME - self.tx.start) as f64 / FS;
        let cnt = (fr.lich[5] >> 5) as usize;
        if fr.lich_ok && cnt <= 5 {
            if cnt == 0 {
                self.lich_mask = 0; // a superframe starts: the META may have changed
            }
            self.lich_buf[5 * cnt..5 * cnt + 5].copy_from_slice(&fr.lich[..5]);
            self.lich_mask |= 1 << cnt;
            if !self.type_known && self.lich_mask & 4 != 0 {
                self.set_type((u16::from(self.lich_buf[12]) << 8) | u16::from(self.lich_buf[13]));
            }
            if cnt == 5 && self.lich_mask == 0x3F {
                let (l, ok) = p::lsf_unpack(&self.lich_buf);
                if ok {
                    let (src, dst) = (p::decode_callsign(l.src), p::decode_callsign(l.dst));
                    if self.tx.told && self.lsf_known && (src != self.tx.src || dst != self.tx.dst) {
                        // another call: the end of the last one and the start of this one were lost
                        self.end_tx();
                        self.begin_tx(false, s - 5 * FRAME);
                        self.tx.frames = 6;
                        self.tx.dur_s = 6.0 * FRAME as f64 / FS;
                    }
                    self.apply_lsf(&l, true);
                }
                self.lich_mask = 0;
            }
        }
        self.tell_start();
        if self.type_known && p::type_enc(self.typ) == 0 {
            let dt = p::type_data(self.typ);
            if dt == 1 || dt == 3 {
                let part = if dt == 1 {
                    &fr.payload[..]
                } else {
                    &fr.payload[8..]
                };
                self.tx.data += &printable(part);
                if self.tx.data.len() > 240 {
                    let cut = self.tx.data.len() - 240;
                    self.tx.data.drain(..cut);
                }
            }
            let can_ok = self.can_filter.is_none_or(|c| c == p::type_can(self.typ));
            if (dt == 2 || dt == 3) && can_ok {
                self.voice(&fr.payload, if dt == 3 { 1600 } else { 3200 }, fn_);
            }
        }
        self.last_fn_seen = fn_;
        if fr.fn_ & 0x8000 != 0 {
            self.locked = false;
            self.end_tx();
        }
    }

    pub(super) fn on_packet(&mut self, ch: &[u8; 25], eof: bool, cnt: usize, s: i64) {
        if !self.tx_on {
            self.begin_tx(true, s);
        }
        self.tx.frames += 1;
        self.tx.dur_s = (s + FRAME - self.tx.start) as f64 / FS;
        if !eof {
            if cnt as i64 != self.pkt_next {
                self.pkt_next = -100; // a frame missing: the packet is lost
                return;
            }
            if self.pkt.len() < 33 * 25 {
                self.pkt.extend_from_slice(ch);
            }
            self.pkt_next += 1;
            return;
        }
        if self.pkt_next >= 0 {
            self.pkt.extend_from_slice(&ch[..cnt.clamp(1, 25)]);
        }
        let ok = self.pkt_next >= 0 && self.pkt.len() >= 3 && p::crc16(&self.pkt) == 0;
        if ok {
            let n = self.pkt.len() - 2;
            let (kind, text) = if self.pkt[0] == 0x05 {
                let mut e = 1;
                while e < n && self.pkt[e] != 0 {
                    e += 1;
                }
                (
                    "SMS".to_owned(),
                    String::from_utf8_lossy(&self.pkt[1..e]).into_owned(),
                )
            } else {
                (
                    format!("packet type 0x{:02X}", self.pkt[0]),
                    format!("{} bytes", n),
                )
            };
            let t = &self.tx;
            let d = Decode::new(
                ID,
                format!(
                    "{} -> {}, {kind}: {text}",
                    if t.src.is_empty() { "?" } else { &t.src },
                    if t.dst.is_empty() { "?" } else { &t.dst }
                ),
            )
            .field("src", &t.src)
            .field("dst", &t.dst)
            .field("type", &kind)
            .field("kind", "data")
            .field("text", &text)
            .field("can", t.can.unwrap_or(0))
            .field("frames", t.frames);
            self.pending.push(d);
            self.decodes += 1;
            self.tx.done = true;
        }
        self.locked = false;
        self.end_tx();
    }

    pub(super) fn voice(&mut self, pl: &[u8; 16], rate: u32, fn_: i64) {
        if self.c2.as_ref().is_none_or(|(r, _)| *r != rate) {
            let mode = if rate == 1600 {
                Codec2Mode::MODE_1600
            } else {
                Codec2Mode::MODE_3200
            };
            self.c2 = Some((rate, Codec2::new(mode)));
        }
        let Some((_, c2)) = self.c2.as_mut() else {
            return;
        };
        let spf = c2.samples_per_frame();
        if self.last_fn_seen >= 0 {
            // frames missed: as much silence
            let miss = (fn_ - self.last_fn_seen - 1).clamp(0, 5) as usize;
            self.aud8.extend(std::iter::repeat_n(0.0, miss * 320));
        }
        let mut pcm = vec![0i16; spf];
        let per = if rate == 1600 { 1 } else { 2 };
        for k in 0..per {
            c2.decode(&mut pcm, &pl[8 * k..8 * k + 8]);
            self.aud8
                .extend(pcm.iter().map(|&s| f32::from(s) / 32768.0));
            self.voice_frames += 1;
        }
        self.tx.voice = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_check::field;

    /// Two calls whose end and link setup between them were lost: each has its own start and end.
    #[test]
    fn a_new_caller_is_a_new_call() {
        let mut rx = M17Rx::new();
        let mut s = 0;
        for src in ["N0CALL", "SP5ABC"] {
            let lsf = p::lsf_pack(&Lsf {
                src: p::encode_callsign(src),
                dst: p::encode_callsign("@ALL"),
                typ: p::make_type(true, 2, 0, 0, 0),
                meta: [0; 14],
            });
            for k in 0..12 {
                let mut lich = [0u8; 6];
                lich[..5].copy_from_slice(&lsf[5 * (k % 6)..5 * (k % 6) + 5]);
                lich[5] = ((k % 6) << 5) as u8;
                let fr = p::StreamFrame {
                    lich,
                    lich_ok: true,
                    fn_: k as u16,
                    golay_errs: 0,
                    payload: [0; 16],
                    corrected: 0,
                };
                rx.on_stream(&fr, s);
                s += FRAME;
            }
        }
        rx.end_tx();
        let got: Vec<_> = rx
            .pending
            .iter()
            .map(|d| (field(d, "src"), field(d, "voice")))
            .collect();
        let want = [
            ("N0CALL", "on"),
            ("N0CALL", "Codec 2"),
            ("SP5ABC", "on"),
            ("SP5ABC", "Codec 2"),
        ];
        assert_eq!(got, want);
    }
}
