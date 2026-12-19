// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

/// An A-JOC substream's downmix (core decoding): b_static_dmx a 5_X element, else a var_channel_element of n
/// signals (1 .. 7). The OAMD and A-JOC side information follow the A-SPX blocks (`tail`).
#[allow(clippy::too_many_arguments)]
pub fn parse_ajoc(
    b: &mut Bits,
    bk: &Books,
    b_iframe: bool,
    lfe: bool,
    static_dmx: bool,
    n: i32,
    n_umx: i64,
    el: &mut Element,
) -> R<()> {
    const SL: [&[usize]; 8] = [
        &[0],
        &[K_C],
        &[K_L, K_R],
        &[K_L, K_R, K_C],
        &[K_L, K_R, K_LS, K_RS],
        &[K_L, K_R, K_LS, K_RS, K_C],
        &[K_L, K_R, K_LS, K_RS, K_X1, K_X2],
        &[K_L, K_R, K_LS, K_RS, K_X1, K_X2, K_C],
    ];
    const PG: [i32; 3] = [0, 1, 3];
    if n_umx > 64 {
        return Err(e::ELEMENT_PARSE);
    }
    if static_dmx {
        parse_5x_lfe(b, bk, b_iframe, lfe, el, None)?;
        el.tail = 1;
        return Ok(());
    }
    if !(1..=7).contains(&n) {
        return Err(e::ELEMENT_PARSE);
    }
    element_reset(el);
    audio_size(b, el, None)?;
    if b.flag()? {
        b.u(n as u32)?;
    }
    el.mode = b.bit()? as i32;
    if el.mode == 1 {
        if b_iframe {
            el.aspx_cfg = aspx_config(b)?;
            el.has_aspx_cfg = true;
        }
        if n <= 5 {
            companding_control(b, n, el)?;
        }
    }
    if lfe {
        mono_data(b, bk, true, el, K_LFE)?;
    }
    let sl = SL[n as usize];
    let n_pairs = (n / 2) as usize;
    if n % 2 == 1 {
        if n == 1 {
            mono_data(b, bk, false, el, K_C)?;
        } else {
            for p in 0..n_pairs - 1 {
                two_ch(b, bk, el, sl[2 * p], sl[2 * p + 1], false)?;
            }
            if b.bit()? == 0 {
                two_ch(b, bk, el, sl[2 * n_pairs - 2], sl[2 * n_pairs - 1], false)?;
                mono_data(b, bk, false, el, sl[n as usize - 1])?;
            } else {
                n_ch(
                    b,
                    bk,
                    el,
                    &[sl[2 * n_pairs - 2], sl[2 * n_pairs - 1], sl[n as usize - 1]],
                )?;
            }
        }
    } else {
        for p in 0..n_pairs {
            two_ch(b, bk, el, sl[2 * p], sl[2 * p + 1], false)?;
        }
    }
    let mut nb = 0;
    if el.mode == 1 {
        for &pg in PG.iter().take(n_pairs) {
            el.blk_grp[nb] = pg;
            el.blk_two[nb] = 1;
            nb += 1;
        }
        if n % 2 == 1 {
            el.blk_grp[nb] = 2;
            el.blk_two[nb] = 0;
            nb += 1;
        }
    }
    el.n_blocks = nb as i32;
    el.comp_var = true;
    el.comp_c = n - 1;
    el.tail = 1;
    el.bits_end = b.p;
    Ok(())
}

/// audio_data_objs (TS 103 190-2 6.2.3.2): the LFE's mono_data, then the element of n objects.
pub fn parse_objs(
    b: &mut Bits,
    bk: &Books,
    b_iframe: bool,
    n: i32,
    lfe: bool,
    el: &mut Element,
) -> R<()> {
    let ol = if lfe { Some(bk) } else { None };
    match n {
        1 => parse_mono(b, bk, b_iframe, el, ol)?,
        2 => parse_pair(b, bk, b_iframe, el, ol)?,
        3 => parse_3_0(b, bk, b_iframe, el, ol)?,
        5 => parse_5x_lfe(b, bk, b_iframe, false, el, ol)?,
        _ => return Err(e::ELEMENT_PARSE),
    }
    if (n == 2 || n == 5) && el.mode > 1 {
        return Err(e::ELEMENT_PARSE);
    }
    el.tail = 2;
    Ok(())
}
