// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Transmissions: slow data, CSD blocks and frames.

use super::*;

impl FusionRx {
    pub(super) fn begin_tx(&mut self) {
        self.tx_on = true;
        self.tx = Tx {
            start_s: self.last_frame,
            last_s: self.last_frame,
            ..Tx::default()
        };
    }

    /// The start of a voice call, at once when its two ends are known (the Calls tab shows the call while it is on the
    /// air, and its sound belongs to it). The decode with the length comes from [`Self::end_tx`].
    pub(super) fn tell_start(&mut self) {
        let t = &mut self.tx;
        if t.told || t.dt == 1 || (t.ids != [true; 2] && t.voice < START_WAIT) {
            return;
        }
        t.told = true;
        let d = Decode::new(
            ID,
            format!(
                "Call {} -> {} starts",
                if t.src.is_empty() { "?" } else { &t.src },
                if t.dest.is_empty() { "?" } else { &t.dest }
            ),
        )
        .field("src", &t.src)
        .field("dest", &t.dest)
        .field("data_type", Self::type_name(t.dt))
        .field("voice", "on");
        self.pending.push(d);
        self.decodes += 1;
    }

    fn type_name(dt: u8) -> &'static str {
        ["V/D mode 1", "data FR", "V/D mode 2", "voice FR"][usize::from(dt & 3)]
    }

    /// The called one and the caller, as far as this frame says them.
    pub(super) fn names(&mut self, dest: Option<String>, src: Option<String>) {
        let t = &self.tx;
        let other = |new: &Option<String>, old: &str| {
            !old.is_empty() && new.as_ref().is_some_and(|n| !n.is_empty() && n != old)
        };
        if t.told && (other(&dest, &t.dest) || other(&src, &t.src)) {
            // another call: the terminator of the last one and the header of this one were lost
            let old = t.clone();
            self.end_tx();
            self.begin_tx();
            let t = &mut self.tx;
            (t.dt, t.cm, t.mr, t.voip) = (old.dt, old.cm, old.mr, old.voip);
            t.squelch = old.squelch;
            t.frames = 1;
            if dest.is_none() {
                (t.dest, t.ids[0]) = (old.dest, old.ids[0]); // it came before the caller, and is the same
            }
        }
        if let Some(d) = dest {
            (self.tx.dest, self.tx.ids[0]) = (d, true);
        }
        if let Some(s) = src {
            (self.tx.src, self.tx.ids[1]) = (s, true);
        }
    }

    pub(super) fn end_tx(&mut self) {
        self.vd1.end_call();
        self.ysf.end_call();
        if !self.tx_on {
            return;
        }
        self.tx_on = false;
        let t = std::mem::take(&mut self.tx);
        if !t.told && t.src.is_empty() && t.dest.is_empty() {
            return;
        }
        let dt = Self::type_name(t.dt);
        let slow = Self::slow_text(&t.chunks);
        let mut sum = format!(
            "{} -> {}{}, {dt}",
            if t.src.is_empty() { "?" } else { &t.src },
            if t.dest.is_empty() { "?" } else { &t.dest },
            if t.down.is_empty() {
                String::new()
            } else {
                format!(" via {}", t.down)
            }
        );
        if !slow.is_empty() {
            sum += &format!(": {slow}");
        }
        let mut d = Decode::new(ID, sum)
            .field("src", &t.src)
            .field("dest", &t.dest)
            .field("downlink", &t.down)
            .field("uplink", &t.up)
            .field("data_type", dt)
            .field(
                "call_mode",
                if t.cm == 3 {
                    "individual"
                } else {
                    "group / CQ"
                },
            )
            .field(
                "routing",
                match t.mr {
                    0 => "direct",
                    1 => "downlink (uplink idle)",
                    2 => "downlink (uplink busy)",
                    _ => "other",
                },
            )
            .field("internet", t.voip != 0)
            .field("frames", t.frames)
            // a frame is 0.1 s
            .field("duration_s", format!("{:.2}", t.last_s - t.start_s + 0.1))
            .field("voice_subframes", t.voice)
            .field("dch_ok", t.dch_ok)
            .field("dch_bad", t.dch_bad)
            .field("end", if t.term { "terminator" } else { "signal lost" });
        if t.dt == 1 {
            d = d.field("kind", "data");
        }
        for (i, r) in t.rem.iter().enumerate() {
            if !r.is_empty() {
                d = d.field(format!("rem{}", i + 1), r);
            }
        }
        if let Some(s) = t.squelch {
            d = d.field("squelch_code", s);
        }
        if !slow.is_empty() {
            d = d.field("slow_data", &slow);
        }
        if let Some((lat, lon, radio)) = &t.gps {
            d = d.field("radio", radio).at(*lat, *lon);
        }
        self.pending.push(d);
        self.decodes += 1;
    }

    pub(super) fn slow_text(chunks: &[Option<Vec<u8>>]) -> String {
        let mut s = String::new();
        for c in chunks.iter().flatten() {
            s.extend(c.iter().map(|&x| {
                if (32..127).contains(&x) {
                    x as char
                } else {
                    ' '
                }
            }));
        }
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    pub(super) fn slow(&mut self, idx: usize, b: &[u8]) {
        if idx >= 13 {
            return;
        }
        let t = &mut self.tx;
        if t.chunks.len() <= idx {
            t.chunks.resize(idx + 1, None);
        }
        t.chunks[idx] = Some(b.to_vec());
        // the GPS block: the chunks in order, from the start
        let mut buf = Vec::new();
        for c in &t.chunks {
            match c {
                Some(c) => buf.extend_from_slice(c),
                None => break,
            }
        }
        if let Some(g) = p::gps_parse(&buf) {
            t.gps = Some(g);
        }
    }

    pub(super) fn csd1(&mut self, b: &[u8]) {
        let (dest, src) = (p::trim_field(&b[..10]), p::trim_field(&b[10..20]));
        self.names(Some(dest), Some(src));
        self.tx.have_csd[0] = true;
    }
    pub(super) fn csd2(&mut self, b: &[u8]) {
        self.tx.down = p::trim_field(&b[..10]);
        self.tx.up = p::trim_field(&b[10..20]);
        self.tx.have_csd[1] = true;
    }
    pub(super) fn csd3(&mut self, b: &[u8]) {
        for i in 0..4 {
            self.tx.rem[i] = rem_text(&b[5 * i..5 * i + 5]);
        }
        self.tx.have_csd[2] = true;
    }

    pub(super) fn on_frame(&mut self, c: &FrameContent) {
        let f = c.fich;
        if f.fi == 3 {
            return; // test frame
        }
        if f.fi == 0 {
            if self.tx_on {
                self.end_tx();
            }
            self.begin_tx();
        } else if f.fi == 1 && !self.tx_on {
            self.begin_tx();
        }
        if !self.tx_on {
            self.begin_tx(); // a terminator alone
        }
        self.tx.dt = f.dt;
        self.tx.cm = f.cm;
        self.tx.mr = f.mr;
        self.tx.voip = f.voip;
        self.tx.squelch = if f.sql_off != 0 {
            None
        } else {
            Some(f.sql_code)
        };
        self.tx.frames += 1;
        self.tx.last_s = self.last_frame;
        for (i, u) in c.units.iter().enumerate() {
            if !c.unit_ok.get(i).copied().unwrap_or(false) {
                self.tx.dch_bad += 1;
                continue;
            }
            self.tx.dch_ok += 1;
            let fnum = usize::from(f.fn_);
            if f.fi == 0 || f.fi == 2 {
                if i == 0 {
                    self.csd1(u);
                } else {
                    self.csd2(u);
                }
                continue;
            }
            match f.dt {
                // V/D mode 1: FN 0..2 callsign data 1..3, then slow data of 20 bytes
                0 => match fnum {
                    0 => self.csd1(u),
                    1 => self.csd2(u),
                    2 => self.csd3(u),
                    _ => self.slow(fnum - 3, u),
                },
                // V/D mode 2: FN 0..5 in 10 byte fields, then slow data of 10 bytes
                2 => match fnum {
                    0 => self.names(Some(p::trim_field(u)), None),
                    1 => {
                        self.names(None, Some(p::trim_field(u)));
                        self.tx.have_csd[0] = true;
                    }
                    2 => self.tx.down = p::trim_field(u),
                    3 => {
                        self.tx.up = p::trim_field(u);
                        self.tx.have_csd[1] = true;
                    }
                    4 => {
                        self.tx.rem[0] = rem_text(&u[..5]);
                        self.tx.rem[1] = rem_text(&u[5..]);
                    }
                    5 => {
                        self.tx.rem[2] = rem_text(&u[..5]);
                        self.tx.rem[3] = rem_text(&u[5..]);
                        self.tx.have_csd[2] = true;
                    }
                    _ => self.slow(fnum - 6, u),
                },
                // data FR: two units a frame, CSD1, CSD2, CSD3, then data
                1 => match 2 * fnum + i {
                    0 => self.csd1(u),
                    1 => self.csd2(u),
                    2 => self.csd3(u),
                    k => self.slow(k - 3, u),
                },
                _ => {
                    if f.fn_ == 0 && f.ft == 1 {
                        self.csd3(u);
                    }
                }
            }
        }
        self.tx.voice += c.voice.len() as u32;
        self.voice_total += c.voice.len() as u64;
        if f.fi != 2 {
            self.tell_start();
        }
        for v in &c.voice {
            self.voice_unit(v);
        }
        if f.fi == 2 {
            self.tx.term = true;
            self.end_tx();
            self.term = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_check::field;
    use crate::fusion::signal::{test_schedule, transmission_bits};

    /// Two calls whose terminator and header between them were lost: each has its own start and end.
    #[test]
    fn a_new_caller_is_a_new_call() {
        for (k, src) in [(0, "LY1TST"), (1, "N0CALL")] {
            let mut rx = FusionRx::new();
            let mut p = test_schedule()[k].clone();
            let mut frames = Vec::new();
            for call in 0..2 {
                transmission_bits(&p, &mut frames);
                let last = frames.len() - 1;
                let part = if call == 0 { 0..last } else { 1..last + 1 };
                for f in &mut frames[part] {
                    f.unit_ok = vec![true; f.units.len()];
                    rx.last_frame += 0.1;
                    rx.on_frame(f);
                }
                p.src = "SP5ABC".into();
            }
            let got: Vec<_> = rx
                .pending
                .iter()
                .map(|d| (field(d, "src"), field(d, "dest"), field(d, "voice")))
                .collect();
            let to = p.dest.as_str();
            let want = [
                (src, to, "on"),
                (src, to, ""),
                ("SP5ABC", to, "on"),
                ("SP5ABC", to, ""),
            ];
            assert_eq!(got, want);
        }
    }
}
