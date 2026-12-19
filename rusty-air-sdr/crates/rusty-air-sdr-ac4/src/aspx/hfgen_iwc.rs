// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub(super) fn hfgen_iwc(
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

pub(super) fn book_kind(signal: bool, qmode: i32, smode: i32) -> usize {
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

pub(super) fn ec_sig(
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

pub(super) fn ec_noise(
    b: &mut Bits,
    bk: &AspxBooks,
    t: &AspxTab,
    c: &mut AspxChd,
    smode: i32,
) -> R<()> {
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
