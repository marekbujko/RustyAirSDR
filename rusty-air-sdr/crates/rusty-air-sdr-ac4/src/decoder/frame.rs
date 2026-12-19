// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Frame {
    pub(super) fn clear(&mut self) {
        self.status = Status::Ok;
        self.reason = None;
        self.index = -1;
        self.n_channels = 0;
        self.n_samples = 0;
        for c in self.pcm.iter_mut() {
            c.clear();
        }
        self.sequence_counter = -1;
        self.iframe = false;
        self.seq_jump = false;
        self.sample_rate = 0;
    }
}

pub fn reason(code: u8) -> &'static str {
    reason_name(code)
}

impl OutF {
    pub(super) fn new() -> OutF {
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
            dblk: vec![[Obj::zeroed(); 17]; OAMD_NB],
            pcm: vec![vec![0.0; FRAME]; NOUT],
        }
    }
}

// ------------------------------------------------------------ helpers
pub(super) fn seq_continues(cur: i32, prev: i32) -> bool {
    if prev < 0 {
        return true;
    }
    if cur == prev + 1 {
        return true;
    }
    if cur == 1 && prev == 1020 {
        return true;
    }
    if cur != 0 && prev == 0 {
        return true;
    }
    false
}

pub(super) fn seq_next(c: i32) -> i32 {
    if c < 0 {
        return -1;
    }
    if c == 1020 { 1 } else { c + 1 }
}

pub(super) fn seq_prev_of(c: i32) -> i32 {
    if c < 0 {
        return -1;
    }
    if c <= 1 { 1020 } else { c - 1 }
}

/// robust.peek_counter: -1 when not peekable
pub(super) fn peek_counter(f: Option<&[u8]>) -> i32 {
    let Some(f) = f else { return -1 };
    if f.len() < 2 {
        return -1;
    }
    let v = ((f[0] as u32) << 8) | f[1] as u32;
    if (v >> 14) == 3 {
        return -1;
    }
    ((v >> 4) & 0x3FF) as i32
}

pub(super) fn shape_of(t: &Toc) -> TocShape {
    let mut s = TocShape {
        bv: t.bitstream_version,
        fs: t.fs_index,
        fri: t.frame_rate_index,
        n_pres: t.n_presentations,
        n_cmodes: t.n_cmodes,
        n_sub: t.n_substreams,
        ..Default::default()
    };
    let n = (t.n_cmodes.max(0) as usize).min(toc::MAX_CMODES);
    s.cmodes[..n].copy_from_slice(&t.cmodes[..n]);
    s
}

pub(super) fn shape_eq_tail(a: &TocShape, b: &TocShape) -> bool {
    if a.n_pres != b.n_pres || a.n_cmodes != b.n_cmodes || a.n_sub != b.n_sub {
        return false;
    }
    let n = (a.n_cmodes.max(0) as usize).min(toc::MAX_CMODES);
    a.cmodes[..n] == b.cmodes[..n]
}

pub(super) fn shape_eq(a: &TocShape, b: &TocShape) -> bool {
    a.bv == b.bv && a.fs == b.fs && a.fri == b.fri && shape_eq_tail(a, b)
}

pub(super) fn relearn_accept(
    r: &mut Relearn,
    reason: u8,
    s: &TocShape,
    mode: i32,
    at_iframe: bool,
) -> bool {
    if r.valid && r.reason == reason && r.mode == mode && shape_eq(&r.shape, s) {
        r.n += 1;
    } else {
        r.valid = true;
        r.reason = reason;
        r.shape = *s;
        r.mode = mode;
        r.n = 1;
    }
    if at_iframe || r.n >= RELEARN {
        r.valid = false;
        r.n = 0;
        return true;
    }
    false
}

/// the presentation this decoder takes (TS 103 190-2 4.8.2)
pub(super) fn choose_pres(c: &Config, t: &Toc) -> i32 {
    toc::choose(t, c.presentation - 1, c.presentation_id - 1, &c.language)
}

/// the cfg.substream-th channel-coded substream of the chosen presentation
pub(super) fn chosen_sub(c: &Config, t: &Toc) -> Option<TocSub> {
    let k = c.substream.max(0) as usize;
    let v = toc::audio_substreams(t, choose_pres(c, t), MIX_MAX);
    v.get(k).map(|x| x.0)
}

pub(super) fn element_of_toc(c: &Config, t: &Toc) -> i32 {
    let Some(s) = chosen_sub(c, t) else {
        return ELEMENT_AUTO;
    };
    if s.kind == 1 || s.kind == 2 {
        return ELEMENT_AJOC;
    }
    let cm = s.channel_mode;
    match cm {
        0 => return ELEMENT_MONO,
        1 => return ELEMENT_PAIR,
        2 => return ELEMENT_3_0,
        3 => return ELEMENT_5_0,
        4 => return ELEMENT_5X,
        _ => {}
    }
    if (5..=10).contains(&cm) {
        // presentation_version 2 with a 7.x mode: a channel_pair_element
        let pi = choose_pres(c, t);
        if pi >= 0 && (pi as usize) < t.n_pres() && t.pres[pi as usize].version == 2 {
            return ELEMENT_PAIR;
        }
        return ELEMENT_7X;
    }
    if (11..=14).contains(&cm) {
        return ELEMENT_ICE;
    }
    ELEMENT_AUTO
}

pub(super) fn ch_mode_of_toc(c: &Config, t: &Toc) -> i32 {
    match chosen_sub(c, t) {
        Some(s) if (5..=14).contains(&s.channel_mode) => s.channel_mode as i32,
        _ => 0,
    }
}

/// parse a TOC without side effects
pub(super) fn toc_try(data: Option<&[u8]>) -> Option<Toc> {
    let data = data?;
    if data.is_empty() {
        return None;
    }
    let mut b = Bits::new(data, e::TOC_PARSE);
    let mut t = Toc::default();
    toc::parse(&mut b, &mut t).ok()?;
    Some(t)
}

pub(super) fn toc_probe(data: &[u8]) -> Option<Toc> {
    if data.len() > MAX_FRAME_BYTES {
        return None;
    }
    toc_try(Some(data))
}

/// The element of a stream from one frame's TOC (automatic presentation).
pub fn probe(data: &[u8]) -> i32 {
    probe_config(None, data)
}

/// The element of the presentation cfg chooses.
pub fn probe_config(cfg: Option<&Config>, data: &[u8]) -> i32 {
    let c = cfg.cloned().unwrap_or_default();
    match toc_probe(data) {
        Some(t) => element_of_toc(&c, &t),
        None => ELEMENT_AUTO,
    }
}

/// The 7_X / ICE channel mode of a frame's chosen audio substream, or 0.
pub fn probe_ch_mode(cfg: Option<&Config>, data: &[u8]) -> i32 {
    let c = cfg.cloned().unwrap_or_default();
    let Some(t) = toc_probe(data) else { return 0 };
    if element_of_toc(&c, &t) != ELEMENT_7X && element_of_toc(&c, &t) != ELEMENT_ICE {
        return 0;
    }
    ch_mode_of_toc(&c, &t)
}

/// The immersive presence flags of a frame's chosen audio substream (see Config::present), or 0.
pub fn probe_present(cfg: Option<&Config>, data: &[u8]) -> i32 {
    let c = cfg.cloned().unwrap_or_default();
    let Some(t) = toc_probe(data) else { return 0 };
    match chosen_sub(&c, &t) {
        Some(s) if (11..=14).contains(&s.channel_mode) => {
            16 | (if s.back4 != 0 { 1 } else { 0 })
                | (if s.centre != 0 { 2 } else { 0 })
                | (s.top << 2)
        }
        _ => 0,
    }
}

/// The rate signalling of one frame's TOC: (fs_index, frame_rate_index).
pub fn probe_rate(data: &[u8]) -> Option<(i32, i32)> {
    toc_probe(data).map(|t| (t.fs_index, t.frame_rate_index))
}

/// Tables 83, 84 for a rate: (frame_len, up, down, out_rate, fps).
pub fn rate_info(fs_index: i32, frame_rate_index: i32) -> Option<(i32, i32, i32, i32, f64)> {
    const FPS: [f64; 14] = [
        24000.0 / 1001.0,
        24.0,
        25.0,
        30000.0 / 1001.0,
        30.0,
        48000.0 / 1001.0,
        48.0,
        50.0,
        60000.0 / 1001.0,
        60.0,
        100.0,
        120000.0 / 1001.0,
        120.0,
        48000.0 / 2048.0,
    ];
    let fl = frame_len_base(fs_index, frame_rate_index);
    if fl == 0 {
        return None;
    }
    let (u, dn) = rate_ratio(fs_index, frame_rate_index);
    Some((
        fl,
        u,
        dn,
        if fs_index == 0 { 44100 } else { 48000 },
        FPS[frame_rate_index as usize],
    ))
}

/// The presentations of one frame's TOC, or None when it does not parse.
pub fn presentations(data: &[u8]) -> Option<Vec<Presentation>> {
    let t = toc_probe(data)?;
    let c = Config::default();
    let chosen = choose_pres(&c, &t);
    let mut out = Vec::new();
    for pi in 0..t.n_pres() {
        let p = &t.pres[pi];
        let s = toc::audio_substream(&t, pi as i32);
        let mut o = Presentation {
            index: pi as i32,
            presentation_id: p.presentation_id,
            config: p.config,
            enabled: p.enabled != 0,
            md_compat: p.md_compat,
            version: p.version,
            channel_mode: s.map(|s| s.channel_mode as i32).unwrap_or(-1),
            decodable: s.is_some(),
            is_default: pi as i32 == chosen,
            content: "",
            ..Default::default()
        };
        for k in 0..p.n_groups {
            let gi = p.groups[k];
            if gi < 0 || gi as usize >= t.n_groups() {
                continue;
            }
            let g = &t.groups[gi as usize];
            if o.language.is_empty() && !g.language.is_empty() {
                o.language = g.language.clone();
            }
            if o.content.is_empty() && g.content_classifier >= 0 {
                o.content = CONTENT[(g.content_classifier & 7) as usize];
            }
            for j in 0..g.n_subs {
                if g.subs[j].kind != 0 {
                    o.object_coded = true;
                }
            }
        }
        out.push(o);
    }
    Some(out)
}

/// The level the output guard is scaled to, per element.
pub fn ref_peak(e: i32) -> f64 {
    if e == ELEMENT_PAIR || e == ELEMENT_MONO {
        2.0e5
    } else {
        9.0e5
    }
}

/// elements.ice_channels: L R C [LFE] Ls Rs [Lb Rb] [Tfl Tfr] [Tbl Tbr]
pub(super) fn ice_slots(ch_mode: i32, back4: i32, top: i32, slot: &mut [usize]) -> usize {
    let mut n = 0;
    let mut put = |s: usize| {
        slot[n] = s;
        n += 1;
    };
    put(CH_L);
    put(CH_R);
    put(CH_C);
    if ch_mode == 12 || ch_mode == 14 {
        put(CH_LFE);
    }
    put(CH_LS);
    put(CH_RS);
    if back4 != 0 {
        put(CH_LB);
        put(CH_RB);
    }
    if top == 1 || top == 3 {
        put(CH_X1);
        put(CH_X2);
    }
    if top == 2 || top == 3 {
        put(CH_TBL);
        put(CH_TBR);
    }
    n
}

/// the element's output channels (slots, in output order) -> count
pub(super) fn element_slots(element: i32, ch_mode: i32, slot: &mut [usize]) -> usize {
    const S51: [usize; 6] = [CH_L, CH_R, CH_C, CH_LFE, CH_LS, CH_RS];
    const S50: [usize; 5] = [CH_L, CH_R, CH_C, CH_LS, CH_RS];
    const S71: [usize; 8] = [CH_L, CH_R, CH_C, CH_LFE, CH_LS, CH_RS, CH_X1, CH_X2];
    const S70: [usize; 7] = [CH_L, CH_R, CH_C, CH_LS, CH_RS, CH_X1, CH_X2];
    let src: &[usize] = match element {
        ELEMENT_PAIR => &S51[..2],
        ELEMENT_MONO => &S51[2..3],
        ELEMENT_3_0 => &S51[..3],
        ELEMENT_5_0 => &S50,
        ELEMENT_7X => {
            if ch_mode % 2 == 0 {
                &S71
            } else {
                &S70
            }
        }
        ELEMENT_ICE => return ice_slots(ch_mode, 1, 3, slot),
        _ => &S51,
    };
    slot[..src.len()].copy_from_slice(src);
    src.len()
}

/// a layout's channels as decoder slots, by name
pub(super) fn lay_slots(lay: i32, slot: &mut [usize]) -> usize {
    let ids = render::layout_ids(lay);
    let n = render::layout_channels(lay);
    for i in 0..n {
        slot[i] = match ids[i] {
            RN_L => CH_L,
            RN_R => CH_R,
            RN_C => CH_C,
            RN_LFE => CH_LFE,
            RN_LS => CH_LS,
            RN_RS => CH_RS,
            RN_LB => CH_LB,
            RN_RB => CH_RB,
            RN_TBL => CH_TBL,
            RN_TBR => CH_TBR,
            RN_TFR | RN_TSR | RN_RW => CH_X2,
            _ => CH_X1,
        };
    }
    n
}

pub(super) fn element_of_cm(cm: i64, version: i32) -> i32 {
    match cm {
        0 => return ELEMENT_MONO,
        1 => return ELEMENT_PAIR,
        2 => return ELEMENT_3_0,
        3 => return ELEMENT_5_0,
        4 => return ELEMENT_5X,
        _ => {}
    }
    if (5..=10).contains(&cm) {
        return if version == 2 {
            ELEMENT_PAIR
        } else {
            ELEMENT_7X
        };
    }
    if (11..=14).contains(&cm) {
        return ELEMENT_ICE;
    }
    ELEMENT_AUTO
}

/// companding_control, per channel (stream.py)
pub(super) fn set_comp(f: &mut AspxFrame, g: usize, e: &Element, acpl1: i32) {
    for ch in 0..2 {
        let cd = &mut f.g.c[ch];
        let mut i = if g == 0 {
            if ch == 0 || acpl1 == ACPL1_PAIR { 0 } else { 1 }
        } else if g == 1 {
            3 + ch as i32
        } else {
            e.comp_c
        };
        if e.comp_var {
            i = if g == 0 {
                ch as i32
            } else if g == 1 {
                2 + ch as i32
            } else {
                e.comp_c
            };
        }
        cd.comp_set = 1;
        cd.comp_sync = e.comp_sync as i32;
        cd.comp_avg = e.comp_avg;
        cd.comp_on = if e.comp_sync {
            e.comp_on[0]
        } else if i < e.comp_n {
            e.comp_on[i as usize]
        } else {
            0
        };
    }
}

/// every pair group of a record: A-SPX, A-CPL and 1ch A-CPL kinds
pub(super) fn af_kinds(r: &mut RecInfo, kind: i32) {
    for p in 0..NPAIR {
        r.af[p].kind = kind;
        r.af[p].acpl.kind = kind;
        r.af[p].acpl1_kind = kind;
    }
}

/// the channels of the mask the element does not code: one silent long block
pub(super) fn silent_mask(e: &Element, mask: u32) -> u32 {
    let mut m = 0;
    if e.acpl1 == ACPL1_PAIR && e.r_silent {
        m = 1 << CH_R;
    } else if e.acpl1 == ACPL1_5X && e.n_side == 0 {
        m = (1 << CH_LS) | (1 << CH_RS);
    }
    m & mask
}
