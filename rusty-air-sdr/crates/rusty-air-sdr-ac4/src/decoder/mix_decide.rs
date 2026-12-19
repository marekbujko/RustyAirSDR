// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Decoder {
    // ------------------------------------------------------------ mixing
    /// mix.probe / MixDecoder: at the first frame whose TOC parses, open a decoder for every other channel-coded
    /// substream of the presentation and bring it up to the frames fed so far (as lost frames)
    pub(super) fn mix_decide(&mut self, data: Option<&[u8]>) {
        let Some(t) = toc_try(data) else { return };
        self.mix_decided = true;
        let pi = choose_pres(&self.cfg, &t);
        let s = toc::audio_substreams(&t, pi, MIX_MAX);
        let n = s.len();
        if n < 2 {
            return;
        }
        let mut order: Vec<i64> = Vec::new();
        for k in 0..n {
            if !order.contains(&s[k].1) {
                order.push(s[k].1);
            }
        }
        let mut kmain = 0;
        for k in (0..n).rev() {
            if toc::substream_type(&t, pi, s[k].1) == 0 {
                kmain = k;
            }
        }
        let version = t.pres[pi as usize].version;
        self.mix_version = version;
        self.cfg.substream = kmain as i32;
        self.mix_n = 0;
        let mut obj_lay;
        {
            let m = &s[kmain].0;
            obj_lay = if self.cfg.layout != 0 {
                self.cfg.layout
            } else {
                LAYOUT_5_1
            };
            if m.kind == 0 {
                let el = element_of_cm(m.channel_mode, version);
                if el == ELEMENT_PAIR {
                    obj_lay = LAYOUT_2_0;
                } else if el == ELEMENT_5X {
                    obj_lay = LAYOUT_5_1;
                } else if el == ELEMENT_7X && m.channel_mode == 6 {
                    obj_lay = LAYOUT_7_1;
                } else if el == ELEMENT_ICE
                    && (m.channel_mode == 12 || m.channel_mode == 14)
                    && m.centre != 0
                    && m.top == 3
                {
                    obj_lay = if m.back4 != 0 {
                        LAYOUT_7_1_4
                    } else {
                        LAYOUT_5_1_4
                    };
                }
            } else {
                self.cfg.ajoc_core = true;
                self.objmix = true;
                let lay = self.ajoc_layout();
                lay_slots(lay, &mut self.lay_slot);
            }
        }
        for k in 0..n {
            let slot = if k == kmain { 0 } else { self.kid.len() + 1 };
            self.mix_type[slot] = toc::substream_type(&t, pi, s[k].1);
            for (i, g) in order.iter().enumerate() {
                if *g == s[k].1 {
                    self.mix_sg[slot] = i;
                }
            }
            if slot > 0 {
                let sk = &s[k].0;
                let mut c = self.cfg.clone();
                c.element = if sk.kind != 0 {
                    ELEMENT_AJOC
                } else {
                    element_of_cm(sk.channel_mode, version)
                };
                c.ch_mode = if c.element == ELEMENT_7X || c.element == ELEMENT_ICE {
                    sk.channel_mode as i32
                } else {
                    0
                };
                c.present = if c.element == ELEMENT_ICE {
                    16 | (if sk.back4 != 0 { 1 } else { 0 })
                        | (if sk.centre != 0 { 2 } else { 0 })
                        | (sk.top << 2)
                } else {
                    0
                };
                c.layout = if c.element == ELEMENT_AJOC {
                    obj_lay
                } else {
                    0
                };
                c.ajoc_core = true;
                c.channels = 0;
                c.internal_rate = true;
                c.loudness = false;
                c.substream = k as i32;
                c.no_mix = true;
                let kd = if c.element == ELEMENT_AUTO {
                    None
                } else {
                    Decoder::new(&c)
                };
                let Some(mut kd) = kd else {
                    // not decodable: the main substream only
                    self.kid.clear();
                    self.kid_out.clear();
                    self.kid_have.clear();
                    self.cfg.substream = 0;
                    return;
                };
                let mut ko = Frame::default();
                for _ in 0..self.n_in - 1 {
                    kd.decode_frame(None, &mut ko);
                }
                self.kid.push(kd);
                self.kid_out.push(ko);
                self.kid_have.push(false);
            }
        }
        self.mix_n = n;
        self.mix_n_sg = order.len().min(MAX_SG);
    }

    /// MixDecoder.gains + decode_pass for one output frame: o.pcm becomes the mix
    pub(super) fn mix_frame(&mut self, o: &mut OutF, out: &mut Frame) {
        let mut y = vec![vec![0.0f64; FRAME]; NOUT];
        let mut has_assoc = false;
        let mut conc = 0usize;
        let m = o.meta;
        let nd = if self.objmix { self.n_lay } else { self.n_ch };
        let dslot: [usize; NOUT] = if self.objmix {
            self.lay_slot
        } else {
            self.out_ch
        };
        let mut dmask = 0u32;
        for c in 0..nd {
            dmask |= 1 << dslot[c];
        }
        if m.valid {
            if m.sg_state == 2 {
                for i in 0..self.mix_n_sg {
                    self.mix_sgdb[i] = if (i as i32) < m.n_sg { m.sg[i] } else { 0.0 };
                }
            }
            if m.has_assoc {
                self.mix_has_assoc = true;
                self.mix_sc = m.sc;
                self.mix_has_sc = m.has_sc;
            }
        }
        for s in 0..self.mix_n {
            if self.mix_type[s] == 2 {
                has_assoc = true;
            }
        }
        let n = o.n;
        for s in 0..self.mix_n {
            let mut gm = [[0.0f64; NOUT]; NOUT];
            let n_src: usize;
            let mut src_slot = [0usize; NOUT];
            if s == 0 {
                n_src = nd;
                src_slot[..n_src].copy_from_slice(&dslot[..n_src]);
            } else {
                let k = &self.kid[s - 1];
                let ko = &self.kid_out[s - 1];
                if !self.kid_have[s - 1] || ko.index != o.index {
                    continue;
                }
                if ko.status != Status::Ok {
                    conc = s;
                }
                n_src = ko.n_channels;
                src_slot[..n_src].copy_from_slice(&k.out_ch[..n_src]);
                if k.element == ELEMENT_AJOC && !k.ajoc_full {
                    lay_slots(k.ajoc_layout(), &mut src_slot);
                }
            }
            if n_src == 1
                && src_slot[0] == CH_C
                && ((self.mix_type[s] == 2 && self.mix_has_assoc && self.mix_has_sc[3])
                    || dmask & (1 << CH_C) == 0)
            {
                let mut pg = [0.0f64; NOUT];
                let ang = if self.mix_type[s] == 2 && self.mix_has_assoc && self.mix_has_sc[3] {
                    self.mix_sc[3]
                } else {
                    0.0
                };
                pan_gains(ang, dmask, &mut pg);
                for c in 0..nd {
                    gm[c][0] = pg[dslot[c]];
                }
            } else {
                for c in 0..nd {
                    for j in 0..n_src {
                        if src_slot[j] == dslot[c] {
                            gm[c][j] = 1.0;
                        }
                    }
                }
            }
            {
                let g = mix_db(self.mix_sgdb[self.mix_sg[s]]);
                for c in 0..nd {
                    for j in 0..n_src {
                        gm[c][j] *= g;
                    }
                }
                if self.mix_type[s] == 2 {
                    let ga = mix_db(if self.cfg.assoc_gain < 0.0 {
                        self.cfg.assoc_gain
                    } else {
                        0.0
                    });
                    for c in 0..nd {
                        for j in 0..n_src {
                            gm[c][j] *= ga;
                        }
                    }
                }
            }
            if self.mix_has_assoc && has_assoc && (self.mix_type[s] == 0 || self.mix_type[s] == 1) {
                // 4.8.3.17: centre (sc[1]), then L / R (sc[2]), then every channel (sc[0], scale_main)
                for i in [1usize, 2, 0] {
                    if !self.mix_has_sc[i] {
                        continue;
                    }
                    let g = mix_db(self.mix_sc[i]);
                    for c in 0..nd {
                        let sl = dslot[c];
                        if i == 0
                            || (i == 2 && (sl == CH_L || sl == CH_R))
                            || (i == 1 && sl == CH_C)
                        {
                            for j in 0..n_src {
                                gm[c][j] *= g;
                            }
                        }
                    }
                }
            }
            if self.mix_version >= 1 {
                for c in 0..nd {
                    for j in 0..n_src {
                        gm[c][j] /= self.mix_n as f64;
                    }
                }
            }
            let src: Vec<&[f64]> = if s == 0 {
                o.pcm[..n_src].iter().map(|v| &v[..]).collect()
            } else {
                self.kid_out[s - 1].pcm[..n_src]
                    .iter()
                    .map(|v| &v[..])
                    .collect()
            };
            // a changed matrix crossfades over the frame
            let mut same = self.mix_gn[s] == n_src;
            for c in 0..nd {
                if !same {
                    break;
                }
                for j in 0..n_src {
                    if gm[c][j] != self.mix_gprev[s][c][j] {
                        same = false;
                    }
                }
            }
            if !self.mix_ghas[s] || same || self.mix_gn[s] != n_src {
                for c in 0..nd {
                    for j in 0..n_src {
                        if gm[c][j] != 0.0 {
                            for i in 0..n {
                                y[c][i] += src[j][i] * gm[c][j];
                            }
                        }
                    }
                }
            } else {
                for c in 0..nd {
                    for j in 0..n_src {
                        let p = if j < self.mix_gn[s] {
                            self.mix_gprev[s][c][j]
                        } else {
                            0.0
                        };
                        if gm[c][j] == 0.0 && p == 0.0 {
                            continue;
                        }
                        for i in 0..n {
                            let w = (i as f64 + 0.5) / n as f64;
                            y[c][i] += src[j][i] * (p + (gm[c][j] - p) * w);
                        }
                    }
                }
            }
            for c in 0..NOUT {
                self.mix_gprev[s][c] = gm[c];
            }
            self.mix_gn[s] = n_src;
            self.mix_ghas[s] = true;
        }
        for c in 0..nd {
            o.pcm[c][..n].copy_from_slice(&y[c][..n]);
        }
        if conc != 0 && out.status == Status::Ok {
            out.status = Status::Concealed;
            out.reason = self.kid_out[conc - 1].reason;
            self.st.n_ok -= 1;
            self.st.n_concealed += 1;
        }
    }
}

pub(super) fn tp_limit(g: &Guard, t: f64, margin: f64) -> f64 {
    let off = if g.tp_off < 0.0 { g.tp_off } else { 0.0 };
    full_scale() * 10f64.powf((t + off + margin) / 20.0)
}

/// frame peak over the output channels (np max: NaN propagates; then non-finite -> inf)
pub(super) fn frame_peak(pcm: &[Vec<f64>], n_ch: usize, fl: usize) -> f64 {
    let mut m = 0.0f64;
    for c in 0..n_ch {
        for i in 0..fl {
            let a = pcm[c][i].abs();
            if !(a <= m) {
                if a.is_nan() {
                    return f64::INFINITY;
                }
                m = a;
            }
        }
    }
    if m.is_finite() { m } else { f64::INFINITY }
}

/// core_for_bursts for one frame of one pair: the burst guard and the aspx.level check -> (aspx.level, plays core)
pub(super) fn bursts(
    fl: usize,
    element: i32,
    hot_left: &mut i32,
    n_burst: &mut i64,
    y: &mut [Vec<f64>; 2],
    dc: &[Vec<f64>; 2],
    sq: &mut [f64],
) -> (bool, bool) {
    let limit = 2.0 * full_scale();
    let floor_ = HF_MIN_FRAC * ref_peak(element);
    let mut pk = 0.0f64;
    let mut over = false;
    for c in 0..2 {
        let (rh, hm) = np_frame_stats(&y[c][..fl], sq);
        let (rc, _) = np_frame_stats(&dc[c][..fl], sq);
        pk = if c == 0 {
            hm
        } else if pk.is_nan() {
            pk
        } else if hm.is_nan() {
            hm
        } else if hm > pk {
            hm
        } else {
            pk
        };
        if !(rh <= MAX_HF_RATIO * rc) && !(hm <= floor_) {
            over = true;
        }
    }
    let hot = pk > limit || over;
    let mut bad = false;
    if hot {
        bad = true;
        *hot_left = HF_TAIL;
    } else if *hot_left != 0 {
        bad = true;
        *hot_left -= 1;
    }
    if bad {
        *n_burst += 1;
        for c in 0..2 {
            y[c][..fl].copy_from_slice(&dc[c][..fl]);
        }
    }
    (over, bad)
}

/// the windows of tracks a and b of a record's window buffer, both mutable
pub(super) fn win_pair(win: &mut [f64], a: usize, b: usize) -> (&mut [f64], &mut [f64]) {
    let (x, y) = two_mut_chunks(win, a, b);
    (x, y)
}

pub(super) fn two_mut_chunks(win: &mut [f64], a: usize, b: usize) -> (&mut [f64], &mut [f64]) {
    assert!(a != b);
    let mut it = win.chunks_mut(FRAME);
    let mut ra = None;
    let mut rb = None;
    for (i, c) in it.by_ref().enumerate() {
        if i == a {
            ra = Some(c);
        } else if i == b {
            rb = Some(c);
        }
    }
    (ra.unwrap(), rb.unwrap())
}

impl OutF {
    pub(super) fn empty() -> OutF {
        OutF {
            index: 0,
            code: 0,
            unknown: false,
            seq: 0,
            iframe: false,
            seq_jump: false,
            forced: false,
            aspx_flag: false,
            tp_fired: false,
            pk: 0.0,
            ok: false,
            n: 0,
            meta: Meta::default(),
            has_obj: false,
            n_dev: 0,
            dev: [[0; 2]; OAMD_NB],
            dblk: Vec::new(),
            pcm: Vec::new(),
        }
    }
}
