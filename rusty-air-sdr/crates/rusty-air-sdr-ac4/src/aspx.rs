// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! A-SPX subband tables, A-SPX side information and A-CPL side information (parsing only): TS 103 190-1 4.2.10,
//! 4.2.13, 5.7.6.3, Pseudocodes 67-72, 76, 77, 79. Port of libac4dec `aspx.c`.

use crate::asf::{Acpl1Cfg, AcplCfg, AspxCfg};
use crate::bits::{Bits, Huff, R, e};
use crate::tables::{AC4T_ACPL_BOOKS, AC4T_ASPX_BOOKS};

pub const MAX_NATS: usize = 16;
pub const MAX_NTS: usize = 32;
pub const MAX_ENV: usize = 8;
pub const MAX_SBG: usize = 24;
pub const MAX_NOISE: usize = 16;
pub const MAX_PATCH: usize = 64;
pub const MAX_LIM: usize = 96;
pub const ACPL_NB: usize = 15;

pub const GRP_NONE: i32 = 0;
pub const GRP_CONCEALED: i32 = 1;
pub const GRP_DATA: i32 = 2;

const TPL_HI: [i32; 23] = [
    18, 19, 20, 21, 22, 23, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 47, 50, 53, 56, 59, 62,
];
const TPL_LO: [i32; 21] = [
    10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 22, 24, 26, 28, 30, 32, 35, 38, 42, 46,
];

pub const FIXFIX: i32 = 0;
pub const FIXVAR: i32 = 1;
pub const VARFIX: i32 = 2;
pub const VARVAR: i32 = 3;
const MAX_NUM_ENV: [i32; 4] = [4, 5, 5, 5];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct AspxTab {
    pub n_master: i32,
    pub master: [i32; MAX_SBG],
    pub n_hi: i32,
    pub hi: [i32; MAX_SBG],
    pub n_lo: i32,
    pub lo: [i32; MAX_SBG],
    pub n_noise: i32,
    pub noise: [i32; MAX_NOISE + 1],
    pub sba: i32,
    pub sbz: i32,
    pub sbx: i32,
    pub num_sb: i32,
    pub n_patches: i32,
    pub patch_num_sb: [i32; MAX_PATCH],
    pub patch_start_sb: [i32; MAX_PATCH],
    pub patches: [i32; MAX_PATCH + 1],
    pub n_lim: i32,
    pub lim: [i32; MAX_LIM],
    pub high2low: [i32; MAX_SBG],
    pub low2high: [i32; MAX_SBG + 1],
}

impl Default for AspxTab {
    fn default() -> Self {
        AspxTab {
            n_master: 0,
            master: [0; MAX_SBG],
            n_hi: 0,
            hi: [0; MAX_SBG],
            n_lo: 0,
            lo: [0; MAX_SBG],
            n_noise: 0,
            noise: [0; MAX_NOISE + 1],
            sba: 0,
            sbz: 0,
            sbx: 0,
            num_sb: 0,
            n_patches: 0,
            patch_num_sb: [0; MAX_PATCH],
            patch_start_sb: [0; MAX_PATCH],
            patches: [0; MAX_PATCH + 1],
            n_lim: 0,
            lim: [0; MAX_LIM],
            high2low: [0; MAX_SBG],
            low2high: [0; MAX_SBG + 1],
        }
    }
}

fn patches(t: &mut AspxTab, c: &AspxCfg) -> Option<()> {
    let n_master = t.n_master;
    let len = n_master + 1;
    let (sba, sbx, span) = (t.sba, t.sbx, t.num_sb);
    let mut msb = sba;
    let mut usb = sbx;
    let goal_sb = 43;
    let src_low = if c.master_freq_scale == 1 { 4 } else { 2 };
    let mut guard = 0;
    let mut n = 0usize;
    let master = t.master;
    let mut sbg;
    if goal_sb < sbx + span {
        sbg = 0;
        for i in 0..len {
            if master[i as usize] >= goal_sb {
                break;
            }
            sbg = i + 1;
        }
    } else {
        sbg = n_master;
    }
    loop {
        guard += 1;
        if guard > 64 {
            return None;
        }
        let mut j = sbg;
        if j < 0 || j >= len {
            return None;
        }
        let mut sb = master[j as usize];
        let mut odd = ((sb - 2 + sba) % 2 + 2) % 2;
        while sb > sba - src_low + msb - odd {
            j -= 1;
            if j < -len {
                return None;
            }
            sb = master[(if j < 0 { j + len } else { j }) as usize];
            odd = ((sb - 2 + sba) % 2 + 2) % 2;
        }
        let nn = (sb - usb).max(0);
        if nn > 0 {
            if n >= MAX_PATCH {
                return None;
            }
            t.patch_num_sb[n] = nn;
            t.patch_start_sb[n] = sba - odd - nn;
            n += 1;
            usb = sb;
            msb = sb;
        } else {
            msb = sbx;
        }
        if sbg < 0 || sbg >= len {
            return None;
        }
        if master[sbg as usize] - sb < 3 {
            sbg = n_master;
        }
        if sb == sbx + span {
            break;
        }
    }
    if n > 1 && t.patch_num_sb[n - 1] < 3 {
        n -= 1;
    }
    t.n_patches = n as i32;
    t.patches[0] = sbx;
    for k in 0..n {
        t.patches[k + 1] = t.patches[k] + t.patch_num_sb[k];
    }
    Some(())
}

/// The A-SPX tables of a configuration at aspx_xover_subband_offset xover; None when unusable (aspx.config).
pub fn aspx_tables(c: &AspxCfg, xover: i32) -> Option<AspxTab> {
    let mut t = AspxTab::default();
    let (tpl, tpl_len): (&[i32], i32) = if c.master_freq_scale == 1 {
        (&TPL_HI, 23)
    } else {
        (&TPL_LO, 21)
    };
    let n = (if c.master_freq_scale == 1 { 22 } else { 20 }) - 2 * c.start_freq - 2 * c.stop_freq;
    let base = 2 * c.start_freq;
    if n < 0 {
        return None;
    }
    if base + n >= tpl_len || n + 1 > MAX_SBG as i32 {
        return None;
    }
    for i in 0..=n as usize {
        t.master[i] = tpl[base as usize + i];
    }
    t.n_master = n;
    t.n_hi = n - xover;
    if xover < 0 || t.n_hi < 1 {
        return None;
    }
    for s in 0..=t.n_hi as usize {
        t.hi[s] = t.master[s + xover as usize];
    }
    t.sbx = t.hi[0];
    t.num_sb = t.hi[t.n_hi as usize] - t.sbx;
    t.n_lo = t.n_hi - t.n_hi / 2;
    t.lo[0] = t.hi[0];
    for s in 1..=t.n_lo as usize {
        t.lo[s] = if t.n_hi % 2 == 0 {
            t.hi[2 * s]
        } else {
            t.hi[2 * s - 1]
        };
    }
    t.sba = t.master[0];
    t.sbz = t.master[n as usize];
    let mut n_noise =
        (c.noise_sbg as f64 * (t.sbz as f64 / t.sbx as f64).log2() + 0.5).floor() as i32;
    if n_noise < 1 {
        n_noise = 1;
    }
    if n_noise > MAX_NOISE as i32 {
        return None;
    }
    t.n_noise = n_noise;
    let mut idx = [0i32; MAX_NOISE + 1];
    t.noise[0] = t.lo[0];
    for s in 1..=n_noise as usize {
        let num = t.n_lo - idx[s - 1];
        let den = n_noise + 1 - s as i32;
        idx[s] = idx[s - 1] + num / den;
        if idx[s] < 0 || idx[s] > t.n_lo {
            return None;
        }
        t.noise[s] = t.lo[idx[s] as usize];
    }
    if t.n_hi < 1 || t.n_lo < 1 || t.num_sb < 1 {
        return None;
    }
    patches(&mut t, c)?;
    for i in 0..t.n_patches as usize {
        let (st, nn) = (t.patch_start_sb[i], t.patch_num_sb[i]);
        if st < 0 || st + nn > 64 || t.patches[i] + nn > 64 {
            return None;
        }
    }
    if t.sbx + t.num_sb > 64 {
        return None;
    }
    let mut cand: Vec<i32> = Vec::new();
    for i in 0..=t.n_lo as usize {
        if !cand.contains(&t.lo[i]) {
            cand.push(t.lo[i]);
        }
    }
    for i in 0..=t.n_patches as usize {
        if !cand.contains(&t.patches[i]) {
            cand.push(t.patches[i]);
        }
    }
    cand.sort_unstable();
    t.n_lim = 0;
    t.lim[0] = cand[0];
    t.n_lim = 1;
    let pl = &t.patches[..=t.n_patches as usize].to_vec();
    for &b in &cand[1..] {
        let last = t.lim[t.n_lim as usize - 1];
        let b_patch = pl.contains(&b);
        let l_patch = pl.contains(&last);
        if (b as f64 / last as f64).log2() < 0.245 {
            if b_patch && !l_patch {
                t.lim[t.n_lim as usize - 1] = b;
            }
            continue;
        }
        if t.n_lim as usize >= MAX_LIM {
            return None;
        }
        t.lim[t.n_lim as usize] = b;
        t.n_lim += 1;
    }
    let mut sbg_low = 0;
    for i in 0..=t.n_lo as usize {
        t.low2high[i] = 0;
    }
    for sbg in 0..t.n_hi as usize {
        if sbg_low + 1 < t.n_lo + 1 && t.lo[sbg_low as usize + 1] == t.hi[sbg] {
            sbg_low += 1;
            t.low2high[sbg_low as usize] = sbg as i32;
        }
        t.high2low[sbg] = sbg_low;
    }
    Some(t)
}

/// The A-SPX and A-CPL Huffman books.
pub struct AspxBooks {
    pub h: Vec<Huff>,
    pub centre: Vec<i32>,
    pub acpl: Vec<Huff>,
}

impl AspxBooks {
    pub fn new() -> AspxBooks {
        AspxBooks {
            h: AC4T_ASPX_BOOKS
                .iter()
                .map(|b| Huff::build(b).expect("book"))
                .collect(),
            centre: AC4T_ASPX_BOOKS
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    if i % 3 == 0 {
                        0
                    } else {
                        (b.len.len() as i32 - 1) / 2
                    }
                })
                .collect(),
            acpl: AC4T_ACPL_BOOKS
                .iter()
                .map(|b| Huff::build(b).expect("book"))
                .collect(),
        }
    }
}

impl Default for AspxBooks {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct AspxFraming {
    pub int_class: i32,
    pub num_env: i32,
    pub num_noise: i32,
    pub freq_res: [i32; MAX_ENV],
    pub borders: [i32; MAX_ENV + 1],
    pub tsg_ptr: i32,
    pub sine_at_end: i32,
}

#[derive(Clone, Copy, Default)]
pub struct AspxChd {
    pub fr: AspxFraming,
    pub balance: i32,
    pub ch: i32,
    pub tna: [u8; MAX_NOISE],
    pub ah: [u8; MAX_SBG],
    pub has_fic: bool,
    pub has_tic: bool,
    pub fic: [u8; MAX_SBG],
    pub tic: [u8; MAX_NATS],
    pub comp_set: i32,
    pub comp_on: i32,
    pub comp_avg: i32,
    pub comp_sync: i32,
    pub qmode: i32,
    pub dir_sig: [i32; MAX_ENV],
    pub dir_noise: [i32; 2],
    pub n_sig: [i32; MAX_ENV],
    pub sig: [[i32; MAX_SBG]; MAX_ENV],
    pub n_noi: [i32; 2],
    pub noi: [[i32; MAX_NOISE]; 2],
}

#[derive(Clone, Copy, Default)]
pub struct AspxGrp {
    pub c: [AspxChd; 2],
    pub xover: i32,
}

#[derive(Clone, Copy, Default)]
pub struct AspxState {
    pub stop: [[i32; 2]; 4],
    pub has: [[u8; 2]; 4],
    pub missing: bool,
    pub ptr: [[i32; 2]; 4],
    pub nenv: [[i32; 2]; 4],
    pub has_ptr: [[u8; 2]; 4],
    pub xover: [i32; 4],
}

fn int_class(b: &mut Bits) -> R<i32> {
    if !b.flag()? {
        return Ok(FIXFIX);
    }
    if !b.flag()? {
        return Ok(FIXVAR);
    }
    Ok(if b.flag()? { VARVAR } else { VARFIX })
}

fn freq_res(borders: &[i32], atsg: i32, tsg_ptr: i32, mode: i32, nats: i32) -> i32 {
    if mode == 1 {
        return 0;
    }
    if mode == 3 {
        return 1;
    }
    if atsg < tsg_ptr && nats > 8 {
        return 1;
    }
    let a = atsg as usize;
    if (borders[a + 1] - borders[a]) as f64 > (nats as f64 / 6.0 + 3.25) {
        1
    } else {
        0
    }
}

fn sine_at_end(st: &mut AspxState, grp: usize, ch: usize, tsg_ptr: i32, num_env: i32) -> i32 {
    let r = if st.has_ptr[grp][ch] != 0 && st.ptr[grp][ch] == st.nenv[grp][ch] {
        0
    } else {
        -1
    };
    st.ptr[grp][ch] = tsg_ptr;
    st.nenv[grp][ch] = num_env;
    st.has_ptr[grp][ch] = 1;
    r
}

fn tab_border(nats: i32, n: i32, a: &mut [i32]) -> Option<()> {
    const T6: [[i32; 5]; 3] = [[0, 6, 0, 0, 0], [0, 3, 6, 0, 0], [0, 2, 3, 4, 6]];
    const T8: [[i32; 5]; 3] = [[0, 8, 0, 0, 0], [0, 4, 8, 0, 0], [0, 2, 4, 6, 8]];
    const T12: [[i32; 5]; 3] = [[0, 12, 0, 0, 0], [0, 6, 12, 0, 0], [0, 3, 6, 9, 12]];
    const T15: [[i32; 5]; 3] = [[0, 15, 0, 0, 0], [0, 8, 15, 0, 0], [0, 4, 8, 12, 15]];
    const T16: [[i32; 5]; 3] = [[0, 16, 0, 0, 0], [0, 8, 16, 0, 0], [0, 4, 8, 12, 16]];
    let k = match n {
        1 => 0,
        2 => 1,
        4 => 2,
        _ => usize::MAX,
    };
    let tb = match nats {
        6 => &T6,
        8 => &T8,
        12 => &T12,
        15 => &T15,
        16 => &T16,
        _ => return None,
    };
    if k == usize::MAX {
        return None;
    }
    for i in 0..=n as usize {
        a[i] = tb[k][i];
    }
    Some(())
}

#[allow(clippy::too_many_arguments)]
fn aspx_framing(
    b: &mut Bits,
    cfg: &AspxCfg,
    nats: i32,
    b_iframe: bool,
    st: &mut AspxState,
    grp: usize,
    ch: usize,
    f: &mut AspxFraming,
) -> R<()> {
    let n_rel_bits = if nats > 8 { 2 } else { 1 };
    *f = AspxFraming::default();
    let ic = int_class(b)?;
    let num_env;
    let tsg_ptr;
    let (mut rel_l, mut rel_r) = ([0i32; 8], [0i32; 8]);
    let (mut n_l, mut n_r, mut var_l, mut var_r) = (0usize, 0usize, 0, 0);
    if ic == FIXFIX {
        let envbits = cfg.num_env_bits_fixfix as u32 + 1;
        num_env = 1i32 << b.u(envbits)?;
        tsg_ptr = -1;
        if tab_border(nats, num_env, &mut f.borders).is_none() {
            return Err(e::ASPX_NUM_ENV);
        }
    } else {
        if ic == FIXVAR {
            var_r = b.ui(2)?;
            n_r = b.u(n_rel_bits)? as usize;
            for v in rel_r.iter_mut().take(n_r) {
                *v = 2 * b.ui(n_rel_bits)? + 2;
            }
        } else if ic == VARFIX {
            if b_iframe {
                var_l = b.ui(2)?;
            }
            n_l = b.u(n_rel_bits)? as usize;
            for v in rel_l.iter_mut().take(n_l) {
                *v = 2 * b.ui(n_rel_bits)? + 2;
            }
        } else {
            if b_iframe {
                var_l = b.ui(2)?;
            }
            n_l = b.u(n_rel_bits)? as usize;
            for v in rel_l.iter_mut().take(n_l) {
                *v = 2 * b.ui(n_rel_bits)? + 2;
            }
            var_r = b.ui(2)?;
            n_r = b.u(n_rel_bits)? as usize;
            for v in rel_r.iter_mut().take(n_r) {
                *v = 2 * b.ui(n_rel_bits)? + 2;
            }
        }
        num_env = (n_l + n_r + 1) as i32;
        if num_env > MAX_NUM_ENV[ic as usize] {
            return Err(e::ASPX_NUM_ENV);
        }
        let ptr_bits = (((num_env + 2) as f64).ln() / 2.0f64.ln()).ceil() as u32;
        tsg_ptr = b.ui(ptr_bits)? - 1;
        let a = &mut f.borders;
        let ne = num_env as usize;
        for v in a.iter_mut().take(ne + 1) {
            *v = 0;
        }
        if ic == FIXVAR {
            a[0] = 0;
            a[ne] = var_r + nats;
            for k in 0..n_r {
                a[ne - k - 1] = a[ne - k] - rel_r[k];
            }
        } else {
            if b_iframe {
                a[0] = var_l;
            } else {
                let mut prev = nats;
                if st.has[grp][ch] != 0 {
                    prev = st.stop[grp][ch];
                } else {
                    st.missing = true;
                }
                a[0] = prev - nats;
            }
            a[ne] = if ic == VARFIX { nats } else { var_r + nats };
            for k in 0..n_l {
                a[k + 1] = a[k] + rel_l[k];
            }
            if ic == VARVAR {
                for k in 0..n_r {
                    a[ne - k - 1] = a[ne - k] - rel_r[k];
                }
            }
        }
        if a[0] < 0 || a[ne] > nats + 3 {
            return Err(e::ASPX_BORDERS);
        }
        for i in 0..ne {
            if a[i] >= a[i + 1] {
                return Err(e::ASPX_BORDERS);
            }
        }
    }
    if cfg.freq_res_mode == 0 {
        if ic == FIXFIX {
            let v = b.bit()? as i32;
            for e in 0..num_env as usize {
                f.freq_res[e] = v;
            }
        } else {
            for e in 0..num_env as usize {
                f.freq_res[e] = b.bit()? as i32;
            }
        }
    } else {
        let borders = f.borders;
        for e in 0..num_env {
            f.freq_res[e as usize] = freq_res(&borders, e, tsg_ptr.max(0), cfg.freq_res_mode, nats);
        }
    }
    st.stop[grp][ch] = f.borders[num_env as usize];
    st.has[grp][ch] = 1;
    f.tsg_ptr = tsg_ptr;
    f.sine_at_end = sine_at_end(st, grp, ch, tsg_ptr, num_env);
    f.num_env = num_env;
    f.num_noise = if num_env > 1 { 2 } else { 1 };
    f.int_class = ic;
    Ok(())
}

fn delta_dir(b: &mut Bits, c: &mut AspxChd) -> R<()> {
    for e in 0..c.fr.num_env as usize {
        c.dir_sig[e] = b.bit()? as i32;
    }
    for e in 0..c.fr.num_noise as usize {
        c.dir_noise[e] = b.bit()? as i32;
    }
    Ok(())
}

fn read_bits(b: &mut Bits, n: i32, dst: &mut [u8]) -> R<()> {
    for v in dst.iter_mut().take(n as usize) {
        *v = b.bit()? as u8;
    }
    Ok(())
}

fn hfgen_iwc(
    b: &mut Bits,
    t: &AspxTab,
    two_ch: bool,
    balance: i32,
    nats: i32,
    c: &mut [AspxChd; 2],
) -> R<()> {
    let (n_noise, n_hi) = (t.n_noise as usize, t.n_hi);
    for i in 0..n_noise {
        c[0].tna[i] = b.u(2)? as u8;
    }
    if two_ch {
        if balance == 0 {
            for i in 0..n_noise {
                c[1].tna[i] = b.u(2)? as u8;
            }
        } else {
            c[1].tna = c[0].tna;
        }
        for k in 0..2 {
            if b.flag()? {
                read_bits(b, n_hi, &mut c[k].ah)?;
            }
        }
        if b.flag()? {
            for k in 0..2 {
                if b.flag()? {
                    c[k].has_fic = true;
                    read_bits(b, n_hi, &mut c[k].fic)?;
                }
            }
        }
        if b.flag()? {
            let copy = b.flag()?;
            let (mut left, mut right) = (false, false);
            if !copy {
                left = b.flag()?;
                right = b.flag()?;
            }
            if copy || left {
                c[0].has_tic = true;
                read_bits(b, nats, &mut c[0].tic)?;
            }
            if right {
                c[1].has_tic = true;
                read_bits(b, nats, &mut c[1].tic)?;
            }
            if copy {
                c[1].has_tic = true;
                c[1].tic = c[0].tic;
            }
        }
    } else {
        if b.flag()? {
            read_bits(b, n_hi, &mut c[0].ah)?;
        }
        if b.flag()? {
            c[0].has_fic = true;
            read_bits(b, n_hi, &mut c[0].fic)?;
        }
        if b.flag()? {
            c[0].has_tic = true;
            read_bits(b, nats, &mut c[0].tic)?;
        }
    }
    Ok(())
}

fn book_kind(signal: bool, qmode: i32, smode: i32) -> usize {
    if signal {
        if smode != 0 {
            if qmode != 0 { 3 } else { 2 }
        } else if qmode != 0 {
            1
        } else {
            0
        }
    } else if smode != 0 {
        5
    } else {
        4
    }
}

fn ec_sig(
    b: &mut Bits,
    bk: &AspxBooks,
    t: &AspxTab,
    c: &mut AspxChd,
    qmode: i32,
    smode: i32,
) -> R<()> {
    let kind = book_kind(true, qmode, smode);
    for env in 0..c.fr.num_env as usize {
        let n_sbg = if c.fr.freq_res[env] != 0 {
            t.n_hi
        } else {
            t.n_lo
        };
        let mut k = 0usize;
        if c.dir_sig[env] == 0 {
            let cc = bk.centre[3 * kind + 1];
            c.sig[env][k] = bk.h[3 * kind].decode(b)?;
            k += 1;
            for _ in 1..n_sbg {
                c.sig[env][k] = bk.h[3 * kind + 1].decode(b)? - cc;
                k += 1;
            }
        } else {
            let cc = bk.centre[3 * kind + 2];
            for _ in 0..n_sbg {
                c.sig[env][k] = bk.h[3 * kind + 2].decode(b)? - cc;
                k += 1;
            }
        }
        c.n_sig[env] = k as i32;
    }
    Ok(())
}

fn ec_noise(b: &mut Bits, bk: &AspxBooks, t: &AspxTab, c: &mut AspxChd, smode: i32) -> R<()> {
    let kind = book_kind(false, 0, smode);
    for env in 0..c.fr.num_noise as usize {
        let n_sbg = t.n_noise;
        let mut k = 0usize;
        if c.dir_noise[env] == 0 {
            let cc = bk.centre[3 * kind + 1];
            c.noi[env][k] = bk.h[3 * kind].decode(b)?;
            k += 1;
            for _ in 1..n_sbg {
                c.noi[env][k] = bk.h[3 * kind + 1].decode(b)? - cc;
                k += 1;
            }
        } else {
            let cc = bk.centre[3 * kind + 2];
            for _ in 0..n_sbg {
                c.noi[env][k] = bk.h[3 * kind + 2].decode(b)? - cc;
                k += 1;
            }
        }
        c.n_noi[env] = k as i32;
    }
    Ok(())
}

/// aspx_data_2ch (two_ch) or aspx_data_1ch into out, for num_aspx_timeslots nats; tab_out receives the block's
/// tables.
#[allow(clippy::too_many_arguments)]
pub fn aspx_data(
    b: &mut Bits,
    bk: &AspxBooks,
    cfg: &AspxCfg,
    nats: i32,
    b_iframe: bool,
    two_ch: bool,
    st: &mut AspxState,
    grp: usize,
    out: &mut AspxGrp,
    tab_out: Option<&mut AspxTab>,
) -> R<()> {
    *out = AspxGrp::default();
    if b_iframe {
        st.xover[grp] = b.ui(3)?;
    }
    out.xover = st.xover[grp];
    let Some(tab) = aspx_tables(cfg, out.xover) else {
        return Err(e::ASPX_CONFIG);
    };
    if let Some(to) = tab_out {
        *to = tab;
    }
    let t = &tab;
    aspx_framing(b, cfg, nats, b_iframe, st, grp, 0, &mut out.c[0].fr)?;
    let mut q0 = cfg.quant_mode_env;
    if out.c[0].fr.int_class == FIXFIX && out.c[0].fr.num_env == 1 {
        q0 = 0;
    }
    if !two_ch {
        delta_dir(b, &mut out.c[0])?;
        hfgen_iwc(b, t, false, 0, nats, &mut out.c)?;
        ec_sig(b, bk, t, &mut out.c[0], q0, 0)?;
        ec_noise(b, bk, t, &mut out.c[0], 0)?;
        out.c[0].balance = 0;
        out.c[0].ch = 0;
        out.c[0].qmode = q0;
        return Ok(());
    }
    let balance = b.bit()? as i32;
    out.c[1].fr = out.c[0].fr;
    let mut q1 = q0;
    if balance == 1 {
        let (tp, ne) = (out.c[0].fr.tsg_ptr, out.c[0].fr.num_env);
        out.c[1].fr.sine_at_end = sine_at_end(st, grp, 1, tp, ne);
        st.stop[grp][1] = st.stop[grp][0];
        st.has[grp][1] = st.has[grp][0];
    } else {
        aspx_framing(b, cfg, nats, b_iframe, st, grp, 1, &mut out.c[1].fr)?;
        q1 = cfg.quant_mode_env;
        if out.c[1].fr.int_class == FIXFIX && out.c[1].fr.num_env == 1 {
            q1 = 0;
        }
    }
    delta_dir(b, &mut out.c[0])?;
    delta_dir(b, &mut out.c[1])?;
    hfgen_iwc(b, t, true, balance, nats, &mut out.c)?;
    let sm1 = balance;
    ec_sig(b, bk, t, &mut out.c[0], q0, 0)?;
    ec_sig(b, bk, t, &mut out.c[1], q1, sm1)?;
    ec_noise(b, bk, t, &mut out.c[0], 0)?;
    ec_noise(b, bk, t, &mut out.c[1], sm1)?;
    out.c[0].balance = balance;
    out.c[1].balance = balance;
    out.c[0].ch = 0;
    out.c[1].ch = 1;
    out.c[0].qmode = q0;
    out.c[1].qmode = q1;
    Ok(())
}

// ------------------------------------------------------------ A-CPL side information

const ACPL_TYPE: [usize; 11] = [0, 0, 1, 1, 2, 3, 3, 3, 3, 3, 3];
const ACPL_WHICH: [i32; 11] = [0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1];
const ACPL_CB_OFF: [[[i32; 3]; 2]; 4] = [
    [[0, 32, 32], [0, 16, 16]],
    [[0, 8, 8], [0, 4, 4]],
    [[0, 16, 16], [0, 8, 8]],
    [[20, 40, 40], [10, 20, 20]],
];

/// acpl_<SET>_q_prev of the eleven sets (Pseudocode 121); n[k] = 0: none.
#[derive(Clone, Copy, Default)]
pub struct AcplQState {
    pub q: [[i32; ACPL_NB]; 11],
    pub n: [i32; 11],
}

#[derive(Clone, Copy, Default)]
pub struct AcplFrame {
    pub kind: i32,
    pub cfg: AcplCfg,
    pub interp: i32,
    pub n_sets: i32,
    pub ts: [i32; 2],
    pub q: [[[i32; ACPL_NB]; 2]; 11],
}

#[derive(Clone, Copy, Default)]
pub struct Acpl1Frame {
    pub kind: i32,
    pub cfg: Acpl1Cfg,
    pub interp: i32,
    pub n_sets: i32,
    pub ts: [i32; 2],
    pub q: [[[i32; ACPL_NB]; 2]; 2],
}

/// acpl_q state of the two parameters of a module: q[p][band], qn[p].
#[derive(Clone, Copy, Default)]
pub struct Acpl1Q {
    pub q: [[i32; ACPL_NB]; 2],
    pub qn: [i32; 2],
}

/// acpl_data_2ch; with out, differentially decoded against qs (updated).
pub fn acpl_data_2ch(
    b: &mut Bits,
    bk: &AspxBooks,
    cfg: &AcplCfg,
    mut qs: Option<&mut AcplQState>,
    mut out: Option<&mut AcplFrame>,
) -> R<()> {
    let n = cfg.num_param_bands as usize;
    let st = cfg.param_band as usize;
    let mut tsl = [0i32; 2];
    let interp = b.bit()? as i32;
    let n_sets = b.bit()? as i32 + 1;
    if interp == 1 {
        for v in tsl.iter_mut().take(n_sets as usize) {
            *v = b.ui(5)?;
        }
    }
    if let Some(o) = out.as_deref_mut() {
        *o = AcplFrame {
            kind: GRP_DATA,
            cfg: *cfg,
            interp,
            n_sets,
            ts: tsl,
            ..Default::default()
        };
    }
    for p in 0..11 {
        let q = if ACPL_WHICH[p] != 0 {
            cfg.quant_mode_1
        } else {
            cfg.quant_mode_0
        };
        let qi = if q != 0 { 1 } else { 0 };
        let base = 6 * ACPL_TYPE[p] + 3 * qi;
        let off = ACPL_CB_OFF[ACPL_TYPE[p]][qi];
        for s in 0..n_sets as usize {
            let mut cur = [0i32; ACPL_NB];
            if b.bit()? == 0 {
                let v = bk.acpl[base].decode(b)?;
                cur[st] = v - off[0];
                for k in st + 1..n {
                    cur[k] = cur[k - 1] + (bk.acpl[base + 1].decode(b)? - off[1]);
                }
            } else {
                for k in st..n {
                    let v = bk.acpl[base + 2].decode(b)?;
                    let prev = match qs.as_deref() {
                        Some(q) if (k as i32) < q.n[p] => q.q[p][k],
                        _ => 0,
                    };
                    cur[k] = prev + (v - off[2]);
                }
            }
            if let Some(o) = out.as_deref_mut() {
                o.q[p][s][..n].copy_from_slice(&cur[..n]);
            }
            if let Some(q) = qs.as_deref_mut() {
                q.q[p][..n].copy_from_slice(&cur[..n]);
                q.n[p] = n as i32;
            }
        }
    }
    Ok(())
}

/// acpl_data_1ch (Table 61); with out, differentially decoded against qs (updated).
pub fn acpl_data_1ch(
    b: &mut Bits,
    bk: &AspxBooks,
    cfg: &Acpl1Cfg,
    mut qs: Option<&mut Acpl1Q>,
    mut out: Option<&mut Acpl1Frame>,
) -> R<()> {
    let n = cfg.num_param_bands as usize;
    let st = cfg.param_band as usize;
    let qm = if cfg.quant_mode != 0 { 1 } else { 0 };
    let mut tsl = [0i32; 2];
    let interp = b.bit()? as i32;
    let n_sets = b.bit()? as i32 + 1;
    if interp == 1 {
        for v in tsl.iter_mut().take(n_sets as usize) {
            *v = b.ui(5)?;
        }
    }
    if let Some(o) = out.as_deref_mut() {
        *o = Acpl1Frame {
            kind: GRP_DATA,
            cfg: *cfg,
            interp,
            n_sets,
            ts: tsl,
            ..Default::default()
        };
    }
    for p in 0..2 {
        let base = 6 * p + 3 * qm;
        let off = ACPL_CB_OFF[p][qm];
        for s in 0..n_sets as usize {
            let mut cur = [0i32; ACPL_NB];
            if b.bit()? == 0 {
                let v = bk.acpl[base].decode(b)?;
                cur[st] = v - off[0];
                for k in st + 1..n {
                    cur[k] = cur[k - 1] + (bk.acpl[base + 1].decode(b)? - off[1]);
                }
            } else {
                for k in st..n {
                    let v = bk.acpl[base + 2].decode(b)?;
                    let prev = match qs.as_deref() {
                        Some(q) if (k as i32) < q.qn[p] => q.q[p][k],
                        _ => 0,
                    };
                    cur[k] = prev + (v - off[2]);
                }
            }
            if let Some(o) = out.as_deref_mut() {
                o.q[p][s][..n].copy_from_slice(&cur[..n]);
            }
            if let Some(q) = qs.as_deref_mut() {
                q.q[p][..n].copy_from_slice(&cur[..n]);
                q.qn[p] = n as i32;
            }
        }
    }
    Ok(())
}
