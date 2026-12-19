// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Decoder {
    /// robust.OutputGuard.process for the oldest frame in the ring
    pub(super) fn guard_one(&mut self) -> bool {
        let oi = (self.ring_first % self.ring_cap as i64) as usize;
        let mut near = false;
        let mut have = false;
        let mut tmax = 0.0f64;
        if !self.guard.seeded {
            let mut w: Vec<f64> = Vec::with_capacity(G_WARM);
            let mut i = 0;
            while i < self.ring_n && i < G_WARM {
                let a = self.ring_at(i);
                if a.ok {
                    w.push(a.pk);
                }
                i += 1;
            }
            w.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
            let n = w.len();
            self.guard.rf = if n != 0 { w[n.min(G_KTH) - 1] } else { 0.0 };
            if self.guard.rf < self.guard.floor {
                self.guard.rf = self.guard.floor;
            }
            self.guard.seeded = true;
        }
        let g = self.guard;
        let mut lv = g.rf;
        if g.init > lv {
            lv = g.init;
        }
        if g.floor > lv {
            lv = g.floor;
        }
        let rf = lv;
        self.guard.init *= G_INIT_RELEASE;
        for i in 0..g.n_hist {
            if g.forced_hist[i] {
                near = true;
            }
        }
        let mut i = 0;
        while i <= G_NEAR && i < self.ring_n {
            if self.ring_at(i).forced {
                near = true;
            }
            i += 1;
        }
        for i in 0..g.n_tp {
            if g.tp_has[i] && (!have || g.tp_hist[i] > tmax) {
                tmax = g.tp_hist[i];
                have = true;
            }
        }
        let mut i = 0;
        while i <= G_TP_WIN && i < self.ring_n {
            let a = self.ring_at(i);
            if a.meta.valid && a.meta.has_truepk && (!have || a.meta.truepk > tmax) {
                tmax = a.meta.truepk;
                have = true;
            }
            i += 1;
        }
        let (opk, ook, oforced) = {
            let o = &self.ring[oi];
            (o.pk, o.ok, o.forced)
        };
        let mut loud = if near {
            let m = if g.rf > g.floor { g.rf } else { g.floor };
            opk > G_NEAR_RATIO * m && (!have || opk > tp_limit(&self.guard, tmax, G_TP_NEAR_DB))
        } else {
            opk > G_RATIO * rf
        };
        if loud && ook && !near && self.sustained(0, rf) {
            loud = false;
            self.guard.n_sustained += 1;
        }
        let mut tp_fired = false;
        if !loud && have && opk > tp_limit(&self.guard, tmax, G_TP_MARGIN_DB) {
            loud = true;
            tp_fired = true;
            self.guard.n_truepk += 1;
        }
        let gd = &mut self.guard;
        let o = &mut self.ring[oi];
        o.tp_fired = tp_fired;
        if gd.n_tp < G_TP_WIN {
            gd.n_tp += 1;
        } else {
            gd.tp_hist.copy_within(1.., 0);
            gd.tp_has.copy_within(1.., 0);
        }
        gd.tp_has[gd.n_tp - 1] = o.meta.valid && o.meta.has_truepk;
        gd.tp_hist[gd.n_tp - 1] = o.meta.truepk;
        let nch = self.n_ch;
        if loud {
            gd.n_fired += 1;
            for c in 0..nch {
                o.pcm[c].iter_mut().for_each(|v| *v = 0.0);
            }
            if !gd.muted && gd.has_last {
                for c in 0..nch {
                    for i in 0..G_RAMP {
                        let down = if i == G_RAMP - 1 {
                            0.0
                        } else {
                            i as f64 * (-1.0 / (G_RAMP - 1) as f64) + 1.0
                        };
                        o.pcm[c][i] = gd.last[c] * down;
                    }
                }
            }
            gd.muted = true;
        } else {
            let mut rise = 0.0;
            if gd.muted {
                for c in 0..nch {
                    for i in 0..G_RAMP {
                        o.pcm[c][i] *= i as f64 * (1.0 / G_RAMP as f64);
                    }
                }
                gd.muted = false;
            }
            if ook && !near {
                rise = if opk < G_UP * gd.rf {
                    opk
                } else {
                    G_UP * gd.rf
                };
            }
            if ook && !near && have && opk > 0.0 {
                // the stream's level against its truepk: a median tracker
                let r = 20.0 * (opk / full_scale()).log10() - tmax;
                if r > gd.tp_off {
                    gd.tp_off += G_TP_STEP;
                } else if r < gd.tp_off {
                    gd.tp_off -= G_TP_STEP;
                }
            }
            let mut nr = gd.rf * G_RELEASE;
            if rise > nr {
                nr = rise;
            }
            if gd.floor > nr {
                nr = gd.floor;
            }
            gd.rf = nr;
        }
        for c in 0..nch {
            gd.last[c] = o.pcm[c][o.n - 1];
        }
        gd.has_last = true;
        let fh = oforced || (loud && !near);
        if gd.n_hist < G_NEAR {
            gd.forced_hist[gd.n_hist] = fh;
            gd.n_hist += 1;
        } else {
            gd.forced_hist.copy_within(1.., 0);
            gd.forced_hist[G_NEAR - 1] = fh;
        }
        loud
    }

    /// judge and give out the oldest ring frame
    pub(super) fn emit(&mut self, out: &mut Frame) {
        let fired = if !self.cfg.no_guard {
            self.guard_one()
        } else {
            let oi = (self.ring_first % self.ring_cap as i64) as usize;
            let o = &mut self.ring[oi];
            for k in 0..self.n_ch {
                for i in 0..o.n {
                    if !o.pcm[k][i].is_finite() {
                        o.pcm[k][i] = 0.0;
                    }
                }
            }
            false
        };
        let oi = (self.ring_first % self.ring_cap as i64) as usize;
        std::mem::swap(&mut self.cur, &mut self.ring[oi]);
        self.ring_first += 1;
        self.ring_n -= 1;
        let mut o = std::mem::replace(&mut self.cur, OutF::empty());
        let mut code = o.code;
        if code == 0 && fired {
            code = if o.tp_fired {
                e::GUARD_TRUEPK
            } else {
                e::GUARD_LEVEL
            };
        } else if code == 0 && o.aspx_flag {
            code = e::ASPX_LEVEL;
        }
        out.clear();
        out.index = o.index;
        out.sequence_counter = o.seq;
        out.iframe = o.iframe;
        out.seq_jump = o.seq_jump;
        self.st.n_out += 1;
        if o.unknown {
            out.status = Status::Bad;
            out.reason = Some(reason_name(e::UNKNOWN_ELEMENT));
            self.st.n_bad += 1;
            self.st.n_concealed += 1;
            self.reasons[e::UNKNOWN_ELEMENT as usize] += 1;
        } else if code != 0 {
            out.status = Status::Concealed;
            out.reason = Some(reason_name(code));
            self.st.n_concealed += 1;
            self.reasons[if code > 0 && code < e::COUNT {
                code
            } else {
                e::INTERNAL
            } as usize] += 1;
            if code == e::GUARD_LEVEL || code == e::GUARD_TRUEPK {
                self.st.n_guard += 1;
            } else if code == e::ASPX_LEVEL {
                self.st.n_aspx_level += 1;
            } else {
                self.st.n_bad += 1;
            }
            if code == e::AUDIO_LATE {
                self.st.n_late += 1;
            }
        } else {
            out.status = Status::Ok;
            self.st.n_ok += 1;
        }
        let mut tmp = std::mem::take(&mut self.reorder);
        if !self.kid.is_empty() && self.objmix && self.element == ELEMENT_AJOC && !self.ajoc_full {
            // an object main substream is rendered by its own decoder, then mixed on the layout's channels
            self.obj_render_frame(&o, &mut tmp);
            for c in 0..self.n_lay {
                o.pcm[c].copy_from_slice(&tmp[c]);
            }
        }
        if !self.kid.is_empty() {
            self.mix_frame(&mut o, out);
        }
        if !self.rs_fixed {
            let (mut up, mut dn) = (1001, 960);
            if self.rate_known {
                (up, dn) = rate_ratio(self.fs, self.fri);
            }
            self.rsf = RsFilter::new_ratio(up, dn);
            self.out_rate = if self.rate_known && self.fs == 0 {
                44100
            } else {
                48000
            };
            self.rs_up = up;
            self.rs_down = dn;
            self.rs_fixed = true;
        }
        if self.cfg.loudness {
            let objk = self.objmix && !self.kid.is_empty();
            if self.lev.is_none() {
                let drc = if self.cfg.drc == 0 {
                    DRC_AUTO
                } else if self.cfg.drc < 0 {
                    DRC_OFF
                } else {
                    self.cfg.drc - 1
                };
                let rate = self.out_rate as f64 * self.rs_down as f64 / self.rs_up as f64;
                let lev = if objk {
                    let sl: Vec<i32> = self.lay_slot[..self.n_lay]
                        .iter()
                        .map(|&x| x as i32)
                        .collect();
                    Leveler::new(self.n_lay, &sl, false, self.cfg.target_level, drc, rate)
                } else {
                    let sl: Vec<i32> = self.out_ch[..self.n_ch].iter().map(|&x| x as i32).collect();
                    Leveler::new(
                        self.n_ch,
                        &sl,
                        self.element == ELEMENT_7X && self.ch_mode <= 6,
                        self.cfg.target_level,
                        drc,
                        rate,
                    )
                };
                self.lev = Some(Box::new(lev));
            }
            let nk = if objk { self.n_lay } else { self.n_ch };
            let n = o.n;
            let md = if o.meta.valid { Some(o.meta) } else { None };
            let mut pp: Vec<&mut [f64]> = o.pcm.iter_mut().take(nk).map(|v| &mut v[..]).collect();
            if let Some(l) = self.lev.as_mut() {
                l.frame(md.as_ref(), &mut pp, n);
            }
        }
        if self.element == ELEMENT_AJOC && !self.ajoc_full && !(self.objmix && !self.kid.is_empty())
        {
            // ObjectRenderer (core decoding): the frame's downmix objects' block updates
            self.obj_render_frame(&o, &mut tmp);
            for c in 0..self.n_lay {
                o.pcm[c].copy_from_slice(&tmp[c]);
            }
        } else if self.cfg.layout != 0 && self.element != ELEMENT_AJOC {
            // render.Renderer: the frame's custom downmix data held, then the matrix
            let mut lg = 1.0f64;
            if o.meta.has_lc {
                for c in 0..LC_N {
                    if o.meta.lc_has[c] {
                        self.lc_has[c] = true;
                        self.lc[c] = o.meta.lc[c];
                    }
                }
            }
            if o.meta.cdmx.present {
                render::cdmx_hold(&mut self.cdmx_held, &o.meta.cdmx);
                self.render_update();
            }
            if self.is_dmx {
                const LC: [usize; 8] = [0, 0, LC_5X, LC_5X2, LC_5X4, LC_7X, LC_7X2, LC_7X4];
                let lk = if self.cfg.layout == LAYOUT_2_0 {
                    let held = if self.cdmx_held.present {
                        Some(&self.cdmx_held)
                    } else {
                        None
                    };
                    if render::stereo_method(self.cfg.stereo_dmx, held) == 0 {
                        LC_LORO
                    } else {
                        LC_LTRT
                    }
                } else {
                    LC[self.cfg.layout as usize]
                };
                if self.lc_has[lk] {
                    lg = 10f64.powf(self.lc[lk] / 20.0);
                }
            }
            let nc = self.n_ch;
            for c in 0..self.n_lay {
                tmp[c].iter_mut().for_each(|v| *v = 0.0);
                for j in 0..nc {
                    let g = if lg == 1.0 {
                        self.rmat[c * nc + j]
                    } else {
                        self.rmat[c * nc + j] * lg
                    };
                    for i in 0..o.n {
                        tmp[c][i] += o.pcm[j][i] * g;
                    }
                }
            }
            for c in 0..self.n_lay {
                o.pcm[c].copy_from_slice(&tmp[c]);
            }
        }
        self.reorder = tmp;
        out.n_channels = self.n_lay;
        if out.pcm.len() < self.n_lay {
            out.pcm.resize_with(self.n_lay, Vec::new);
        }
        if self.cfg.internal_rate {
            for k in 0..self.n_lay {
                out.pcm[k].clear();
                out.pcm[k].extend_from_slice(&o.pcm[k][..o.n]);
            }
            out.n_samples = o.n;
            out.sample_rate = (self.out_rate as f64 * self.rs_down as f64 / self.rs_up as f64 + 0.5)
                .floor() as i32;
        } else if let Some(f) = self.rsf.as_ref() {
            out.sample_rate = self.out_rate;
            let mut nout = 0;
            for k in 0..self.n_lay {
                out.pcm[k].clear();
                nout = self.rs[k].push(f, &o.pcm[k][..o.n], &mut out.pcm[k]);
            }
            out.n_samples = nout;
        } else {
            for k in 0..self.n_lay {
                out.pcm[k].clear();
            }
            out.n_samples = 0;
        }
        self.cur = o;
    }

    // ------------------------------------------------------------ API
    pub(super) fn hold_raw(&mut self, data: Option<&[u8]>) {
        self.raw.clear();
        if let Some(d) = data {
            self.raw.extend_from_slice(d);
        }
        self.raw_null = data.is_none();
        self.has_raw = true;
    }

    /// Feed one frame (None: a lost frame). Never fails on bad data. Returns true when `out` holds the output frame
    /// of the frame fed `delay()` calls earlier, false while the delay line fills.
    pub fn decode_frame(&mut self, data: Option<&[u8]>, out: &mut Frame) -> bool {
        out.clear();
        if self.flushing {
            self.stream_reset();
        }
        let data = data.map(|d| &d[..d.len().min(MAX_FRAME_BYTES + 1)]);
        self.st.n_frames += 1;
        self.n_in += 1;
        if !self.mix_decided && !self.cfg.no_mix && self.cfg.substream == 0 {
            self.mix_decide(data);
        }
        for k in 0..self.kid.len() {
            self.kid_have[k] = self.kid[k].decode_frame(data, &mut self.kid_out[k]);
        }
        if self.has_raw {
            self.parse_held(data, true);
        }
        self.hold_raw(data);
        while self.rec_n as i32 > self.l {
            self.synth_one();
        }
        if self.ring_n as i32 > self.g {
            self.emit(out);
            return true;
        }
        false
    }

    /// End of stream: true with the next frame still inside the decoder in `out`, false when none is left. Call
    /// until it returns false. A frame fed after that starts a new stream (stats kept).
    pub fn flush(&mut self, out: &mut Frame) -> bool {
        out.clear();
        self.flushing = true;
        loop {
            let upstream = self.has_raw || self.rec_n > 0 || !self.finished;
            if self.ring_n > 0 && (self.ring_n as i32 > self.g || !upstream) {
                for k in 0..self.kid.len() {
                    self.kid_have[k] = self.kid[k].flush(&mut self.kid_out[k]);
                }
                self.emit(out);
                return true;
            }
            if self.has_raw {
                self.parse_held(None, false);
                self.has_raw = false;
            } else if self.rec_n > 0 {
                self.synth_one();
            } else if !self.finished {
                self.finish();
            } else {
                return false;
            }
        }
    }
}
