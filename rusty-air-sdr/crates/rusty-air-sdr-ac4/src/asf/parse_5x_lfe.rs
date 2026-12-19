// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub fn parse_5x_lfe(
    b: &mut Bits,
    bk: &Books,
    b_iframe: bool,
    has_lfe: bool,
    el: &mut Element,
    objs_lfe: Option<&Books>,
) -> R<()> {
    element_reset(el);
    audio_size(b, el, objs_lfe)?;
    el.mode = b.ui(3)?;
    if el.mode == 4 {
        el.acpl3 = true;
        if b_iframe {
            el.aspx_cfg = aspx_config(b)?;
            el.acpl_cfg = acpl_config_2ch(b)?;
            el.has_aspx_cfg = true;
            el.has_acpl_cfg = true;
        }
        if has_lfe {
            mono_data(b, bk, true, el, K_LFE)?;
        }
        companding_control(b, 2, el)?;
        two_ch(b, bk, el, K_L, K_R, true)?;
        set_blocks(el, 1, 0, 1, 0, 0, 0, 0);
        el.bits_end = b.p;
        return Ok(());
    }
    if el.mode == 2 || el.mode == 3 {
        el.acpl1 = ACPL1_5X;
        if b_iframe {
            el.aspx_cfg = aspx_config(b)?;
            el.acpl1_cfg = acpl_config_1ch(b, el.mode == 2)?;
            el.has_aspx_cfg = true;
            el.has_acpl_cfg = true;
        }
        if has_lfe {
            mono_data(b, bk, true, el, K_LFE)?;
        }
        companding_control(b, 3, el)?;
        let cc = b.flag()?;
        if cc {
            n_ch(b, bk, el, &[K_L, K_R, K_C])?;
        } else {
            two_ch(b, bk, el, K_L, K_R, false)?;
        }
        if el.mode == 2 {
            let lmax = largest_len(&el.fr[K_L], &el.fr[K_R]);
            let master = b.ui(n_side_bits(lmax))?;
            let s0 = el.n_st;
            let (fl, fr) = (el.fr[K_L], el.fr[K_R]);
            let s = new_st(el)?;
            chparam_info(b, bk, &fl, &mut el.st[s])?;
            let s = new_st(el)?;
            chparam_info(b, bk, &fr, &mut el.st[s])?;
            el.fr[K_LS] = master_framing(&fl, master, lmax)?;
            el.fr[K_RS] = master_framing(&fr, master, lmax)?;
            track(b, bk, el, K_LS)?;
            track(b, bk, el, K_RS)?;
            el.n_side = 2;
            el.side[0] = Side {
                ka: K_L,
                kb: K_LS,
                st: s0,
            };
            el.side[1] = Side {
                ka: K_R,
                kb: K_RS,
                st: s0 + 1,
            };
        }
        if !cc {
            mono_data(b, bk, false, el, K_C)?;
        }
        set_blocks(el, 2, 0, 1, 2, 0, 0, 0);
        el.n_acpl1 = 2;
        el.bits_end = b.p;
        return Ok(());
    }
    if el.mode > 1 {
        return Err(e::ELEMENT_PARSE);
    }
    if b_iframe && el.mode == 1 {
        el.aspx_cfg = aspx_config(b)?;
        el.has_aspx_cfg = true;
    }
    if has_lfe {
        mono_data(b, bk, true, el, K_LFE)?;
    }
    if el.mode == 1 {
        companding_control(b, 5, el)?;
    }
    match b.u(2)? {
        0 => {
            if b.flag()? {
                two_ch(b, bk, el, K_L, K_LS, false)?;
                two_ch(b, bk, el, K_R, K_RS, false)?;
            } else {
                two_ch(b, bk, el, K_L, K_R, false)?;
                two_ch(b, bk, el, K_LS, K_RS, false)?;
            }
            mono_data(b, bk, false, el, K_C)?;
        }
        1 => {
            n_ch(b, bk, el, &[K_L, K_R, K_C])?;
            two_ch(b, bk, el, K_LS, K_RS, false)?;
        }
        2 => {
            n_ch(b, bk, el, &[K_L, K_R, K_LS, K_RS])?;
            mono_data(b, bk, false, el, K_C)?;
        }
        _ => n_ch(b, bk, el, &[K_L, K_R, K_C, K_LS, K_RS])?,
    }
    if el.mode == 1 {
        set_blocks(el, 3, 0, 1, 1, 1, 2, 0);
    } else {
        set_blocks(el, 0, 0, 0, 0, 0, 0, 0);
    }
    el.bits_end = b.p;
    Ok(())
}

pub fn parse_pair(
    b: &mut Bits,
    bk: &Books,
    b_iframe: bool,
    el: &mut Element,
    objs_lfe: Option<&Books>,
) -> R<()> {
    element_reset(el);
    audio_size(b, el, objs_lfe)?;
    el.mode = b.ui(2)?;
    if b_iframe && el.mode >= 1 {
        el.aspx_cfg = aspx_config(b)?;
        el.has_aspx_cfg = true;
        if el.mode >= 2 {
            el.acpl1_cfg = acpl_config_1ch(b, el.mode == 2)?;
            el.has_acpl_cfg = true;
        }
    }
    if el.mode == 1 {
        companding_control(b, 2, el)?;
    } else if el.mode >= 2 {
        companding_control(b, 1, el)?;
    }
    if el.mode <= 1 {
        two_ch(b, bk, el, K_L, K_R, true)?;
        set_blocks(el, if el.mode == 1 { 1 } else { 0 }, 0, 1, 0, 0, 0, 0);
    } else if el.mode == 2 {
        let st = new_st(el)?;
        if b.flag()? {
            el.fr[K_L] = framing_parse_ex(b, bk.fl, true, false)?;
            let f = el.fr[K_L];
            chparam_info(b, bk, &f, &mut el.st[st])?;
            el.fr[K_R] = framing_side(&f);
        } else {
            if b.bit()? != 0 {
                return Err(e::ELEMENT_PARSE);
            }
            el.fr[K_L] = framing_parse(b, bk.fl)?;
            if b.bit()? != 0 {
                return Err(e::ELEMENT_PARSE);
            }
            let f = framing_parse_ex(b, bk.fl, false, true)?;
            el.fr[K_R] = framing_side(&f);
        }
        track(b, bk, el, K_L)?;
        track(b, bk, el, K_R)?;
        set_blocks(el, 1, 0, 0, 0, 0, 0, 0);
        el.acpl1 = ACPL1_PAIR;
        el.n_acpl1 = 1;
    } else {
        mono_data(b, bk, false, el, K_L)?;
        el.r_silent = true;
        set_blocks(el, 1, 0, 0, 0, 0, 0, 0);
        el.acpl1 = ACPL1_PAIR;
        el.n_acpl1 = 1;
    }
    el.bits_end = b.p;
    Ok(())
}

/// single_channel_element (Table 20): the track on C.
pub fn parse_mono(
    b: &mut Bits,
    bk: &Books,
    b_iframe: bool,
    el: &mut Element,
    objs_lfe: Option<&Books>,
) -> R<()> {
    element_reset(el);
    audio_size(b, el, objs_lfe)?;
    el.mode = b.bit()? as i32;
    if b_iframe && el.mode == 1 {
        el.aspx_cfg = aspx_config(b)?;
        el.has_aspx_cfg = true;
    }
    if el.mode == 1 {
        companding_control(b, 1, el)?;
    }
    mono_data(b, bk, false, el, K_C)?;
    el.comp_c = 0;
    set_blocks(el, if el.mode == 1 { 1 } else { 0 }, 2, 0, 0, 0, 0, 0);
    el.bits_end = b.p;
    Ok(())
}

/// 3_0_channel_element (Table 24).
pub fn parse_3_0(
    b: &mut Bits,
    bk: &Books,
    b_iframe: bool,
    el: &mut Element,
    objs_lfe: Option<&Books>,
) -> R<()> {
    element_reset(el);
    audio_size(b, el, objs_lfe)?;
    el.mode = b.bit()? as i32;
    if el.mode == 1 {
        if b_iframe {
            el.aspx_cfg = aspx_config(b)?;
            el.has_aspx_cfg = true;
        }
        companding_control(b, 3, el)?;
    }
    if b.bit()? == 0 {
        two_ch(b, bk, el, K_L, K_R, true)?;
        mono_data(b, bk, false, el, K_C)?;
    } else {
        n_ch(b, bk, el, &[K_L, K_R, K_C])?;
    }
    set_blocks(el, if el.mode == 1 { 2 } else { 0 }, 0, 1, 2, 0, 0, 0);
    el.bits_end = b.p;
    Ok(())
}

pub(super) fn add_ch_sides(b_el: &mut Element, s0: usize, base: [usize; 2]) -> R<()> {
    for i in 0..2 {
        let fb = &b_el.fr[base[i]];
        let fa = &b_el.fr[if i == 1 { K_X2 } else { K_X1 }];
        if fb.num_windows != fa.num_windows {
            return Err(e::ADD_CH);
        }
        for w in 0..fb.num_windows as usize {
            if fb.glen[fb.w2g[w] as usize] != fa.glen[fa.w2g[w] as usize] {
                return Err(e::ADD_CH);
            }
        }
        b_el.side[i] = Side {
            ka: base[i],
            kb: if i == 1 { K_X2 } else { K_X1 },
            st: s0 + i,
        };
    }
    b_el.n_side = 2;
    Ok(())
}

/// 7_X_channel_element (Table 33), codec modes SIMPLE and ASPX, ch_mode 5 - 10.
pub fn parse_7x(b: &mut Bits, bk: &Books, b_iframe: bool, ch_mode: i32, el: &mut Element) -> R<()> {
    let has_lfe = ch_mode % 2 == 0;
    let l340 = ch_mode <= 6;
    element_reset(el);
    audio_size(b, el, None)?;
    el.mode = b.ui(2)?;
    if el.mode >= 2 {
        return Err(e::ELEMENT_PARSE);
    }
    if b_iframe && el.mode == 1 {
        el.aspx_cfg = aspx_config(b)?;
        el.has_aspx_cfg = true;
    }
    if has_lfe {
        mono_data(b, bk, true, el, K_LFE)?;
    }
    let cc = b.ui(2)?;
    match cc {
        0 => {
            if b.flag()? {
                two_ch(b, bk, el, K_L, K_LS, false)?;
                two_ch(b, bk, el, K_R, K_RS, false)?;
            } else {
                two_ch(b, bk, el, K_L, K_R, false)?;
                two_ch(b, bk, el, K_LS, K_RS, false)?;
            }
        }
        1 => {
            n_ch(b, bk, el, &[K_L, K_R, K_C])?;
            two_ch(b, bk, el, K_LS, K_RS, false)?;
        }
        2 => n_ch(b, bk, el, &[K_L, K_R, K_LS, K_RS])?,
        _ => n_ch(b, bk, el, &[K_L, K_R, K_C, K_LS, K_RS])?,
    }
    let base = if l340 { [K_LS, K_RS] } else { [K_L, K_R] };
    let mut s0 = None;
    if b.flag()? {
        s0 = Some(el.n_st);
        for &bi in &base {
            let f = el.fr[bi];
            let s = new_st(el)?;
            chparam_info(b, bk, &f, &mut el.st[s])?;
        }
    }
    two_ch(b, bk, el, K_X1, K_X2, false)?;
    if cc == 0 || cc == 2 {
        mono_data(b, bk, false, el, K_C)?;
    }
    if let Some(s0) = s0 {
        add_ch_sides(el, s0, base)?;
    }
    if el.mode == 1 {
        set_blocks(el, 4, 0, 1, 1, 1, 2, 0);
        el.blk_grp[3] = 3;
        el.blk_two[3] = 1;
    } else {
        set_blocks(el, 0, 0, 0, 0, 0, 0, 0);
    }
    el.bits_end = b.p;
    Ok(())
}

/// immersive_channel_element (TS 103 190-2 6.2.4.1), b_5fronts 0, immersive_codec_mode ASPX_ACPL_2.
pub fn parse_ice(
    b: &mut Bits,
    bk: &Books,
    b_iframe: bool,
    ch_mode: i32,
    el: &mut Element,
) -> R<()> {
    let has_lfe = ch_mode == 12 || ch_mode == 14;
    let mut mono_c = false;
    element_reset(el);
    audio_size(b, el, None)?;
    el.mode = if b.flag()? { 4 } else { b.ui(2)? };
    if ch_mode >= 13 || el.mode != 3 {
        return Err(e::ELEMENT_PARSE);
    }
    if b_iframe {
        el.aspx_cfg = aspx_config(b)?;
        el.has_aspx_cfg = true;
        el.acpl1_cfg = acpl_config_1ch(b, false)?;
        el.has_acpl_cfg = true;
    }
    if has_lfe {
        mono_data(b, bk, true, el, K_LFE)?;
    }
    match b.u(2)? {
        0 => {
            if b.flag()? {
                two_ch(b, bk, el, K_L, K_LS, false)?;
                two_ch(b, bk, el, K_R, K_RS, false)?;
            } else {
                two_ch(b, bk, el, K_L, K_R, false)?;
                two_ch(b, bk, el, K_LS, K_RS, false)?;
            }
            mono_c = true;
        }
        1 => {
            n_ch(b, bk, el, &[K_L, K_R, K_C])?;
            two_ch(b, bk, el, K_LS, K_RS, false)?;
        }
        2 => {
            n_ch(b, bk, el, &[K_L, K_R, K_LS, K_RS])?;
            mono_c = true;
        }
        _ => n_ch(b, bk, el, &[K_L, K_R, K_C, K_LS, K_RS])?,
    }
    if mono_c {
        mono_data(b, bk, false, el, K_C)?;
    }
    let base = [K_LS, K_RS];
    let mut s0 = None;
    if b.flag()? {
        s0 = Some(el.n_st);
        for &bi in &base {
            let f = el.fr[bi];
            let s = new_st(el)?;
            chparam_info(b, bk, &f, &mut el.st[s])?;
        }
    }
    two_ch(b, bk, el, K_X1, K_X2, false)?;
    if let Some(s0) = s0 {
        add_ch_sides(el, s0, base)?;
    }
    set_blocks(el, 4, 0, 1, 1, 1, 3, 1);
    el.blk_grp[3] = 2;
    el.blk_two[3] = 0;
    el.acpl1 = ACPL1_ICE;
    el.n_acpl1 = 4;
    el.bits_end = b.p;
    Ok(())
}
