// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub(super) fn band_nonzero(c: &Chan, f: &Framing, g: usize, sfb: i32) -> bool {
    let t = f.tab(g);
    let nw = f.nwin[g];
    let base = f.gbase[g];
    if sfb + 1 >= t.num_sfb + 1 {
        return false;
    }
    let lo = base + t.off[sfb as usize] as i32 * nw;
    let hi = (base + t.off[sfb as usize + 1] as i32 * nw).min(c.n_lines);
    (lo..hi).any(|k| c.lines[k as usize] != 0)
}

pub(super) fn sf_data(b: &mut Bits, bk: &Books, f: &Framing, c: &mut Chan) -> R<()> {
    let mut sfb_cb = [[0u8; MAX_SFB]; MAX_WIN];
    let mut sects = [[Sect::default(); MAX_SFB]; MAX_WIN];
    let mut n_sect = [0usize; MAX_WIN];
    let gn = f.num_groups as usize;
    for g in 0..gn {
        n_sect[g] = section_data(
            b,
            f.gmax[g],
            n_sect_bits(f, g),
            &mut sfb_cb[g],
            &mut sects[g],
        )?;
    }
    let mut total = 0;
    for g in 0..gn {
        let t = f.tab(g);
        let m = f.gmax[g].min(t.num_sfb);
        let en = f.gbase[g] + t.off[m as usize] as i32 * f.nwin[g];
        if en > total {
            total = en;
        }
    }
    if total > MAX_FRAME as i32 {
        total = MAX_FRAME as i32;
    }
    c.n_lines = total;
    c.lines[..total as usize].iter_mut().for_each(|v| *v = 0);
    for g in 0..gn {
        spectral_data(b, bk, &sects[g][..n_sect[g]], f, g, &mut c.lines, total)?;
    }
    let mut cur = b.ui(8)?;
    let mut first = false;
    for g in 0..gn {
        for sfb in 0..f.gmax[g] {
            c.sfs[g][sfb as usize] = SF_NONE;
            if sfb_cb[g][sfb as usize] != 0 && band_nonzero(c, f, g, sfb) {
                if first {
                    cur += bk.sf.decode(b)? - SF_CENTRE;
                    if !(0..=255).contains(&cur) {
                        return Err(e::SF_RANGE);
                    }
                } else {
                    first = true;
                }
                c.sfs[g][sfb as usize] = cur as i16;
            }
        }
    }
    c.has_snf = b.flag()?;
    if c.has_snf {
        for g in 0..gn {
            for sfb in 0..f.gmax[g] {
                c.snf[g][sfb as usize] = SF_NONE;
                if sfb_cb[g][sfb as usize] == 0 || !band_nonzero(c, f, g, sfb) {
                    c.snf[g][sfb as usize] = (bk.snf.decode(b)? - SNF_CENTRE) as i16;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn sap_data(b: &mut Bits, bk: &Books, f: &Framing, st: &mut Stereo) -> R<()> {
    let gn = f.num_groups as usize;
    st.coeff_all = b.flag()?;
    for g in 0..gn {
        let m = f.gmax[g] as usize;
        if st.coeff_all {
            for sfb in 0..m {
                st.coeff_used[g][sfb] = 1;
            }
            continue;
        }
        let mut sfb = 0;
        while sfb < m {
            let v = b.bit()? as u8;
            st.coeff_used[g][sfb] = v;
            if sfb + 1 < m {
                st.coeff_used[g][sfb + 1] = v;
            }
            sfb += 2;
        }
    }
    st.delta_code_time = if gn != 1 { b.bit()? as i32 } else { 0 };
    for g in 0..gn {
        let m = f.gmax[g] as usize;
        for sfb in 0..m {
            st.dpcm[g][sfb] = SF_NONE;
        }
        let mut sfb = 0;
        while sfb < m {
            if st.coeff_used[g][sfb] != 0 {
                st.dpcm[g][sfb] = bk.sf.decode(b)? as i16;
            }
            sfb += 2;
        }
    }
    Ok(())
}

pub(super) fn chparam_info(b: &mut Bits, bk: &Books, f: &Framing, st: &mut Stereo) -> R<()> {
    st.sap_mode = b.ui(2)?;
    if st.sap_mode == 1 {
        for g in 0..f.num_groups as usize {
            for sfb in 0..f.gmax[g] as usize {
                st.ms_used[g][sfb] = b.bit()? as u8;
            }
        }
    } else if st.sap_mode == 3 {
        sap_data(b, bk, f, st)?;
    }
    Ok(())
}

pub(super) fn new_st(e: &mut Element) -> R<usize> {
    if e.n_st >= MAX_ST {
        return Err(e::ELEMENT_PARSE);
    }
    let i = e.n_st;
    e.n_st += 1;
    e.st[i].sap_mode = -1;
    Ok(i)
}

pub(super) fn track(b: &mut Bits, bk: &Books, el: &mut Element, k: usize) -> R<()> {
    let f = el.fr[k];
    sf_data(b, bk, &f, &mut el.ch[k])?;
    el.has_ch[k] = true;
    el.order[el.n_order] = k;
    el.n_order += 1;
    Ok(())
}

pub(super) fn add_step(el: &mut Element, kind: i32, matsel: i32, st0: usize, keys: &[usize]) {
    if el.n_steps >= 4 {
        return;
    }
    let s = el.n_steps;
    el.n_steps += 1;
    el.steps[s].kind = kind;
    el.steps[s].nk = keys.len() as i32;
    el.steps[s].matsel = matsel;
    el.steps[s].st0 = st0 as i32;
    el.steps[s].key[..keys.len()].copy_from_slice(keys);
}

pub(super) fn two_ch(
    b: &mut Bits,
    bk: &Books,
    el: &mut Element,
    k0: usize,
    k1: usize,
    sd: bool,
) -> R<()> {
    let st0 = el.n_st;
    let st = new_st(el)?;
    if b.flag()? {
        el.fr[k0] = framing_parse(b, bk.fl)?;
        let f = el.fr[k0];
        chparam_info(b, bk, &f, &mut el.st[st])?;
        el.fr[k1] = el.fr[k0];
    } else {
        if sd && b.bit()? != 0 {
            return Err(e::ELEMENT_PARSE);
        }
        el.fr[k0] = framing_parse(b, bk.fl)?;
        if sd && b.bit()? != 0 {
            return Err(e::ELEMENT_PARSE);
        }
        el.fr[k1] = framing_parse(b, bk.fl)?;
    }
    track(b, bk, el, k0)?;
    track(b, bk, el, k1)?;
    add_step(el, 2, 0, st0, &[k0, k1]);
    Ok(())
}

pub(super) fn n_ch(b: &mut Bits, bk: &Books, el: &mut Element, keys: &[usize]) -> R<()> {
    let n = keys.len();
    let st0 = el.n_st;
    let mut matsel = 0;
    el.fr[keys[0]] = framing_parse(b, bk.fl)?;
    for i in 1..n {
        el.fr[keys[i]] = el.fr[keys[0]];
    }
    if n != 4 {
        matsel = b.ui(4)?;
        if matsel > 11 {
            return Err(e::CHEL_MATSEL);
        }
    }
    let f = el.fr[keys[0]];
    for _ in 0..(if n == 3 { 2 } else { n }) {
        let s = new_st(el)?;
        chparam_info(b, bk, &f, &mut el.st[s])?;
    }
    for &k in keys {
        track(b, bk, el, k)?;
    }
    add_step(el, n as i32, matsel, st0, keys);
    Ok(())
}

pub(super) fn mono_data(b: &mut Bits, bk: &Books, lfe: bool, el: &mut Element, k: usize) -> R<()> {
    if lfe {
        el.fr[k] = framing_lfe(b, bk.fl)?;
    } else {
        if b.bit()? != 0 {
            return Err(e::ELEMENT_PARSE);
        }
        el.fr[k] = framing_parse(b, bk.fl)?;
    }
    track(b, bk, el, k)
}

pub(super) fn master_framing(src: &Framing, master: i32, lmax: i32) -> R<Framing> {
    let mut f = *src;
    let t = MSFB_MASTER.iter().rev().find(|m| m.lmax == lmax);
    let nh = if src.different { 2 } else { 1 };
    f.n_max_sfb_side = nh;
    for h in 0..nh as usize {
        let len = src.lens[h];
        let mut m = -1;
        if len == lmax {
            m = master;
        } else if let Some(t) = t {
            for (i, &l) in t.len.iter().enumerate().take(t.v.len()) {
                if l == len && master < t.n_rows {
                    m = t.v[i][master as usize] as i32;
                }
            }
        }
        if m < 0 {
            return Err(e::MAX_SFB);
        }
        if m > sfb_for(len).expect("len").num_sfb {
            return Err(e::MAX_SFB);
        }
        f.max_sfb_side[h] = m;
    }
    f.side = true;
    framing_derive(&mut f);
    Ok(f)
}

pub(super) fn largest_len(a: &Framing, b: &Framing) -> i32 {
    a.lens[0].max(a.lens[1]).max(b.lens[0]).max(b.lens[1])
}

pub(super) fn companding_control(b: &mut Bits, num_chan: i32, el: &mut Element) -> R<()> {
    let sync = if num_chan > 1 { b.flag()? } else { false };
    let nc = if sync { 1 } else { num_chan };
    let mut all = true;
    el.comp_present = true;
    el.comp_sync = sync;
    el.comp_n = nc;
    el.comp_avg = 0;
    for i in 0..nc as usize {
        el.comp_on[i] = b.bit()? as i32;
        if el.comp_on[i] == 0 {
            all = false;
        }
    }
    if !all {
        el.comp_avg = b.bit()? as i32;
    }
    Ok(())
}

pub(super) fn audio_size(b: &mut Bits, el: &mut Element, objs_lfe: Option<&Books>) -> R<()> {
    let mut asz = b.u(15)? as u64;
    if b.flag()? {
        asz += b.vb(7)? << 15;
        b.align();
    }
    el.audio_size = asz.min(1u64 << 40) as usize;
    el.audio_start = b.p;
    if let Some(bk) = objs_lfe {
        mono_data(b, bk, true, el, K_LFE)?;
    }
    Ok(())
}

pub(super) fn aspx_config(b: &mut Bits) -> R<AspxCfg> {
    Ok(AspxCfg {
        quant_mode_env: b.ui(1)?,
        start_freq: b.ui(3)?,
        stop_freq: b.ui(2)?,
        master_freq_scale: b.ui(1)?,
        interpolation: b.ui(1)?,
        preflat: b.ui(1)?,
        limiter: b.ui(1)?,
        noise_sbg: b.ui(2)?,
        num_env_bits_fixfix: b.ui(1)?,
        freq_res_mode: b.ui(2)?,
    })
}

pub(super) fn acpl_config_2ch(b: &mut Bits) -> R<AcplCfg> {
    let num_param_bands = NPB[b.u(2)? as usize];
    let quant_mode_0 = b.ui(1)?;
    let quant_mode_1 = b.ui(1)?;
    Ok(AcplCfg {
        num_param_bands,
        param_band: 0,
        quant_mode_0,
        quant_mode_1,
    })
}

pub(super) fn acpl_config_1ch(b: &mut Bits, partial: bool) -> R<Acpl1Cfg> {
    let num_param_bands = NPB[b.u(2)? as usize];
    let quant_mode = b.ui(1)?;
    let mut c = Acpl1Cfg {
        num_param_bands,
        param_band: 0,
        qmf_band: 0,
        quant_mode,
    };
    if partial {
        c.qmf_band = b.ui(3)? + 1;
        c.param_band = crate::acpl::sb_to_pb_one(c.num_param_bands, c.qmf_band);
    }
    Ok(c)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn set_blocks(
    el: &mut Element,
    n: i32,
    g0: i32,
    t0: i32,
    g1: i32,
    t1: i32,
    g2: i32,
    t2: i32,
) {
    el.blk_grp[3] = 3;
    el.blk_two[3] = 1;
    el.n_blocks = n;
    el.blk_grp[0] = g0;
    el.blk_two[0] = t0;
    el.blk_grp[1] = g1;
    el.blk_two[1] = t1;
    el.blk_grp[2] = g2;
    el.blk_two[2] = t2;
}

pub(super) fn element_reset(el: &mut Element) {
    el.acpl3 = false;
    el.acpl1 = ACPL1_NONE;
    el.n_acpl1 = 0;
    el.r_silent = false;
    el.comp_present = false;
    el.comp_var = false;
    el.tail = 0;
    el.has_aspx_cfg = false;
    el.has_acpl_cfg = false;
    el.n_st = 0;
    el.n_steps = 0;
    el.n_side = 0;
    el.n_order = 0;
    el.comp_c = 2;
    el.has_ch = [false; NCH];
}

/// 5_X_channel_element (Table 25).
pub fn parse_5x(b: &mut Bits, bk: &Books, b_iframe: bool, el: &mut Element) -> R<()> {
    parse_5x_lfe(b, bk, b_iframe, true, el, None)
}
