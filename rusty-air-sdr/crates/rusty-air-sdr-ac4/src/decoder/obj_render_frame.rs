// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Decoder {
    /// decoder.ObjectRenderer.process for one frame (core decoding): self.cur -> tmp
    pub(super) fn obj_render_frame(&mut self, o: &OutF, tmp: &mut [Vec<f64>]) {
        let n = o.n;
        let mut pos = 0usize;
        let mut ord = [0usize; OAMD_NB];
        if !self.or_init {
            self.or_event(None, 0);
        }
        if o.has_obj && self.ajoc_known && self.ajoc_info.static_dmx == 0 {
            let mut sm = [0usize; OAMD_NB];
            let ne = o.n_dev.max(0) as usize;
            for k in 0..ne {
                let s = o.dev[k][0].max(0) as usize;
                sm[k] = s.min(n);
                ord[k] = k;
            }
            for k in 1..ne {
                let mut i = k;
                while i > 0 && sm[ord[i - 1]] > sm[ord[i]] {
                    ord.swap(i, i - 1);
                    i -= 1;
                }
            }
            for k in 0..ne {
                let at = sm[ord[k]];
                if at > pos {
                    self.or_apply(&o.pcm, pos, at, tmp);
                    pos = at;
                }
                self.or_event(Some(&o.dblk[ord[k]]), o.dev[ord[k]][1]);
            }
        }
        if n > pos {
            self.or_apply(&o.pcm, pos, n, tmp);
        }
    }

    pub(super) fn render_update(&mut self) {
        let mut ids = [0i32; NOUT];
        if self.element == ELEMENT_AJOC || self.cfg.layout == 0 {
            return;
        }
        self.render_ids(&mut ids);
        let n = self.n_ch;
        render::render_matrix_dmx(
            &ids[..n],
            self.cfg.layout,
            if self.cdmx_held.present {
                Some(&self.cdmx_held)
            } else {
                None
            },
            self.cfg.stereo_dmx,
            &mut self.rmat,
        );
        let lo = render::layout_ids(self.cfg.layout);
        let nl = render::layout_channels(self.cfg.layout);
        self.is_dmx = false;
        for k in 0..n {
            let mut hit = ids[k] == RN_LFE;
            let mut j = 0;
            while j < nl && !hit {
                hit = lo[j] == ids[k];
                j += 1;
            }
            if !hit {
                self.is_dmx = true;
            }
        }
    }

    pub(super) fn set_element(&mut self, element: i32) {
        let mut slot = [0usize; NOUT];
        let mut n: usize;
        self.element = element;
        if element == ELEMENT_7X && self.ch_mode == 0 {
            self.ch_mode = if self.cfg.ch_mode != 0 {
                self.cfg.ch_mode
            } else {
                6
            };
        }
        if element == ELEMENT_ICE && self.ch_mode == 0 {
            self.ch_mode = if self.cfg.ch_mode != 0 {
                self.cfg.ch_mode
            } else {
                12
            };
        }
        if element == ELEMENT_AJOC {
            const SL: [&[usize]; 8] = [
                &[],
                &[CH_C],
                &[CH_L, CH_R],
                &[CH_L, CH_R, CH_C],
                &[CH_L, CH_R, CH_LS, CH_RS],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_C],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_X1, CH_X2],
                &[CH_L, CH_R, CH_LS, CH_RS, CH_X1, CH_X2, CH_C],
            ];
            let ai = self.ajoc_info;
            let nd = if self.ajoc_known { ai.n_dmx } else { 5 };
            n = 0;
            let mut put = |s: usize, n: &mut usize| {
                slot[*n] = s;
                *n += 1;
            };
            if self.ajoc_known && ai.kind == 2 {
                const OB: [&[usize]; 6] = [
                    &[],
                    &[CH_C],
                    &[CH_L, CH_R],
                    &[CH_L, CH_R, CH_C],
                    &[],
                    &[CH_L, CH_R, CH_C, CH_LS, CH_RS],
                ];
                if ai.lfe != 0 {
                    put(CH_LFE, &mut n);
                }
                if ai.n_objects >= 0 && ai.n_objects < 6 {
                    for &s in OB[ai.n_objects as usize] {
                        put(s, &mut n);
                    }
                }
            } else if !self.ajoc_known || ai.static_dmx != 0 {
                put(CH_L, &mut n);
                put(CH_R, &mut n);
                put(CH_C, &mut n);
                if !self.ajoc_known || ai.lfe != 0 {
                    put(CH_LFE, &mut n);
                }
                put(CH_LS, &mut n);
                put(CH_RS, &mut n);
            } else {
                if ai.lfe != 0 {
                    put(CH_LFE, &mut n);
                }
                let row = SL[if nd < 8 { nd.max(0) as usize } else { 7 }];
                let mut i = 0;
                while (i as i32) < nd && i < 7 {
                    put(row[i], &mut n);
                    i += 1;
                }
            }
            self.el_mask = 0;
            for i in 0..n {
                self.el_mask |= 1 << slot[i];
            }
        } else if element == ELEMENT_ICE {
            let pr = self.cfg.present;
            if pr & 16 != 0 {
                self.ice_back4 = pr & 1;
                self.ice_top = (pr >> 2) & 3;
            } else if !self.ice_known {
                self.ice_back4 = 1;
                self.ice_top = 3;
            }
            n = ice_slots(self.ch_mode, self.ice_back4, self.ice_top, &mut slot);
            self.el_mask = (1 << CH_L)
                | (1 << CH_R)
                | (1 << CH_C)
                | (1 << CH_LS)
                | (1 << CH_RS)
                | (1 << CH_X1)
                | (1 << CH_X2);
            if self.ch_mode == 12 || self.ch_mode == 14 {
                self.el_mask |= 1 << CH_LFE;
            }
        } else {
            n = element_slots(element, self.ch_mode, &mut slot);
            self.el_mask = 0;
            for i in 0..n {
                self.el_mask |= 1 << slot[i];
            }
        }
        if self.cfg.channels == 2 && n > 2 && (self.el_mask & 3) == 3 && element != ELEMENT_AJOC {
            n = 2;
            slot[0] = CH_L;
            slot[1] = CH_R;
        }
        self.n_ch = n;
        for i in 0..NOUT {
            self.out_ch[i] = if i < n { slot[i] } else { i };
        }
        self.n_lay = if self.cfg.layout != 0 {
            render::layout_channels(self.cfg.layout)
        } else {
            n
        };
        if element == ELEMENT_AJOC {
            self.n_lay = render::layout_channels(self.ajoc_layout());
        }
        self.ajoc_full = false;
        if element == ELEMENT_AJOC
            && self.ajoc_known
            && !self.cfg.ajoc_core
            && self.ajoc_info.kind == 1
        {
            self.ajoc_full = true;
            if self.ajx.is_none() {
                self.ajx = Some(Box::new(AjocFull::new(&self.ajoc_info, self.ajoc_layout())));
            }
            self.n_ch = self.n_lay;
            let lay = self.ajoc_layout();
            lay_slots(lay, &mut self.out_ch);
        }
        if element == ELEMENT_AJOC && self.ajf.is_empty() {
            self.ajf = (0..self.rec_cap + 2)
                .map(|_| AjocFrame::default())
                .collect();
        }
        self.render_update();
        self.pair_ch = [[CH_L, CH_R], [CH_LS, CH_RS], [CH_C, CH_C], [CH_X1, CH_X2]];
        if element == ELEMENT_7X && (self.ch_mode == 7 || self.ch_mode == 8) {
            self.pair_ch[1] = [CH_X1, CH_X2];
            self.pair_ch[3] = [CH_LS, CH_RS];
        }
        let rf = ref_peak(element);
        self.guard.floor = G_FLOOR_FRAC * rf;
        self.guard.init = G_INIT_FRAC * rf;
    }

    /// adopt the stream's rate: frame length, num_aspx_timeslots, the filterbank and the pairs' time grid
    pub(super) fn set_rate(&mut self, fs: i32, fri: i32) {
        let fl = frame_len_base(fs, fri);
        self.rate_known = true;
        self.fs = fs;
        self.fri = fri;
        self.books.fl = fl;
        self.nats = if fl >= 1536 { fl / 128 } else { fl / 64 };
        if fl != self.fl {
            self.fl = fl;
            for k in 0..NCH {
                self.fb[k].clear();
                self.fb[k].n_full = fl;
            }
            for k in 0..NPAIR {
                self.pair[k].init(fl);
                self.pair_active[k] = false;
            }
            if let Some(x) = self.ajx.as_mut() {
                x.reset();
            }
            // frames concealed before the rate was known and not synthesised yet take the stream's frame length
            for j in self.rec_first..self.rec_first + self.rec_n as i64 {
                let r = &mut self.recs[(j % self.rec_cap as i64) as usize];
                if r.i.code != 0 {
                    for k in 0..NCH {
                        r.i.nwin[k] = 1;
                        r.i.wlen[k][0] = fl;
                        r.win[k * FRAME..(k + 1) * FRAME]
                            .iter_mut()
                            .for_each(|v| *v = 0.0);
                    }
                }
            }
        }
    }

    /// which channels a frame synthesises
    pub(super) fn chan_mask(&self, acpl3: bool) -> u32 {
        if self.element == ELEMENT_AJOC {
            return self.el_mask;
        }
        if self.element == ELEMENT_PAIR || self.n_ch == 2 {
            return (1 << CH_L) | (1 << CH_R);
        }
        if acpl3 {
            return (1 << CH_L) | (1 << CH_R) | (1 << CH_LFE);
        }
        self.el_mask
    }

    /// everything that belongs to one stream (not the config or tables)
    pub(super) fn stream_reset(&mut self) {
        self.pend.clear();
        self.rate_known = false;
        self.rs_fixed = false;
        self.cdmx_held = Cdmx::default();
        self.obj = ObjState::default();
        self.or_init = false;
        self.fs = -1;
        self.fri = -1;
        self.fl = DEFAULT_FRAME as i32;
        self.books.fl = DEFAULT_FRAME as i32;
        self.nats = DEFAULT_FRAME as i32 / 128;
        self.has_syn_tab = [false; NPAIR];
        self.acpl3 = false;
        self.acpl1 = 0;
        self.has_pcfg1 = false;
        self.aq1 = [Acpl1Q::default(); 4];
        self.have_shape = false;
        self.mode = -1;
        self.seq_prev = -1;
        self.relearn = Relearn::default();
        self.has_cfg = false;
        self.has_pcfg = false;
        self.fstate = AspxState::default();
        self.aq = AcplQState::default();
        self.late_done = false;
        self.has_raw = false;
        self.n_in = 0;
        self.n_parsed = 0;
        self.rec_first = 0;
        self.rec_n = 0;
        for f in self.fb.iter_mut() {
            f.clear();
            f.n_full = DEFAULT_FRAME as i32;
        }
        self.n_synth = 0;
        for k in 0..NCH {
            self.core_prev[k].iter_mut().for_each(|v| *v = 0.0);
            self.core_tail[k].iter_mut().for_each(|v| *v = 0.0);
        }
        for i in 0..NPAIR {
            self.pair[i].reset();
            self.pair_active[i] = false;
            self.path_on[i] = false;
            self.pair_start[i] = 0;
        }
        self.finished = false;
        self.ring_n = 0;
        self.ring_first = 0;
        let (fl, ini) = (self.guard.floor, self.guard.init);
        self.guard = Guard::default();
        self.guard.floor = fl;
        self.guard.init = ini;
        if self.element != 0 {
            self.set_element(self.element);
        }
        for r in self.rs.iter_mut() {
            *r = RsState::default();
        }
        self.flushing = false;
    }

    // ------------------------------------------------------------ records
    pub(super) fn rec_slot(&self, index: i64) -> Option<usize> {
        let k = index - self.rec_first;
        if k < 0 || k >= self.rec_n as i64 {
            return None;
        }
        Some((index % self.rec_cap as i64) as usize)
    }

    pub(super) fn rec_new(&mut self, index: i64) -> usize {
        let s = (index % self.rec_cap as i64) as usize;
        let r = &mut self.recs[s].i;
        *r = RecInfo::default();
        r.index = index;
        r.seq = -1;
        if self.rec_n == 0 {
            self.rec_first = index;
        }
        self.rec_n += 1;
        s
    }

    /// a concealed frame: one zero window per channel, A-SPX muted
    pub(super) fn rec_conceal(&mut self, s: usize, code: u8) {
        let mask = self.chan_mask(self.acpl3);
        let fl = self.fl as usize;
        let r = &mut self.recs[s];
        r.i.code = code;
        r.i.mask = mask;
        for k in 0..NCH {
            r.i.nwin[k] = 1;
            r.i.wlen[k][0] = fl as i32;
            r.win[k * FRAME..k * FRAME + fl]
                .iter_mut()
                .for_each(|v| *v = 0.0);
        }
        af_kinds(&mut r.i, GRP_CONCEALED);
        r.i.has_obj = false;
        for k in 0..NPAIR {
            r.i.af[k].has_tab = false;
        }
        r.i.de.kind = DE_HOLD;
        r.i.seq_jump = false;
    }

    // ------------------------------------------------------------ late
    pub(super) fn add_pending(&mut self, index: i64, sub: &[u8], ifr: bool) {
        if self.pend.len() >= MAX_PENDING {
            return;
        }
        let e = &self.el;
        self.pend.push(Pending {
            index,
            sub: sub.to_vec(),
            bits: e.bits_end,
            start: e.audio_start,
            size: e.audio_size,
            ifr,
            acpl3: e.acpl3,
            n_acpl1: e.n_acpl1,
            n_blocks: e.n_blocks,
            blk_grp: e.blk_grp,
            blk_two: e.blk_two,
        });
    }

    /// one frame of the late check: Some(true) closes, Some(false) not, None not judged
    pub(super) fn late_one(&self, pd: &Pending, st: &mut AspxState) -> Option<bool> {
        let mut b = Bits::new(&pd.sub, e::ASPX_PARSE);
        b.p = pd.bits;
        let r: R<Option<bool>> = (|| {
            let mut g = AspxGrp::default();
            for i in 0..pd.n_blocks.max(0) as usize {
                aspx::aspx_data(
                    &mut b,
                    &self.abk,
                    &self.acfg,
                    self.nats,
                    pd.ifr,
                    pd.blk_two[i] != 0,
                    st,
                    pd.blk_grp[i] as usize,
                    &mut g,
                    None,
                )?;
            }
            if pd.acpl3 || pd.n_acpl1 != 0 {
                if if pd.acpl3 {
                    !self.has_pcfg
                } else {
                    !self.has_pcfg1
                } {
                    return Ok(None);
                }
                b.eof_code = e::ACPL_PARSE;
                if pd.acpl3 {
                    aspx::acpl_data_2ch(&mut b, &self.abk, &self.pcfg, None, None)?;
                }
                for _ in 0..pd.n_acpl1.max(0) {
                    aspx::acpl_data_1ch(&mut b, &self.abk, &self.pcfg1, None, None)?;
                }
            }
            let stop = pd.start + 8 * pd.size;
            Ok(Some(b.p <= stop && b.p + 7 >= stop))
        })();
        r.unwrap_or(Some(false))
    }
}
