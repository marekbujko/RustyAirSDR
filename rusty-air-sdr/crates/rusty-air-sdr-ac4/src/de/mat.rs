// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Default for DeMat {
    fn default() -> Self {
        DeMat {
            on: false,
            has: [false; 3],
            g: [[0.0; 64]; 3],
            ms: false,
            msa: 0,
            msb: 0,
            msg: [0.0; 64],
            nx: 0,
            xch: [0; 3],
            h: [[[0.0; 64]; 3]; 3],
        }
    }
}

pub(super) fn sub_loudness(b: &mut Bits) -> R<()> {
    b.bit()?;
    if b.flag()? {
        b.u(11)?;
    }
    if b.flag()? {
        b.u(11)?;
        b.u(3)?;
    }
    for _ in 0..4 {
        if b.flag()? {
            b.u(11)?;
        }
    }
    if b.flag()? {
        b.u(10)?;
        b.u(3)?;
    }
    for _ in 0..2 {
        if b.flag()? {
            b.u(11)?;
        }
    }
    if b.flag()? {
        b.u(8)?;
    }
    if b.flag()? {
        let mut n = b.u(5)? as u64;
        if n == 31 {
            n += b.vb(4)?;
        }
        if (b.p as u64).saturating_add(n) > b.nbits as u64 {
            return Err(b.eof_code);
        }
        b.p += n as usize;
    }
    Ok(())
}

pub(super) fn basic_metadata(b: &mut Bits, cm: i32) -> R<()> {
    if b.flag()? {
        if b.flag()? {
            b.u(8)?;
            if b.flag()? {
                sub_loudness(b)?;
            }
        }
        if cm == 1 && b.flag()? {
            b.u(3)?;
            b.u(2)?;
        }
        if cm > 1 {
            if cm == 3 || cm == 4 {
                if b.flag()? {
                    b.u(3)?;
                }
                if b.flag()? {
                    b.u(4)?;
                }
            }
            if cm >= 5 && b.flag()? {
                if cm == 5 || cm == 6 || cm >= 11 {
                    b.u(2)?;
                } else if cm == 9 || cm == 10 {
                    b.bit()?;
                }
            }
            b.u(2)?;
            b.bit()?;
            b.bit()?;
        }
        if b.flag()? {
            b.bit()?;
        }
    }
    Ok(())
}

pub(super) fn two_level(b: &mut Bits) -> R<()> {
    if b.flag()? {
        b.bit()?;
    }
    Ok(())
}

pub(super) fn extended_metadata(b: &mut Bits, cm: i32) -> R<()> {
    if b.flag()? {
        if b.flag()? {
            b.u(2)?;
        }
        if b.flag()? {
            b.u(8)?;
            if cm != 0 {
                b.u(8)?;
                b.u(2)?;
            }
        }
    }
    if b.flag()? {
        if cm == 0 || (2..=15).contains(&cm) {
            two_level(b)?;
        }
        if (1..=15).contains(&cm) {
            two_level(b)?;
            two_level(b)?;
        }
        if (3..=15).contains(&cm) {
            b.u(2)?;
        }
        if cm == 5 || cm == 6 || (11..=15).contains(&cm) {
            b.u(2)?;
        }
        if cm == 7 || cm == 8 || cm == 15 {
            b.u(2)?;
        }
        if cm == 9 || cm == 10 {
            b.u(2)?;
        }
        if matches!(cm, 4 | 6 | 8 | 10 | 12 | 14 | 15) {
            b.bit()?;
        }
    }
    if b.flag()? {
        b.u(4)?;
    }
    Ok(())
}

pub(super) fn diff(b: &mut Bits, books: &[&Huff; 4], k: usize) -> R<i32> {
    Ok(books[k].decode(b)? - DE_OFF[k])
}

pub(super) fn de_data(
    b: &mut Bits,
    iframe: bool,
    st: &mut DeState,
    books: &[&Huff; 4],
    out: &mut DeEntry,
) -> R<()> {
    let method = st.method;
    let n_ch = DE_NR[(st.channel_config & 7) as usize];
    let t = (method % 2) as usize;
    if n_ch == 0 {
        return Ok(());
    }
    if (method == 1 || method == 3) && n_ch > 1 {
        let keep_pos = if iframe { false } else { b.flag()? };
        if !keep_pos {
            st.mix[0] = b.u(5)? as i32;
            st.n_mix = 1;
            if n_ch == 3 {
                st.mix[1] = b.u(5)? as i32;
                st.n_mix = 2;
            }
        }
    }
    out.n_mix = st.n_mix;
    out.mix = st.mix;
    let prev = if st.has_prev { st.prev } else { [[0; 8]; 3] };
    if !iframe && b.flag()? {
        out.par = prev;
        out.ms = 0;
        out.kind = DE_DATA;
        return Ok(());
    }
    let mut ms = 0;
    if (method == 0 || method == 2) && n_ch == 2 {
        ms = b.bit()? as i32;
    }
    let mut par = [[0i32; 8]; 3];
    let mut rf = 0i32;
    for ch in 0..(n_ch - ms) as usize {
        if iframe && ch == 0 {
            par[0][0] = diff(b, books, 2 * t)?;
            rf = par[0][0];
            for band in 1..8 {
                par[0][band] = rf.wrapping_add(diff(b, books, 2 * t + 1)?);
                rf = par[0][band];
            }
        } else {
            for band in 0..8 {
                if iframe {
                    par[ch][band] = rf.wrapping_add(diff(b, books, 2 * t + 1)?);
                    rf = par[ch][band];
                } else {
                    par[ch][band] = prev[ch][band].wrapping_add(diff(b, books, 2 * t + 1)?);
                }
            }
        }
        rf = par[ch][0];
    }
    st.prev = par;
    st.has_prev = true;
    if method >= 2 {
        b.u(5)?;
    }
    out.par = par;
    out.ms = ms;
    out.kind = DE_DATA;
    Ok(())
}

/// The audio substream's metadata() up to its dialogue enhancement data: sub read at bit pos with ch_mode
/// (Table 88). Returns the entry (kind DE_NONE when absent or not parsing). books: DE_HCB_ABS_0, DIFF_0, ABS_1,
/// DIFF_1.
pub fn de_metadata(
    sub: &[u8],
    pos: usize,
    ch_mode: i32,
    iframe: bool,
    st: &mut DeState,
    books: &[&Huff; 4],
) -> DeEntry {
    let mut b = Bits::new(sub, e::ELEMENT_PARSE);
    let mut stage = 0;
    let mut ent = DeEntry::default();
    let r = (|| -> R<Option<DeEntry>> {
        if pos > b.nbits {
            return Err(e::ELEMENT_PARSE);
        }
        b.p = pos;
        basic_metadata(&mut b, ch_mode)?;
        extended_metadata(&mut b, ch_mode)?;
        let mut size = b.u(7)? as u64;
        if b.flag()? {
            size += b.vb(3)? << 7;
        }
        let start = b.p;
        stage = 1;
        if b.flag()? {
            if iframe || b.flag()? {
                st.method = b.u(2)? as i32;
                st.max_gain = b.u(2)? as i32;
                st.channel_config = b.u(3)? as i32;
                st.has_cfg = true;
            }
            if !st.has_cfg {
                return Ok(None);
            }
            de_data(&mut b, iframe, st, books, &mut ent)?;
            if ch_mode == 13 || ch_mode == 14 {
                return Ok(None);
            }
        } else {
            st.has_prev = false;
        }
        if b.p as u64 != start as u64 + size {
            return Ok(None);
        }
        if ent.kind == DE_DATA {
            ent.method = st.method;
            ent.max_gain = st.max_gain;
            ent.channel_config = st.channel_config;
            return Ok(Some(ent));
        }
        Ok(None)
    })();
    match r {
        Ok(Some(x)) => x,
        Ok(None) => DeEntry::default(),
        Err(_) => {
            if stage == 0 {
                st.has_prev = false;
            }
            DeEntry::default()
        }
    }
}

pub(super) fn cross(e: &DeEntry, chans: &[i32], g: f64, m: &mut DeMat) {
    let n = chans.len();
    let mut r = [0.0f64; 3];
    let mut p = [[0.0f64; 64]; 3];
    let mut rest = 1.0;
    if n == 0 {
        return;
    }
    if n == 1 {
        r[0] = 1.0;
    } else {
        if (e.n_mix as i64) < n as i64 - 1 {
            return;
        }
        for k in 0..n - 1 {
            let v = e.mix[k].clamp(0, 31) as usize;
            r[k] = MIX_COEF[v];
            rest = rest - r[k] * r[k];
        }
        r[n - 1] = (if rest > 0.0 { rest } else { 0.0 }).sqrt();
    }
    for k in 0..n {
        let mut band = 0;
        for sb in 0..64 {
            while band < 7 && sb >= BAND_FIRST[band + 1] {
                band += 1;
            }
            let idx = e.par[k][band].clamp(-30, 30);
            p[k][sb] = idx as f64 * 0.1;
        }
    }
    for a in 0..n {
        for b in 0..n {
            for sb in 0..64 {
                m.h[a][b][sb] = (if a == b { 1.0 } else { 0.0 }) + g * r[a] * p[b][sb];
            }
        }
    }
    m.nx = n;
    for k in 0..n {
        m.xch[k] = chans[k];
    }
    m.on = true;
}

/// de.frame_gains: the matrix of a frame at level dB.
pub fn de_frame(e: &DeEntry, level: f64) -> DeMat {
    const BITS: [i32; 3] = [4, 2, 1];
    let mut m = DeMat::default();
    if e.kind != DE_DATA || level == 0.0 {
        return m;
    }
    let gmax = (e.max_gain + 1) as f64 * 3.0;
    let g = 10f64.powf((if level < gmax { level } else { gmax }) / 20.0) - 1.0;
    let mut chans = [0i32; 3];
    let mut n = 0;
    for i in 0..3 {
        if e.channel_config & BITS[i] != 0 {
            chans[n] = i as i32;
            n += 1;
        }
    }
    if e.method == 1 || e.method == 3 {
        cross(e, &chans[..n], g, &mut m);
        return m;
    }
    let msn = e.ms != 0 && n == 2;
    for i in 0..n {
        let row = e.par[if msn { 0 } else { i }];
        let mut band = 0;
        let mut dst = [0.0f64; 64];
        for sb in 0..64 {
            while band < 7 && sb >= BAND_FIRST[band + 1] {
                band += 1;
            }
            let idx = row[band].clamp(0, 31) as usize;
            dst[sb] = 1.0 + g * PAR_CI[idx];
        }
        if msn {
            m.msg = dst;
            break;
        }
        m.g[chans[i] as usize] = dst;
        m.has[chans[i] as usize] = true;
    }
    if msn {
        m.ms = true;
        m.msa = chans[0];
        m.msb = chans[1];
    }
    m.on = n > 0;
    m
}

pub(super) fn full(m: &DeMat, k: i32, sb: usize) -> (f64, f64) {
    if m.ms && (k == m.msa || k == m.msb) {
        ((m.msg[sb] + 1.0) / 2.0, (m.msg[sb] - 1.0) / 2.0)
    } else {
        (
            if m.has[k as usize] {
                m.g[k as usize][sb]
            } else {
                1.0
            },
            0.0,
        )
    }
}

pub(super) fn mat_el(m: &DeMat, ch: &[i32], i: usize, j: usize, sb: usize) -> f64 {
    let k = ch[i];
    let l = ch[j];
    if m.nx > 0 {
        let mut ok = true;
        for x in 0..m.nx {
            ok &= ch.contains(&m.xch[x]);
        }
        if !ok {
            return if i == j { 1.0 } else { 0.0 };
        }
        let a = (0..m.nx).find(|&a| m.xch[a] == k);
        let b = (0..m.nx).find(|&b| m.xch[b] == l);
        if let (Some(a), Some(b)) = (a, b) {
            return m.h[a][b][sb];
        }
        return if i == j { 1.0 } else { 0.0 };
    }
    if i == j {
        return full(m, k, sb).0;
    }
    if m.ms && ((k == m.msa && l == m.msb) || (k == m.msb && l == m.msa)) {
        return full(m, k, sb).1;
    }
    0.0
}
