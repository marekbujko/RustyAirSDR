// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! Calls and channel grants.

use super::*;

impl P25p2Rx {
    pub(super) fn freq_of(&self, ch: u32) -> f64 {
        let i = self.idens[((ch >> 12) & 15) as usize];
        if i.valid {
            i.base_hz + f64::from(ch & 0xFFF) * i.spacing_hz
        } else {
            0.0
        }
    }

    pub(super) fn touch_tg(&mut self, tg: i64, src: i64, enc: bool) {
        if tg <= 0 || self.talkgroups.len() >= 512 {
            return;
        }
        let t = self.talkgroups.entry(tg as u32).or_insert((0, -1, false));
        t.0 += 1;
        if src >= 0 {
            t.1 = src;
        }
        t.2 |= enc;
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_call(
        &mut self,
        ci: usize,
        src: i64,
        dst: i64,
        group: bool,
        alg: Option<i32>,
        svc: i32,
        late: bool,
    ) {
        if self.calls[ci].active {
            let c = &self.calls[ci];
            if (src < 0 || c.src == src) && (dst < 0 || c.dst == dst) {
                return;
            }
            if late {
                return;
            }
            self.end_call(ci, "replaced");
        }
        let mut c = Call {
            active: true,
            late,
            src,
            dst,
            group,
            crypto_known: alg.is_some(),
            alg: alg.unwrap_or(ALG_CLEAR),
            key: 0,
            start_s: self.now(),
            ..Call::default()
        };
        c.encrypted = c.crypto_known && c.alg != ALG_CLEAR && c.alg != 0;
        if svc >= 0 {
            c.emergency = svc & 0x80 != 0;
            if svc & 0x40 != 0 {
                c.encrypted = true;
                c.crypto_known = true;
            }
        }
        self.calls[ci] = c;
        self.last_act[ci] = self.now();
    }

    /// The start of the call, when it is known who talks to whom and whether it is encrypted (no voice is played before
    /// that): the Calls tab shows the call while it is on the air, and its sound belongs to it. The decode with the length
    /// comes when it ends.
    pub(super) fn tell_start(&mut self, ci: usize) {
        let c = &mut self.calls[ci];
        let known = (c.src >= 0 && c.dst >= 0) || c.voice >= START_WAIT;
        if !c.active || c.told || !c.crypto_known || !known {
            return;
        }
        c.told = true;
        let who = |v: i64| if v >= 0 { v.to_string() } else { "?".into() };
        let d = Decode::new(
            ID,
            format!(
                "P25 Phase 2 slot {}: call {} -> {}{}{}{} starts",
                ci + 1,
                who(c.src),
                if c.group { "TG " } else { "" },
                who(c.dst),
                if c.emergency { ", EMERGENCY," } else { "" },
                if c.encrypted { ", encrypted," } else { "" }
            ),
        )
        .field("type", "call")
        .field("slot", ci + 1)
        .field("src", c.src)
        .field("dst", c.dst)
        .field("group", c.group)
        .field("encrypted", c.encrypted)
        .field("emergency", c.emergency)
        .field("voice", "on");
        self.emit(d);
    }

    pub(super) fn end_call(&mut self, ci: usize, why: &str) {
        if !self.calls[ci].active {
            return;
        }
        let c = std::mem::take(&mut self.calls[ci]);
        self.ess[ci].nb = 0;
        self.voice[ci].end_call();
        if self.audio_slot == Some(ci) {
            self.audio_slot = self.want_slot;
        }
        let dur = (self.now() - c.start_s).max(0.0);
        if c.group {
            self.touch_tg(c.dst, c.src, c.encrypted);
        }
        let enc = if !c.crypto_known {
            "encryption unknown".to_string()
        } else if c.encrypted {
            format!(
                "encrypted (algorithm 0x{:02X}, key {}), not decoded",
                c.alg, c.key
            )
        } else {
            "clear".to_string()
        };
        let who = |v: i64| if v >= 0 { v.to_string() } else { "?".into() };
        let d = Decode::new(
            ID,
            format!(
                "P25 Phase 2 slot {}: {} {} -> {}{}{}, {}, {} voice frames, {:.1} s ({})",
                ci + 1,
                if c.late { "call (joined late)" } else { "call" },
                who(c.src),
                if c.group { "TG " } else { "" },
                who(c.dst),
                if c.emergency { ", EMERGENCY" } else { "" },
                enc,
                c.voice,
                dur,
                why
            ),
        )
        .field("type", "call")
        .field("slot", ci + 1)
        .field("src", c.src)
        .field("dst", c.dst)
        .field("group", c.group)
        .field("encrypted", c.encrypted)
        .field("crypto_known", c.crypto_known)
        .field("alg", format!("0x{:02X}", c.alg))
        .field("key", c.key)
        .field("emergency", c.emergency)
        .field("voice_frames", c.voice)
        .field("duration_s", format!("{dur:.2}"))
        .field("ended_by", why);
        self.emit(d);
    }

    pub(super) fn keyed(&mut self, ci: usize, alg: i32, key: i32) {
        let c = &mut self.calls[ci];
        if !c.active {
            return;
        }
        c.alg = if alg != 0 { alg } else { ALG_CLEAR };
        c.key = key;
        c.crypto_known = true;
        c.encrypted = c.alg != ALG_CLEAR;
    }

    pub(super) fn voice_frame(&mut self, ci: usize, v: &[u8; 72]) {
        self.last_act[ci] = self.now();
        if !self.calls[ci].active {
            self.start_call(ci, -1, -1, true, None, -1, true);
        }
        self.calls[ci].voice += 1;
        self.voice_frames += 1;
        self.tell_start(ci);
        let c = &self.calls[ci];
        if !c.crypto_known || c.encrypted {
            return;
        }
        // the other slot is decoded too: it is not played, but its call can be recorded (RxOutput::streams)
        self.audio_slot.get_or_insert(ci);
        let fr = ambe_frame(v);
        self.voice[ci].frame(&rusty_air_sdr_core::codec::pack_code_words(&fr));
    }

    pub(super) fn user_msg(&mut self, ci: usize, svc: i32, dst: i64, src: i64, group: bool) {
        // 0 is no name: the network does not say who it is
        let id = |v: i64| if v > 0 { v } else { -1 };
        let (src, dst) = (id(src), id(dst));
        self.last_act[ci] = self.now();
        if !self.calls[ci].active {
            self.start_call(ci, src, dst, group, None, svc, true);
            return;
        }
        let c = &mut self.calls[ci];
        let differs = |new: i64, old: i64| new > 0 && old > 0 && new != old;
        let other = differs(src, c.src) || differs(dst, c.dst);
        if other && c.told {
            // another call: the end of the last one and the start of this one were lost (or it was told as a call to a
            // talkgroup, but is one to a unit). One message alone can be a wrong one
            if c.other != Some((src, dst, group)) {
                c.other = Some((src, dst, group));
                return;
            }
            self.end_call(ci, "replaced");
            // its encryption is not that of the last call
            self.start_call(ci, src, dst, group, None, svc, true);
            return;
        }
        c.other = None;
        if c.src <= 0 || other {
            c.src = src;
        }
        if c.dst <= 0 || other || (!group && c.group) {
            c.dst = dst;
            c.group = group;
        }
        c.emergency |= svc & 0x80 != 0;
        if svc & 0x40 != 0 {
            c.encrypted = true;
            c.crypto_known = true;
        }
    }

    pub(super) fn grant(&mut self, tg: u32, src: u32, ch: u32, group: bool, opts: u32) {
        let now = self.now();
        if let Some(g) = self
            .grants
            .iter_mut()
            .find(|g| g.0 == tg && g.1 == src && g.2 == ch && g.3 == group && now - g.4 < 4.0)
        {
            g.4 = now;
            return;
        }
        self.grants.retain(|g| now - g.4 <= 10.0);
        if self.grants.len() < 128 {
            self.grants.push((tg, src, ch, group, now));
        }
        if group {
            self.touch_tg(i64::from(tg), i64::from(src), opts & 0x40 != 0);
        }
        let f = self.freq_of(ch);
        let d = Decode::new(
            ID,
            format!(
                "P25 Phase 2 {} {} -> {}{} on channel {}-{}{}{}{}",
                if group {
                    "GRP_V_CH_GRANT"
                } else {
                    "UU_V_CH_GRANT"
                },
                src,
                if group { "TG " } else { "" },
                tg,
                (ch >> 12) & 15,
                ch & 0xFFF,
                if f > 0.0 {
                    format!(" ({:.5} MHz)", f / 1e6)
                } else {
                    String::new()
                },
                if opts & 0x80 != 0 { ", EMERGENCY" } else { "" },
                if opts & 0x40 != 0 { ", encrypted" } else { "" }
            ),
        )
        .field("type", "grant")
        .field("group", group)
        .field("tg", tg)
        .field("src", src)
        .field("channel", format!("{}-{}", (ch >> 12) & 15, ch & 0xFFF))
        .field("freq_hz", format!("{f:.0}"));
        self.emit(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_check::field;

    const LEN: usize = FACCH_AIR_BYTES;

    /// The decodes of the calls of slot 1: which caller, called one, "on" at a start.
    fn calls(rx: &mut P25p2Rx) -> Vec<(String, String, String)> {
        let f = |d: &Decode, k| field(d, k).to_owned();
        rx.out.drain(..).map(|d| (f(&d, "src"), f(&d, "dst"), f(&d, "voice"))).collect()
    }

    fn row(src: &str, dst: &str, voice: &str) -> (String, String, String) {
        (src.into(), dst.into(), voice.into())
    }

    /// A call to one unit has no talkgroup in its MAC_PTT: it is told once, when the called unit is known.
    #[test]
    fn a_call_to_a_unit_is_one_call() {
        let mut rx = P25p2Rx::new();
        rx.mac_pdu(0, &mac_ptt(LEN, 1234, 0, ALG_CLEAR, 0, None));
        rx.voice_frame(0, &[0; 72]);
        assert!(calls(&mut rx).is_empty(), "it is not known yet to whom");
        rx.mac_pdu(0, &mac_active_uu(LEN, 0, 5678, 1234));
        rx.voice_frame(0, &[0; 72]);
        rx.end_call(0, "end");
        assert_eq!(calls(&mut rx), [row("1234", "5678", "on"), row("1234", "5678", "")]);
        // the talkgroup of a call that was joined in this way
        rx.mac_pdu(0, &mac_ptt(LEN, 1234, 0, ALG_CLEAR, 0, None));
        rx.mac_pdu(0, &mac_active(LEN, 0, 9, 1234));
        rx.voice_frame(0, &[0; 72]);
        assert_eq!(calls(&mut rx), [row("1234", "9", "on")]);
        assert!(rx.calls[0].group);
    }

    /// A call joined late whose caller the network does not name at first (0) is one call.
    #[test]
    fn a_caller_that_is_named_later_is_the_same_call() {
        let mut rx = P25p2Rx::new();
        rx.mac_pdu(0, &mac_active(LEN, 0, 9, 0));
        rx.keyed(0, ALG_CLEAR, 0);
        for _ in 0..START_WAIT {
            rx.voice_frame(0, &[0; 72]);
        }
        rx.mac_pdu(0, &mac_active(LEN, 0, 9, 1234));
        rx.end_call(0, "end");
        assert_eq!(calls(&mut rx), [row("-1", "9", "on"), row("1234", "9", "")]);
    }

    /// The end of a call and the start of the next one are lost: the user messages name another caller.
    #[test]
    fn another_caller_is_another_call() {
        let mut rx = P25p2Rx::new();
        rx.mac_pdu(0, &mac_ptt(LEN, 1234, 9, ALG_CLEAR, 0, None));
        rx.mac_pdu(0, &mac_active(LEN, 0, 9, 1234));
        // one message with another name is not believed
        rx.mac_pdu(0, &mac_active(LEN, 0, 9, 42));
        rx.mac_pdu(0, &mac_active(LEN, 0, 9, 1234));
        rx.mac_pdu(0, &mac_active(LEN, 0, 9, 42));
        assert_eq!(calls(&mut rx), [row("1234", "9", "on")]);
        rx.mac_pdu(0, &mac_active(LEN, 0, 9, 42));
        assert_eq!(calls(&mut rx), [row("1234", "9", "")]);
        // whether the new call is encrypted is not known from the last one
        assert!(rx.calls[0].active && !rx.calls[0].crypto_known);
        rx.keyed(0, 0x84, 1);
        rx.voice_frame(0, &[0; 72]);
        rx.end_call(0, "end");
        assert_eq!(calls(&mut rx), [row("42", "9", "on"), row("42", "9", "")]);
    }
}
