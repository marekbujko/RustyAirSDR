// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

/// Parse the TOC into t (cleared first; partly filled on failure, as the C).
pub fn parse(b: &mut Bits, t: &mut Toc) -> R<()> {
    *t = Toc {
        sequence_counter: -1,
        ..Default::default()
    };
    let mut max_group: i64 = -1;
    let mut frf = 1;
    let mut bv = b.u(2)? as u64;
    if bv == 3 {
        bv += b.vb(2)?;
    }
    t.bitstream_version = bv.min(1000) as i32;
    t.sequence_counter = b.ui(10)?;
    if b.flag()? && b.u(3)? > 0 {
        b.u(2)?;
    }
    t.fs_index = b.bit()? as i32;
    let fri = b.ui(4)?;
    t.frame_rate_index = fri;
    t.b_iframe_global = b.bit()? as i32;
    let n_pres: u64 = if b.flag()? {
        1
    } else if b.flag()? {
        b.vb(2)? + 2
    } else {
        0
    };
    t.n_presentations = n_pres as i64;
    if b.flag()? {
        let mut pb = b.u(5)? as u64 + 1;
        if pb == 0x20 {
            pb += b.vb(3)?;
        }
        t.payload_base = pb as i64;
    }
    let mut multi = 0;
    if bv <= 1 {
        for _ in 0..n_pres {
            let mut p = TocPres::new();
            let r = presentation_info_v0(b, fri, &mut frf, &mut multi, t, &mut p);
            t.rate_multi = multi;
            r?;
            if t.pres.len() < MAX_PRES {
                t.pres.push(p);
            }
        }
    } else {
        if b.flag()? {
            b.u(16)?;
            if b.flag()? {
                b.skip(128)?;
            }
        }
        for _ in 0..n_pres {
            let mut p = TocPres::new();
            let r =
                presentation_v1_info_t(b, fri, &mut frf, &mut multi, &mut p, &mut max_group, None);
            t.rate_multi = multi;
            r?;
            if t.pres.len() < MAX_PRES {
                t.pres.push(p);
            }
        }
        t.n_groups_all = max_group + 1;
        for _ in 0..(max_group + 1) as u64 {
            let g = substream_group_info(b, frf, t)?;
            if t.groups.len() < MAX_GROUPS {
                t.groups.push(g);
            }
        }
    }
    t.rate_multi = multi;
    let mut n_sub = b.u(2)? as u64;
    if n_sub == 0 {
        n_sub = b.vb(2)? + 4;
    }
    t.n_substreams = n_sub as i64;
    let size_present = if n_sub == 1 { b.flag()? } else { true };
    t.sizes_min = -1;
    if size_present {
        for i in 0..n_sub {
            let more = b.flag()?;
            let mut s = b.u(10)? as u64;
            if more {
                s += b.vb(2)? << 10;
            }
            if (i as usize) < MAX_SIZES {
                t.sizes[i as usize] = s as i64;
            }
            t.sizes_sum += s as f64;
            if t.sizes_min < 0 || (s as i64) < t.sizes_min {
                t.sizes_min = s as i64;
            }
        }
        t.n_sizes = n_sub.min(1_000_000) as i32;
    }
    b.align();
    t.toc_bytes = b.p / 8;
    if !size_present {
        let r = (b.nbits / 8) as f64 - t.toc_bytes as f64 - t.payload_base as f64;
        t.sizes[0] = if r > 0.0 { r as i64 } else { 0 };
        t.sizes_sum = t.sizes[0] as f64;
        t.sizes_min = t.sizes[0];
        t.n_sizes = 1;
    }
    Ok(())
}

/// toc.audio_substreams: the channel-coded (or direct object) substreams of presentation pi without a dialogue
/// enhancement group; with none, its A-JOC substreams. Returns (substream, group index) pairs, at most max.
pub fn audio_substreams(t: &Toc, pi: i32, max: usize) -> Vec<(TocSub, i64)> {
    let mut out = Vec::new();
    if pi < 0 || pi as usize >= t.pres.len() {
        return out;
    }
    let p = &t.pres[pi as usize];
    let de = if (p.config == 1 || p.config == 4) && p.n_groups > 1 {
        p.groups[1]
    } else {
        -1
    };
    for pass in 0..2 {
        for k in 0..p.n_groups {
            let gi = p.groups[k];
            if gi < 0 || gi >= t.groups.len() as i64 || gi == de {
                continue;
            }
            let g = &t.groups[gi as usize];
            for s in &g.subs[..g.n_subs] {
                let kind_ok = if pass == 0 {
                    s.kind == 0 || s.kind == 2
                } else {
                    s.kind == 1
                };
                if kind_ok
                    && s.index >= 0
                    && s.index < t.n_sizes as i64
                    && s.index < MAX_SIZES as i64
                    && out.len() < max
                {
                    out.push((*s, gi));
                }
            }
        }
        if !out.is_empty() {
            break;
        }
    }
    out
}

/// The audio substream decoded for presentation pi, or None.
pub fn audio_substream(t: &Toc, pi: i32) -> Option<TocSub> {
    audio_substreams(t, pi, 1).first().map(|x| x.0)
}

/// toc.substream_type: 0 main / M&E, 1 dialogue, 2 associated, 3 DE.
pub fn substream_type(t: &Toc, pi: i32, gi: i64) -> i32 {
    const CFG: [[i32; 3]; 5] = [[0, 1, 1], [0, 3, 3], [0, 2, 2], [0, 1, 2], [0, 3, 2]];
    const CLS: [i32; 8] = [0, 0, 2, 2, 1, 2, 0, 0];
    let p = &t.pres[pi as usize];
    if p.config < 0 {
        return 0;
    }
    let pos = p.groups[..p.n_groups]
        .iter()
        .position(|&g| g == gi)
        .unwrap_or(0);
    if p.config <= 4 {
        return CFG[p.config as usize][pos.min(2)];
    }
    if gi >= 0 && (gi as usize) < t.groups.len() && t.groups[gi as usize].content_classifier >= 0 {
        return CLS[(t.groups[gi as usize].content_classifier & 7) as usize];
    }
    0
}

pub fn pres_language(t: &Toc, pi: usize) -> Option<&str> {
    let p = &t.pres[pi];
    for &gi in &p.groups[..p.n_groups] {
        if gi >= 0 && (gi as usize) < t.groups.len() && !t.groups[gi as usize].language.is_empty() {
            return Some(&t.groups[gi as usize].language);
        }
    }
    None
}

pub(super) fn pres_main(t: &Toc, pi: usize) -> bool {
    let p = &t.pres[pi];
    let mut any = false;
    for &gi in &p.groups[..p.n_groups] {
        if gi < 0 || gi as usize >= t.groups.len() {
            continue;
        }
        let c = t.groups[gi as usize].content_classifier;
        if c == 0 {
            return true;
        }
        if c >= 0 {
            any = true;
        }
    }
    !any
}

pub(super) fn lang_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    loop {
        let ca = match a.get(i) {
            None | Some(b'-') => 0,
            Some(c) => c | 0x20,
        };
        let cb = match b.get(i) {
            None | Some(b'-') => 0,
            Some(c) => c | 0x20,
        };
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}

/// Presentation choice: index >= 0 by position, id >= 0 by presentation_id; else the first enabled presentation
/// with a decodable audio substream, preferring the language, then "complete main" content. -> index or -1.
pub fn choose(t: &Toc, index: i32, id: i64, language: &str) -> i32 {
    let np = t.pres.len();
    if index >= 0 {
        return if (index as usize) < np { index } else { -1 };
    }
    if id >= 0 {
        return t
            .pres
            .iter()
            .position(|p| p.presentation_id == id)
            .map_or(-1, |i| i as i32);
    }
    for pass in 0..4 {
        let want_lang = pass < 2;
        let want_main = pass == 0 || pass == 2;
        if want_lang && language.is_empty() {
            continue;
        }
        let cand = |pi: usize| t.pres[pi].enabled != 0 && audio_substream(t, pi as i32).is_some();
        if want_lang {
            let hit = (0..np)
                .any(|pi| cand(pi) && pres_language(t, pi).is_some_and(|l| lang_eq(l, language)));
            if !hit {
                continue;
            }
        }
        for pi in 0..np {
            if !cand(pi) {
                continue;
            }
            if want_lang && !pres_language(t, pi).is_some_and(|l| lang_eq(l, language)) {
                continue;
            }
            if want_main && !pres_main(t, pi) {
                continue;
            }
            return pi as i32;
        }
    }
    -1
}
