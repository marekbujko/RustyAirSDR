// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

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

pub(super) fn patches(t: &mut AspxTab, c: &AspxCfg) -> Option<()> {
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

pub(super) fn int_class(b: &mut Bits) -> R<i32> {
    if !b.flag()? {
        return Ok(FIXFIX);
    }
    if !b.flag()? {
        return Ok(FIXVAR);
    }
    Ok(if b.flag()? { VARVAR } else { VARFIX })
}

pub(super) fn freq_res(borders: &[i32], atsg: i32, tsg_ptr: i32, mode: i32, nats: i32) -> i32 {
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

pub(super) fn sine_at_end(
    st: &mut AspxState,
    grp: usize,
    ch: usize,
    tsg_ptr: i32,
    num_env: i32,
) -> i32 {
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

pub(super) fn tab_border(nats: i32, n: i32, a: &mut [i32]) -> Option<()> {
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
pub(super) fn aspx_framing(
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

pub(super) fn delta_dir(b: &mut Bits, c: &mut AspxChd) -> R<()> {
    for e in 0..c.fr.num_env as usize {
        c.dir_sig[e] = b.bit()? as i32;
    }
    for e in 0..c.fr.num_noise as usize {
        c.dir_noise[e] = b.bit()? as i32;
    }
    Ok(())
}

pub(super) fn read_bits(b: &mut Bits, n: i32, dst: &mut [u8]) -> R<()> {
    for v in dst.iter_mut().take(n as usize) {
        *v = b.bit()? as u8;
    }
    Ok(())
}
