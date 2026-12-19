// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Decoder {
    pub(super) fn parse_body(
        &mut self,
        data: Option<&[u8]>,
        nx: Option<&[u8]>,
        has_next: bool,
        s: usize,
        pv: &mut ParseVars,
    ) -> Result<(), u8> {
        let mut changed: u8 = 0;
        let Some(data) = data.filter(|d| d.len() >= MIN_FRAME_BYTES && d.len() <= MAX_FRAME_BYTES)
        else {
            return Err(e::MP4_SIZE);
        };
        let len = data.len();
        let Some(t) = toc_try(Some(data)) else {
            return Err(e::TOC_PARSE);
        };
        self.recs[s].i.seq = t.sequence_counter;
        self.recs[s].i.iframe = t.b_iframe_global != 0;
        if frame_len_base(t.fs_index, t.frame_rate_index) == 0 || t.rate_multi != 0 {
            return Err(e::TOC_UNSUPPORTED);
        }
        if !self.rate_known {
            if has_next {
                match toc_try(nx) {
                    Some(tn)
                        if tn.fs_index == t.fs_index
                            && tn.frame_rate_index == t.frame_rate_index => {}
                    _ => return Err(e::TOC_RATE),
                }
            }
            self.set_rate(t.fs_index, t.frame_rate_index);
        } else if t.fs_index != self.fs || t.frame_rate_index != self.fri {
            return Err(e::TOC_RATE);
        }
        if t.sequence_counter > 1020 {
            return Err(e::TOC_SEQ_RANGE);
        }
        if t.n_sizes < (if t.bitstream_version >= 2 { 2 } else { 1 })
            || t.n_sizes as i64 != t.n_substreams
            || t.toc_bytes as f64 + t.payload_base as f64 + t.sizes_sum > len as f64
            || t.sizes_min < 1
        {
            return Err(e::TOC_SIZES);
        }
        let sh = shape_of(&t);
        if self.have_shape {
            if sh.bv != self.shape.bv {
                changed = e::TOC_VERSION;
            } else if sh.fs != self.shape.fs || sh.fri != self.shape.fri {
                changed = e::TOC_RATE;
            } else if !shape_eq_tail(&sh, &self.shape) {
                changed = e::TOC_SHAPE;
            }
        }
        let seq = t.sequence_counter;
        pv.seq = seq;
        let brk = !seq_continues(seq, self.seq_prev);
        if brk && seq != 0 && has_next {
            let nxt = peek_counter(nx);
            let prev = self.seq_prev;
            if nxt >= 0
                && !seq_continues(nxt, seq)
                && (seq_continues(nxt, prev) || nxt == seq_next(seq_next(prev)))
            {
                pv.resume = seq_prev_of(nxt);
                return Err(e::SEQ_OUTLIER);
            }
        }
        // the audio substream of the chosen presentation
        let Some(cs) = chosen_sub(&self.cfg, &t) else {
            return Err(e::TOC_PRESENTATION);
        };
        let mut o = t.toc_bytes.wrapping_add(t.payload_base as usize);
        for i in 0..cs.index.max(0) as usize {
            o = o.wrapping_add(t.sizes[i] as usize);
        }
        if o > len {
            o = len;
        }
        let sub_len = (t.sizes[cs.index as usize] as usize).min(len - o);
        let sub = &data[o..o + sub_len];
        let ifr = cs.ndot != 0;
        if self.element == ELEMENT_AJOC && !self.ajoc_known {
            if cs.kind != 1 && cs.kind != 2 {
                return Err(e::ELEMENT_PARSE);
            }
            self.ajoc_info = cs;
            self.ajoc_known = true;
            self.set_element(self.element);
        }
        if cs.sf_multiplier >= 0 {
            return Err(e::TOC_UNSUPPORTED);
        }
        let mut b = Bits::new(sub, e::ELEMENT_PARSE);
        {
            let el = &mut *self.el;
            let bk = &self.books;
            match self.element {
                ELEMENT_PAIR => asf::parse_pair(&mut b, bk, ifr, el, None)?,
                ELEMENT_MONO => asf::parse_mono(&mut b, bk, ifr, el, None)?,
                ELEMENT_3_0 => asf::parse_3_0(&mut b, bk, ifr, el, None)?,
                ELEMENT_5_0 => asf::parse_5x_lfe(&mut b, bk, ifr, false, el, None)?,
                ELEMENT_7X => asf::parse_7x(&mut b, bk, ifr, self.ch_mode, el)?,
                ELEMENT_ICE => asf::parse_ice(&mut b, bk, ifr, self.ch_mode, el)?,
                ELEMENT_AJOC => {
                    if !self.ajoc_known {
                        return Err(e::ELEMENT_PARSE);
                    }
                    let ai = &self.ajoc_info;
                    if ai.kind == 2 {
                        asf::parse_objs(&mut b, bk, ifr, ai.n_objects, ai.lfe != 0, el)?;
                    } else {
                        asf::parse_ajoc(
                            &mut b,
                            bk,
                            ifr,
                            ai.lfe != 0,
                            ai.static_dmx != 0,
                            ai.n_dmx,
                            ai.n_umx,
                            el,
                        )?;
                    }
                }
                _ => asf::parse_5x(&mut b, bk, ifr, el)?,
            }
        }
        if changed == 0 && self.mode >= 0 && self.el.mode != self.mode {
            changed = e::ELEMENT_MODE;
        }
        let mut tab_new = AspxTab::default();
        let cfg: Option<AspxCfg> = if self.el.has_aspx_cfg {
            match aspx::aspx_tables(&self.el.aspx_cfg, 0) {
                Some(tb) => tab_new = tb,
                None => return Err(e::ASPX_CONFIG),
            }
            Some(self.el.aspx_cfg)
        } else if self.has_cfg {
            Some(self.acfg)
        } else {
            None
        };
        let acpl3 = self.el.acpl3;
        let acpl1 = self.el.acpl1;
        let has_aspx = self.el.n_blocks > 0;
        let mut end = self.el.bits_end;
        let mut gtab = [AspxTab::default(); NPAIR];
        af_kinds(&mut self.recs[s].i, GRP_NONE);
        if let (Some(cfg), true) = (cfg.as_ref(), has_aspx) {
            let e_ = &*self.el;
            let pc = if e_.has_acpl_cfg {
                Some(e_.acpl_cfg)
            } else if self.has_pcfg {
                Some(self.pcfg)
            } else {
                None
            };
            let pc1 = if e_.has_acpl_cfg {
                Some(e_.acpl1_cfg)
            } else if self.has_pcfg1 {
                Some(self.pcfg1)
            } else {
                None
            };
            let r = &mut self.recs[s].i;
            b.p = e_.bits_end;
            b.eof_code = e::ASPX_PARSE;
            for i in 0..e_.n_blocks.max(0) as usize {
                let g = e_.blk_grp[i] as usize;
                aspx::aspx_data(
                    &mut b,
                    &self.abk,
                    cfg,
                    self.nats,
                    ifr,
                    e_.blk_two[i] != 0,
                    &mut self.fstate,
                    g,
                    &mut r.af[g].g,
                    Some(&mut gtab[g]),
                )?;
                if e_.blk_two[i] == 0 {
                    r.af[g].g.c[1] = r.af[g].g.c[0];
                }
                r.af[g].kind = GRP_DATA;
                if e_.comp_present {
                    set_comp(&mut r.af[g], g, e_, acpl1);
                }
            }
            end = b.p;
            if let (true, Some(pc)) = (acpl3, pc.as_ref()) {
                b.eof_code = e::ACPL_PARSE;
                aspx::acpl_data_2ch(
                    &mut b,
                    &self.abk,
                    pc,
                    Some(&mut self.aq),
                    Some(&mut r.af[0].acpl),
                )?;
                end = b.p;
            }
            if let (true, Some(pc1)) = (acpl1 != 0, pc1.as_ref()) {
                b.eof_code = e::ACPL_PARSE;
                for i in 0..e_.n_acpl1.max(0) as usize {
                    let pg = if acpl1 == ACPL1_ICE {
                        if i < 2 { 1 } else { 3 }
                    } else {
                        0
                    };
                    aspx::acpl_data_1ch(
                        &mut b,
                        &self.abk,
                        pc1,
                        Some(&mut self.aq1[i]),
                        Some(&mut r.af[pg].acpl1[i & 1]),
                    )?;
                    r.af[pg].acpl1_kind = GRP_DATA;
                }
                end = b.p;
            }
        }
        let mut complete = (cfg.is_some() || !has_aspx)
            && (!(acpl3 || acpl1 != 0)
                || self.el.has_acpl_cfg
                || if acpl3 { self.has_pcfg } else { self.has_pcfg1 });
        self.recs[s].i.has_obj = false;
        let ajf_cap = self.ajf.len();
        if self.el.tail == 2 {
            // the objects' metadata: the group's oamd_substream
            let pi = choose_pres(&self.cfg, &t);
            let ss = toc::audio_substreams(&t, pi, MIX_MAX);
            let k = self.cfg.substream.max(0) as usize;
            if k >= ss.len() || ajf_cap == 0 {
                return Err(e::ELEMENT_PARSE);
            }
            let g = &t.groups[ss[k].1 as usize];
            let oi = if g.has_oamd != 0 { g.oamd_index } else { -1 };
            if oi < 0 || oi >= t.n_sizes as i64 || oi as usize >= toc::MAX_SIZES {
                return Err(e::ELEMENT_PARSE);
            }
            let ob_d = sub_bytes(&t, data, oi).unwrap_or(&[]);
            let mut ob = Bits::new(ob_d, e::ELEMENT_PARSE);
            let slot = (self.recs[s].i.index % ajf_cap as i64) as usize;
            objs_tail(
                &mut ob,
                g,
                &ss[k].0,
                g.oamd_ndot != 0,
                t.pres[pi as usize].b_alternative != 0,
                &mut self.obj,
                &mut self.ajf[slot],
            )?;
            self.recs[s].i.has_obj = true;
        } else if self.el.tail != 0 && (cfg.is_some() || !has_aspx) {
            b.p = end;
            b.eof_code = e::ELEMENT_PARSE;
            if ajf_cap == 0 {
                return Err(e::INTERNAL);
            }
            let slot = (self.recs[s].i.index % ajf_cap as i64) as usize;
            ajoc_tail(
                &mut b,
                &self.ajoc_huff,
                &self.ajoc_info,
                ifr,
                &mut self.obj,
                &mut self.ajf[slot],
            )?;
            end = b.p;
            self.recs[s].i.has_obj = true;
        } else if self.el.tail == 1 {
            complete = false;
        }
        // audio_size closure
        {
            let e_ = &*self.el;
            let stop = e_.audio_start + 8 * e_.audio_size;
            if e_.audio_size > sub_len || stop > 8 * sub_len {
                return Err(e::AUDIO_OVERRUN);
            }
            if end > stop {
                return Err(e::AUDIO_CLOSURE);
            }
            if complete && stop - end > 7 {
                return Err(e::AUDIO_CLOSURE);
            }
        }
        if cfg.is_none() && has_aspx && self.el.tail == 0 {
            let idx = self.recs[s].i.index;
            self.add_pending(idx, sub, ifr);
        }
        // dequantise (with the level check)
        let mask = self.chan_mask(acpl3);
        self.recs[s].i.mask = mask;
        let silent = silent_mask(&self.el, mask);
        let need = need_mask(&self.el, mask) & !silent;
        for k in 0..NCH {
            if need & (1 << k) != 0 && self.el.has_ch[k] {
                self.spec_n[k] =
                    packed_spectrum(&self.el.fr[k], &self.el.ch[k], &mut self.spec[k])?;
            }
        }
        // spectral noise fill: one generator per frame, reset from sequence_counter
        {
            let mut rng = SnfRng::default();
            rng.reset(t.sequence_counter);
            let e_ = &*self.el;
            for i in 0..e_.n_order {
                let k = e_.order[i];
                if need & (1 << k) != 0 && e_.has_ch[k] {
                    noise_fill(
                        &e_.fr[k],
                        &e_.ch[k],
                        Some(&mut self.spec[k]),
                        self.spec_n[k] as i32,
                        &mut rng,
                    )?;
                } else {
                    noise_fill(&e_.fr[k], &e_.ch[k], None, 0, &mut rng)?;
                }
            }
        }
        if changed != 0 {
            let mut at_i = ifr;
            if ifr && changed != e::ELEMENT_MODE && has_next {
                at_i = match toc_try(nx) {
                    Some(tn) => shape_eq(&shape_of(&tn), &sh),
                    None => false,
                };
            }
            if !relearn_accept(&mut self.relearn, changed, &sh, self.el.mode, at_i) {
                return Err(changed);
            }
            self.shape = sh;
            self.have_shape = true;
        } else {
            self.relearn.valid = false;
            self.relearn.n = 0;
        }
        // ---- accepted: commit
        let mut first_cfg = false;
        if self.el.has_aspx_cfg {
            first_cfg = !self.has_cfg;
            self.acfg = self.el.aspx_cfg;
            self.tab = tab_new;
            self.has_cfg = true;
        }
        if self.el.has_acpl_cfg && acpl3 {
            self.pcfg = self.el.acpl_cfg;
            self.has_pcfg = true;
        }
        if self.el.has_acpl_cfg && acpl1 != 0 {
            self.pcfg1 = self.el.acpl1_cfg;
            self.has_pcfg1 = true;
        }
        if !self.have_shape {
            self.shape = sh;
            self.have_shape = true;
        }
        self.mode = self.el.mode;
        if acpl3 {
            self.acpl3 = true;
        }
        if acpl1 != 0 {
            self.acpl1 = acpl1;
        }
        for k in 0..NCH {
            if silent & (1 << k) != 0 {
                self.spec_n[k] = 0;
            }
        }
        // stereo processing, ungroup
        if acpl1 == ACPL1_PAIR {
            if (mask & 3) == 3 && silent & (1 << CH_R) == 0 {
                let mut nl = self.spec_n[CH_L];
                let nr = self.spec_n[CH_R];
                if nl != nr {
                    let nm = nl.max(nr);
                    self.spec[CH_L][nl..nm].iter_mut().for_each(|v| *v = 0.0);
                    self.spec[CH_R][nr..nm].iter_mut().for_each(|v| *v = 0.0);
                    self.spec_n[CH_L] = nm;
                    self.spec_n[CH_R] = nm;
                    nl = nm;
                }
                let (a, bb) = two_mut(&mut self.spec, CH_L, CH_R);
                unmix(a, bb, nl, &self.el.st[0], &self.el.fr[CH_L]);
            }
        } else {
            self.joint_steps(need);
        }
        let fl = self.fl;
        {
            let r = &mut self.recs[s];
            let e_ = &*self.el;
            for k in 0..NCH {
                if (mask | need) & (1 << k) == 0 {
                    continue;
                }
                if silent & (1 << k) != 0 {
                    r.i.nwin[k] = 1;
                    r.i.wlen[k][0] = fl;
                    r.win[k * FRAME..k * FRAME + fl as usize]
                        .iter_mut()
                        .for_each(|v| *v = 0.0);
                    continue;
                }
                let fr = &e_.fr[k];
                ungroup(
                    &self.spec[k],
                    self.spec_n[k],
                    fr,
                    &mut r.win[k * FRAME..(k + 1) * FRAME],
                    &mut r.i.wlen[k],
                );
                r.i.nwin[k] = fr.num_windows;
                let sum: i32 = r.i.wlen[k][..fr.num_windows.max(0) as usize].iter().sum();
                if sum != fl {
                    return Err(e::INTERNAL);
                }
            }
            // ASPX_ACPL_1 in 5_X: each side track with its A / B track, per window
            for k in 0..e_.n_side {
                let (ka, kb) = (e_.side[k].ka, e_.side[k].kb);
                if need & (1 << ka) != 0 && need & (1 << kb) != 0 {
                    let lens = r.i.wlen[ka];
                    let nwin = r.i.nwin[ka] as usize;
                    let (wa, wb) = win_pair(&mut r.win, ka, kb);
                    unmix_windows(wa, wb, &lens, nwin, &e_.st[e_.side[k].st], &e_.fr[ka]);
                }
            }
            let cfg = cfg.as_ref();
            for k in 0..NPAIR {
                if r.i.af[k].kind == GRP_DATA {
                    let c = cfg.expect("A-SPX data without a configuration");
                    r.i.af[k].has_tab = true;
                    r.i.af[k].tab = gtab[k];
                    r.i.af[k].preflat = c.preflat;
                    r.i.af[k].interpolation = c.interpolation;
                }
            }
            if mask & (1 << CH_LS) == 0 {
                r.i.af[1].kind = GRP_NONE;
            }
            if mask & (1 << CH_C) == 0 {
                r.i.af[2].kind = GRP_NONE;
            }
        }
        // loudness / DRC metadata of the presentation substream
        self.read_meta(&t, data, sub, ifr, s);
        // dialogue enhancement data of the audio substream's metadata()
        self.recs[s].i.de.kind = DE_NONE;
        if self.cfg.de_level != 0.0 && !self.v0 && !self.sus0 && self.element != ELEMENT_AJOC {
            const CM: [i32; 8] = [4, 4, 1, 0, 2, 3, 6, 12];
            let cm = if self.element == ELEMENT_7X || self.element == ELEMENT_ICE {
                self.ch_mode
            } else {
                CM[self.element as usize]
            };
            let bks = [
                &self.de_hcb[0],
                &self.de_hcb[1],
                &self.de_hcb[2],
                &self.de_hcb[3],
            ];
            let pos = self.el.audio_start + 8 * self.el.audio_size;
            self.recs[s].i.de = de_metadata(sub, pos, cm, ifr, &mut self.de_state, &bks);
        }
        self.recs[s].i.code = 0;
        self.recs[s].i.seq_jump = brk;
        if brk {
            self.st.n_seq_jumps += 1;
        }
        self.seq_prev = seq;
        if first_cfg && !self.late_done {
            self.late_done = true;
            if !self.pend.is_empty() {
                self.late_closure();
            }
        }
        Ok(())
    }
}
