// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Decoder {
    /// The stereo / multichannel processing steps of the element on the channels it needs (parse_body's else branch).
    pub(super) fn joint_steps(&mut self, need: u32) {
        let e_ = &*self.el;
        for i in 0..e_.n_steps {
            let nk = e_.steps[i].nk as usize;
            let mut n = 0usize;
            let mut all = true;
            for j in 0..nk {
                let k = e_.steps[i].key[j];
                if need & (1 << k) == 0 {
                    all = false;
                }
                if self.spec_n[k] > n {
                    n = self.spec_n[k];
                }
            }
            if !all {
                continue;
            }
            for j in 0..nk {
                let k = e_.steps[i].key[j];
                let sn = self.spec_n[k];
                self.spec[k][sn..n].iter_mut().for_each(|v| *v = 0.0);
                self.spec_n[k] = n;
            }
            let mut tr: Vec<Vec<f64>> = (0..nk)
                .map(|j| std::mem::take(&mut self.spec[e_.steps[i].key[j]]))
                .collect();
            matrix(
                &mut tr,
                n,
                e_.steps[i].kind,
                e_.steps[i].matsel,
                &e_.st[e_.steps[i].st0 as usize..],
                &e_.fr[e_.steps[i].key[0]],
            );
            for (j, v) in tr.into_iter().enumerate() {
                self.spec[e_.steps[i].key[j]] = v;
            }
        }
    }

    /// stream.py _pres_metadata / _v0_metadata into record s
    pub(super) fn read_meta(&mut self, t: &Toc, data: &[u8], sub: &[u8], ifr: bool, s: usize) {
        let pi = choose_pres(&self.cfg, t);
        let cs = chosen_sub(&self.cfg, t);
        let pp = if pi >= 0 && (pi as usize) < t.n_pres() {
            Some(&t.pres[pi as usize])
        } else {
            None
        };
        self.recs[s].i.meta.valid = false;
        self.v0 = pp.is_some_and(|p| p.v0 != 0);
        self.sus0 = cs.is_some_and(|c| c.kind == 0 && c.sus_ver == 0);
        let (Some(pp), Some(cs)) = (pp, cs) else {
            return;
        };
        let fl = self.fl;
        if pp.v0 != 0 {
            const CM: [i32; 8] = [4, 4, 1, 0, 2, 3, 6, 12];
            let ss = toc::audio_substreams(t, pi, 8);
            let (mut as_, mut ds_) = (None::<usize>, None::<usize>);
            for (j, x) in ss.iter().enumerate() {
                let ty = toc::substream_type(t, pi, x.1);
                if ty == 2 && as_.is_none() {
                    as_ = Some(j);
                }
                if ty == 1 && ds_.is_none() {
                    ds_ = Some(j);
                }
            }
            // identity of substreams by their position in the TOC (the C compares pointers)
            let same = |a: Option<usize>, x: &TocSub| {
                a.is_some_and(|j| ss[j].0.index == x.index && ss[j].0.kind == x.kind)
            };
            let dn = if as_.is_some() {
                as_
            } else if (pp.config == 0 || pp.config == 3) && ds_.is_some() {
                ds_
            } else {
                None
            };
            let r = match dn {
                None => {
                    let cm = if self.element == ELEMENT_7X || self.element == ELEMENT_ICE {
                        self.ch_mode
                    } else if self.element < 8 {
                        CM[self.element as usize]
                    } else {
                        cs.channel_mode as i32
                    };
                    v0_sub_metadata(
                        sub,
                        cm,
                        ifr,
                        same(as_, &cs),
                        same(ds_, &cs),
                        true,
                        &mut self.drc_state,
                        &self.drc_hcb,
                        fl,
                    )
                }
                Some(j) => {
                    let dsub = ss[j].0;
                    match sub_bytes(t, data, dsub.index) {
                        None => None,
                        Some(dp) => v0_sub_metadata(
                            dp,
                            dsub.channel_mode as i32,
                            dsub.ndot != 0,
                            Some(j) == as_,
                            Some(j) == ds_,
                            true,
                            &mut self.drc_state,
                            &self.drc_hcb,
                            fl,
                        ),
                    }
                }
            };
            match r {
                Some((m, _)) => self.recs[s].i.meta = m,
                None => self.recs[s].i.meta.valid = false,
            }
        } else if pp.pres_substream >= 0
            && pp.pres_substream < t.n_substreams
            && pp.pres_substream < t.n_sizes as i64
        {
            let len = data.len();
            let mut po = t.toc_bytes.wrapping_add(t.payload_base as usize);
            for i in 0..pp.pres_substream as usize {
                po = po.wrapping_add(t.sizes[i] as usize);
            }
            if po > len {
                po = len;
            }
            let pl = (t.sizes[pp.pres_substream as usize] as usize).min(len - po);
            // metadata.pres_modes_of: the presentation's channel modes for custom_dmx_data
            let mut pm = [-1i32, 0, 0, 0, 0];
            let ss = toc::audio_substreams(t, pi, 8);
            for (q, _) in ss.iter() {
                if q.kind != 0 {
                    continue;
                }
                if q.channel_mode > pm[0] as i64 {
                    pm[0] = q.channel_mode as i32;
                }
                if (11..=14).contains(&q.channel_mode) {
                    if q.back4 != 0 {
                        pm[2] = 1;
                    }
                    if q.top == 3 {
                        pm[3] = 2;
                    } else if (q.top == 1 || q.top == 2) && pm[3] < 1 {
                        pm[3] = 1;
                    }
                }
            }
            if ss.is_empty() && cs.kind == 0 {
                pm[0] = cs.channel_mode as i32;
                if (11..=14).contains(&pm[0]) {
                    pm[2] = cs.back4;
                    pm[3] = if cs.top == 3 {
                        2
                    } else if cs.top != 0 {
                        1
                    } else {
                        0
                    };
                }
            }
            pm[1] = if pm[0] == 11 || pm[0] == 13 {
                5
            } else if pm[0] == 12 || pm[0] == 14 {
                6
            } else {
                -1
            };
            pm[4] = (pm[0] == 4
                || pm[0] == 6
                || pm[0] == 8
                || pm[0] == 10
                || pm[0] == 12
                || pm[0] == 14) as i32;
            let have_pm = pm[0] >= 0;
            let r = pres_metadata(
                &data[po..po + pl],
                pp.b_alternative != 0,
                pp.b_pres_ndot != 0,
                t.n_substreams,
                &mut self.drc_state,
                &self.drc_hcb,
                cs.channel_mode as i32,
                fl,
                pp.n_sg,
                if have_pm { Some(&pm) } else { None },
            );
            match r {
                Some(m) => self.recs[s].i.meta = m,
                None => self.recs[s].i.meta = Meta::default(),
            }
        }
    }

    /// parse the held raw frame (its successor nx, or none) into a record
    pub(super) fn parse_held(&mut self, nx: Option<&[u8]>, has_next: bool) {
        let index = self.n_parsed;
        self.n_parsed += 1;
        let s = self.rec_new(index);
        let raw = std::mem::take(&mut self.raw);
        let data = if self.raw_null { None } else { Some(&raw[..]) };
        if self.element == 0 {
            let tt = data
                .filter(|d| !d.is_empty() && d.len() <= MAX_FRAME_BYTES)
                .and_then(|d| toc_try(Some(d)));
            let el = tt
                .as_ref()
                .map(|t| element_of_toc(&self.cfg, t))
                .unwrap_or(ELEMENT_AUTO);
            if let Some(tt) = tt.as_ref() {
                if (el == ELEMENT_7X || el == ELEMENT_ICE) && self.cfg.ch_mode == 0 {
                    self.ch_mode = ch_mode_of_toc(&self.cfg, tt);
                }
                if el == ELEMENT_ICE {
                    if let Some(cs) = chosen_sub(&self.cfg, tt) {
                        self.ice_back4 = cs.back4;
                        self.ice_top = cs.top;
                        self.ice_known = true;
                    }
                }
                if el == ELEMENT_AJOC {
                    if let Some(cs) = chosen_sub(&self.cfg, tt) {
                        self.ajoc_info = cs;
                        self.ajoc_known = true;
                    }
                }
            }
            if el != ELEMENT_AUTO {
                self.set_element(el);
            }
        }
        if self.element == 0 {
            // nothing known yet: silence, timeline kept
            self.rec_conceal(s, e::UNKNOWN_ELEMENT);
            let r = &mut self.recs[s].i;
            r.unknown = true;
            r.mask = 0;
            af_kinds(r, GRP_NONE);
        } else {
            self.parse_frame(data, nx, has_next, s);
        }
        self.raw = raw;
    }

    // ------------------------------------------------------------ A-SPX stage
    pub(super) fn pair_capable(&self, p: usize) -> bool {
        if self.mode < 0 {
            return false;
        }
        if self.element == ELEMENT_PAIR {
            return p == 0 && self.mode >= 1;
        }
        if p == 0 {
            return self.el_mask & 1 != 0;
        }
        if p == 1 && self.acpl1 != 0 && self.acpl1 != ACPL1_ICE {
            return false;
        }
        if self.element == ELEMENT_AJOC {
            return (self.el_mask >> self.pair_ch[p][0]) & 1 != 0;
        }
        if self.acpl3 || self.n_ch <= 2 {
            return false;
        }
        (self.el_mask >> self.pair_ch[p][0]) & 1 != 0
    }
}
