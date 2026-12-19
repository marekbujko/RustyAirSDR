// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Decoder {
    /// A decoder, or None for a bad config.
    pub fn new(cfg: &Config) -> Option<Decoder> {
        let mut c = cfg.clone();
        if c.channels < 0 || c.channels > NOUT as i32 {
            return None;
        }
        if c.element < ELEMENT_AUTO || c.element > ELEMENT_AJOC {
            return None;
        }
        if c.ch_mode != 0 && (c.ch_mode < 5 || c.ch_mode > 14) {
            return None;
        }
        if c.layout < 0 || c.layout > LAYOUT_7_1_4 || c.stereo_dmx < 0 || c.stereo_dmx > 3 {
            return None;
        }
        if c.element != ELEMENT_AUTO && c.element != ELEMENT_AJOC && c.channels != 0 {
            let mut slot = [0usize; NOUT];
            let cm = if c.ch_mode != 0 { c.ch_mode } else { 12 };
            let n = if c.element == ELEMENT_ICE {
                if c.present & 16 != 0 {
                    ice_slots(cm, c.present & 1, (c.present >> 2) & 3, &mut slot)
                } else {
                    ice_slots(cm, 1, 3, &mut slot)
                }
            } else {
                element_slots(
                    c.element,
                    if c.ch_mode != 0 { c.ch_mode } else { 6 },
                    &mut slot,
                )
            } as i32;
            if c.channels != n && !(c.channels == 2 && n > 2 && c.element != ELEMENT_MONO) {
                return None;
            }
        }
        if c.lookahead == 0 {
            c.lookahead = DEFAULT_LOOKAHEAD;
        }
        if c.lookahead < MIN_LOOKAHEAD || c.lookahead > 100000 {
            return None;
        }
        let n_la = c.lookahead;
        let g = if n_la - 2 < G_WARM as i32 {
            n_la - 2
        } else {
            G_WARM as i32
        };
        let l = n_la - 2 - g;
        let rec_cap = (l + 2) as usize;
        let ring_cap = (g + 3) as usize;
        let mut d = Decoder {
            cfg: c.clone(),
            n_la,
            l,
            g,
            element: 0,
            n_ch: 0,
            ch_mode: 0,
            ice_back4: 0,
            ice_top: 0,
            ice_known: false,
            ajoc_info: TocSub::default(),
            ajoc_known: false,
            obj: ObjState::default(),
            obj_bak: ObjState::default(),
            ajoc_huff: AC4T_AJOC_BOOKS.iter().map(huff).collect(),
            ajf: Vec::new(),
            ajoc_full: false,
            ajx: None,
            ajout: vec![vec![0.0; FRAME]; NOUT],
            ajin_r: vec![vec![[0.0; 64]; MAX_NTS]; AJOC_ND],
            ajin_i: vec![vec![[0.0; 64]; MAX_NTS]; AJOC_ND],
            or_init: false,
            or_n: 0,
            or_k: 0,
            lc_has: [false; LC_N],
            lc: [0.0; LC_N],
            is_dmx: false,
            or_cur: vec![0.0; NOUT * NOUT],
            or_start: vec![0.0; NOUT * NOUT],
            or_tgt: vec![0.0; NOUT * NOUT],
            out_ch: [0; NOUT],
            n_lay: 0,
            rmat: vec![0.0; NOUT * NOUT],
            cdmx_held: Cdmx::default(),
            el_mask: 0,
            pair_ch: [[0; 2]; NPAIR],
            rate_known: false,
            fs: -1,
            fri: -1,
            fl: DEFAULT_FRAME as i32,
            nats: DEFAULT_FRAME as i32 / 128,
            rs_fixed: false,
            rs_up: 0,
            rs_down: 0,
            out_rate: 0,
            drc_hcb: huff(&AC4T_MISC_BOOKS[0]),
            de_hcb: [
                huff(&AC4T_MISC_BOOKS[1]),
                huff(&AC4T_MISC_BOOKS[2]),
                huff(&AC4T_MISC_BOOKS[3]),
                huff(&AC4T_MISC_BOOKS[4]),
            ],
            de_state: DeState::default(),
            drc_state: DrcConfig::default(),
            lev: None,
            books: Books::new(DEFAULT_FRAME as i32),
            abk: AspxBooks::new(),
            fbt: FbTables::new(),
            rsf: Some(RsFilter::new()),
            qmf: QmfTables::new(),
            el: Box::new(Element::default()),
            spec: vec![vec![0.0; FRAME]; NCH],
            spec_n: [0; NCH],
            tmp: vec![0.0; 4 * FRAME],
            acpl3: false,
            acpl1: 0,
            have_shape: false,
            shape: TocShape::default(),
            mode: -1,
            seq_prev: -1,
            relearn: Relearn::default(),
            has_cfg: false,
            acfg: AspxCfg::default(),
            tab: AspxTab::default(),
            has_pcfg: false,
            pcfg: AcplCfg::default(),
            fstate: AspxState::default(),
            aq: AcplQState::default(),
            aq1: [Acpl1Q::default(); 4],
            has_pcfg1: false,
            pcfg1: Acpl1Cfg::default(),
            pend: Vec::new(),
            late_done: false,
            raw: Vec::new(),
            raw_null: false,
            has_raw: false,
            n_in: 0,
            n_parsed: 0,
            recs: (0..rec_cap)
                .map(|_| Rec {
                    i: RecInfo::default(),
                    win: vec![0.0; NCH * FRAME],
                })
                .collect(),
            rec_cap,
            rec_first: 0,
            rec_n: 0,
            fb: (0..NCH).map(|_| FbState::default()).collect(),
            n_synth: 0,
            core: vec![vec![0.0; FRAME]; NCH],
            core_prev: vec![vec![0.0; FRAME]; NCH],
            core_tail: vec![vec![0.0; HF_DELAY]; NCH],
            prev_info: RecInfo::default(),
            pair: (0..NPAIR)
                .map(|_| AspxPair::new(DEFAULT_FRAME as i32))
                .collect(),
            pair_active: [false; NPAIR],
            syn_tab: [AspxTab::default(); NPAIR],
            has_syn_tab: [false; NPAIR],
            pair_start: [0; NPAIR],
            path_on: [false; NPAIR],
            finished: false,
            hf: (0..NPAIR)
                .map(|_| [vec![0.0; FRAME], vec![0.0; FRAME]])
                .collect(),
            reorder: vec![vec![0.0; FRAME]; NOUT],
            dcore: (0..NPAIR)
                .map(|_| [vec![0.0; FRAME], vec![0.0; FRAME]])
                .collect(),
            ring: (0..ring_cap).map(|_| OutF::new()).collect(),
            ring_cap,
            ring_n: 0,
            ring_first: 0,
            guard: Guard::default(),
            rs: (0..NOUT).map(|_| RsState::default()).collect(),
            cur: OutF::new(),
            flushing: false,
            st: Stats::default(),
            sus0: false,
            v0: false,
            mix_decided: false,
            mix_n: 0,
            mix_version: 0,
            objmix: false,
            lay_slot: [0; NOUT],
            mix_gprev: vec![vec![[0.0; NOUT]; NOUT]; MIX_MAX],
            mix_gn: [0; MIX_MAX],
            mix_ghas: [false; MIX_MAX],
            kid: Vec::new(),
            kid_out: Vec::new(),
            kid_have: Vec::new(),
            mix_type: [0; MIX_MAX],
            mix_sg: [0; MIX_MAX],
            mix_n_sg: 0,
            mix_sgdb: [0.0; MAX_SG],
            mix_has_assoc: false,
            mix_has_sc: [false; 4],
            mix_sc: [0.0; 4],
            reasons: [0; e::COUNT as usize],
        };
        if c.element != ELEMENT_AUTO {
            d.set_element(c.element);
        } else {
            d.n_ch = if c.channels != 0 {
                c.channels as usize
            } else {
                2
            };
        }
        if d.element == 0 {
            d.n_lay = if c.layout != 0 {
                render::layout_channels(c.layout)
            } else {
                d.n_ch
            };
        }
        d.stream_reset();
        Some(d)
    }

    /// The channels the decoder gives out (0 while the element is not known).
    pub fn channels(&self) -> usize {
        if self.element != 0 { self.n_lay } else { 0 }
    }

    /// The decoder's delay in frames (the lookahead).
    pub fn delay(&self) -> i32 {
        self.n_la
    }

    /// The resolved element (ELEMENT_*), 0 while not known.
    pub fn element(&self) -> i32 {
        self.element
    }

    pub fn stats(&self) -> Stats {
        let mut s = self.st.clone();
        s.element = self.element;
        s.acpl3 = self.acpl3;
        s.frame_len = if self.rate_known { self.fl } else { 0 };
        s.out_rate = if self.rate_known {
            if self.fs == 0 { 44100 } else { 48000 }
        } else {
            0
        };
        s.aspx = (self.path_on[0] || self.path_on[1] || self.path_on[2]) && self.has_cfg;
        s
    }

    /// The reasons counted so far, in code order: (name, count).
    pub fn reasons(&self) -> Vec<(&'static str, i64)> {
        (1..e::COUNT)
            .filter(|&c| self.reasons[c as usize] != 0)
            .map(|c| (reason_name(c), self.reasons[c as usize]))
            .collect()
    }

    /// the render ids of the decoded output channels
    pub(super) fn render_ids(&self, ids: &mut [i32]) {
        for k in 0..self.n_ch {
            let sl = self.out_ch[k];
            ids[k] = match sl {
                CH_L => RN_L,
                CH_R => RN_R,
                CH_C => RN_C,
                CH_LFE => RN_LFE,
                CH_LS => RN_LS,
                CH_RS => RN_RS,
                CH_LB => RN_LB,
                CH_RB => RN_RB,
                CH_TBL => RN_TBL,
                CH_TBR => RN_TBR,
                CH_X1 | CH_X2 => {
                    let r = sl == CH_X2;
                    if self.element == ELEMENT_ICE
                        || (self.element == ELEMENT_7X && self.ch_mode >= 9)
                    {
                        if r { RN_TFR } else { RN_TFL }
                    } else if self.element == ELEMENT_7X && self.ch_mode >= 7 {
                        if r { RN_RW } else { RN_LW }
                    } else if r {
                        RN_RB
                    } else {
                        RN_LB
                    }
                }
                _ => -1,
            };
        }
    }

    pub(super) fn ajoc_layout(&self) -> i32 {
        if self.cfg.layout != 0 {
            return self.cfg.layout;
        }
        if self.cfg.channels == 2 {
            LAYOUT_2_0
        } else {
            LAYOUT_5_1
        }
    }

    /// decoder.ObjectRenderer._matrix: the downmix objects (states st, or None) to the layout -> m (n_lay x n_ch)
    pub(super) fn obj_matrix(&self, st: Option<&[Obj]>, m: &mut [f64]) {
        let ai = &self.ajoc_info;
        let lay = self.ajoc_layout();
        let lfe = ai.lfe as usize;
        let mut ids = [0i32; NOUT];
        let mut pos = [0usize; AJOC_ND];
        let mut slot_obj = [0i32; NOUT];
        let mut ty = [0i8; NOUT];
        let mut ss = [Obj::zeroed(); NOUT];
        let n = self.n_ch;
        self.render_ids(&mut ids);
        if self.ajoc_known && ai.kind == 2 {
            let mut nl = 0;
            for q in 0..ai.n_types.max(0) as usize {
                if ai.types[q] as i32 == RN_LFE {
                    slot_obj[nl] = q as i32;
                    nl += 1;
                }
            }
            for q in 0..ai.n_types.max(0) as usize {
                if ai.types[q] as i32 != RN_LFE {
                    slot_obj[nl] = q as i32;
                    nl += 1;
                }
            }
            for j in 0..n {
                let k = if j < nl { slot_obj[j] } else { -1 };
                ty[j] = if k >= 0 {
                    ai.types[k as usize]
                } else {
                    OBJ_DYN
                };
                match st {
                    Some(st) if k >= 0 => ss[j] = st[k as usize],
                    _ => ss[j] = Obj::default(),
                }
            }
            obj_matrix_ex(
                &ty[..n],
                st.map(|_| &ss[..n]),
                lay,
                bed_of(ai.obj_bed),
                ai.isf_cfg,
                m,
            );
            return;
        }
        if !self.ajoc_known || ai.static_dmx != 0 {
            render::render_matrix(&ids[..n], lay, None, m);
            return;
        }
        for j in 0..n {
            slot_obj[j] = j as i32;
        }
        ajoc_input_order(n - lfe, &mut pos);
        for j in 0..n - lfe {
            slot_obj[pos[j] + lfe] = (j + lfe) as i32;
        }
        for j in 0..n {
            let k = slot_obj[j] as usize;
            ty[j] = if lfe != 0 {
                if k == 0 {
                    RN_LFE as i8
                } else {
                    ai.dmx_type[k - 1]
                }
            } else {
                ai.dmx_type[k]
            };
            if let Some(st) = st {
                ss[j] = st[k];
            }
        }
        obj_matrix(&ty[..n], st.map(|_| &ss[..n]), lay, m);
    }

    /// objrender.SampleRamp.event
    pub(super) fn or_event(&mut self, st: Option<&[Obj]>, n: i32) {
        let nm = self.n_lay * self.n_ch;
        let mut tgt = std::mem::take(&mut self.or_tgt);
        self.obj_matrix(st, &mut tgt);
        self.or_tgt = tgt;
        if !self.or_init || n <= 0 {
            self.or_cur[..nm].copy_from_slice(&self.or_tgt[..nm]);
            self.or_n = 0;
            self.or_k = 0;
            self.or_init = true;
            return;
        }
        for i in 0..nm {
            self.or_start[i] = self.or_cur[i];
        }
        self.or_n = n;
        self.or_k = 0;
    }

    /// objrender.SampleRamp.apply on samples [i0, i1) of pcm into tmp
    pub(super) fn or_apply(
        &mut self,
        pcm: &[Vec<f64>],
        i0: usize,
        i1: usize,
        tmp: &mut [Vec<f64>],
    ) {
        let no = self.n_lay;
        let nc = self.n_ch;
        let nm = no * nc;
        let mut i = i0;
        let mut m = [0.0f64; NOUT * NOUT];
        while i < i1 {
            if self.or_k < self.or_n {
                let mm = if ((i1 - i) as i32) < self.or_n - self.or_k {
                    (i1 - i) as i32
                } else {
                    self.or_n - self.or_k
                };
                for j in 0..mm as usize {
                    let t = self.or_k as f64 / self.or_n as f64;
                    for q in 0..nm {
                        m[q] = self.or_start[q] + (self.or_tgt[q] - self.or_start[q]) * t;
                    }
                    for c in 0..no {
                        let mut acc = 0.0;
                        for k in 0..nc {
                            acc += m[c * nc + k] * pcm[k][i + j];
                        }
                        tmp[c][i + j] = acc;
                    }
                    self.or_k += 1;
                }
                if self.or_k >= self.or_n {
                    self.or_cur[..nm].copy_from_slice(&self.or_tgt[..nm]);
                } else {
                    let t = self.or_k as f64 / self.or_n as f64;
                    for q in 0..nm {
                        self.or_cur[q] = self.or_start[q] + (self.or_tgt[q] - self.or_start[q]) * t;
                    }
                }
                i += mm as usize;
            } else {
                for c in 0..no {
                    for j in i..i1 {
                        let mut acc = 0.0;
                        for k in 0..nc {
                            acc += pcm[k][j] * self.or_cur[c * nc + k];
                        }
                        tmp[c][j] = acc;
                    }
                }
                break;
            }
        }
    }
}
