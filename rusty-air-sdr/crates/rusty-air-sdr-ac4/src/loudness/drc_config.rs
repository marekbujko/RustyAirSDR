// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub(super) fn drc_config(b: &mut Bits) -> R<DrcConfig> {
    let n = (b.u(3)? + 1) as usize;
    let mut c = DrcConfig::default();
    for i in 0..n {
        let mut m = DrcMode {
            id: b.u(3)? as i32,
            ..Default::default()
        };
        if m.id > 3 {
            m.lo = -(b.u(5)? as f64);
            m.hi = -(b.u(5)? as f64);
        } else {
            m.lo = MODE_RANGE[m.id as usize][0];
            m.hi = MODE_RANGE[m.id as usize][1];
        }
        if b.flag()? {
            let rid = b.u(3)? as i32;
            let mut src = None;
            for j in 0..i {
                if c.m[j].id == rid {
                    src = Some(c.m[j]);
                }
            }
            if let Some(s) = src {
                let (lo, hi, id) = (m.lo, m.hi, m.id);
                m = s;
                m.id = id;
                m.lo = lo;
                m.hi = hi;
            } else {
                m.curve_flag = 1;
                m.has_curve = 0;
                m.default_profile = 0;
            }
        } else if !b.flag()? {
            m.curve_flag = b.bit()? as i32;
            m.default_profile = 0;
            if m.curve_flag != 0 {
                c.m[i] = m;
                compression_curve(b, &mut c.m[i])?;
                m = c.m[i];
                m.has_curve = 1;
            } else {
                m.gains_config = b.u(2)? as i32;
            }
        } else {
            m.curve_flag = 1;
            m.default_profile = 1;
        }
        c.m[i] = m;
    }
    c.n_modes = n as i32;
    c.eac3_profile = b.u(3)? as i32;
    c.valid = true;
    Ok(c)
}

pub(super) fn drc_subframes(fl: i32) -> i32 {
    match fl {
        384 => 1,
        512 => 2,
        768 | 960 => 3,
        1024 => 4,
        1536 | 1920 => 6,
        2048 => 8,
        _ => 1,
    }
}

pub(super) fn drc_gains(
    b: &mut Bits,
    hcb: &Huff,
    cfg: i32,
    n_ch: i32,
    n_sf: i32,
    g: &mut DrcGains,
) -> R<()> {
    const NB: [i32; 4] = [1, 1, 2, 4];
    let nb = NB[(cfg & 3) as usize];
    *g = DrcGains::default();
    let g0 = b.u(7)? as i32 - 64;
    g.present = true;
    if cfg == 0 {
        g.n_ch = 1;
        g.n_sf = 1;
        g.n_band = 1;
        g.g[0][0][0] = g0;
        return Ok(());
    }
    g.n_ch = n_ch;
    g.n_sf = n_sf;
    g.n_band = nb;
    g.g[0][0][0] = g0;
    let mut rf = g0;
    for ch in 0..n_ch as usize {
        for band in 0..nb as usize {
            for sf in 0..n_sf as usize {
                if sf != 0 || band != 0 || ch != 0 {
                    g.g[ch][sf][band] = rf.wrapping_add(hcb.decode(b)?).wrapping_sub(DRC_CB_OFF);
                }
                rf = g.g[ch][sf][band];
            }
            rf = g.g[ch][0][band];
        }
        rf = g.g[ch][0][0];
    }
    Ok(())
}

/// drc_frame (4.2.14.5): false = b_drc_present 0, true = parsed into m.
pub(super) fn drc_frame(
    b: &mut Bits,
    hcb: &Huff,
    iframe: bool,
    state: &mut DrcConfig,
    ch_mode: i32,
    fl: i32,
    m: &mut Meta,
) -> R<bool> {
    if !b.flag()? {
        return Ok(false);
    }
    if iframe {
        *state = drc_config(b)?;
    }
    if !state.valid {
        return Err(e::ELEMENT_PARSE);
    }
    m.cfg = *state;
    m.reset = -1;
    for g in m.gains.iter_mut() {
        g.present = false;
    }
    let mut curve = false;
    for i in 0..state.n_modes as usize {
        let md = state.m[i];
        if md.curve_flag == 0 {
            let mut size = b.u(6)? as u64;
            if b.flag()? {
                size += b.vb(2)? << 6;
            }
            let start = b.p;
            let ver = b.u(2)?;
            if ver <= 1 {
                let n_ch = if ch_mode == 0 || ch_mode == 1 { 1 } else { 3 };
                drc_gains(
                    b,
                    hcb,
                    md.gains_config,
                    n_ch,
                    drc_subframes(fl),
                    &mut m.gains[md.id as usize],
                )?;
            }
            if ver >= 1 {
                b.p = start.wrapping_add(size as usize);
            }
        } else {
            curve = true;
        }
    }
    if curve {
        m.reset = b.bit()? as i32;
        b.u(2)?;
    }
    Ok(true)
}

/// The presentation substream's metadata: -> None when nothing parsed (Meta.valid tells whether dialnorm parsed).
/// state: the DRC configuration, updated on an I-frame. pm: pres_ch_mode, pres_ch_mode_core,
/// b_pres_4_back_channels_present, pres_top_channel_pairs, b_pres_has_lfe.
#[allow(clippy::too_many_arguments)]
pub fn pres_metadata(
    sub: &[u8],
    b_alternative: bool,
    b_pres_ndot: bool,
    n_substreams: i64,
    state: &mut DrcConfig,
    hcb: &Huff,
    ch_mode: i32,
    fl: i32,
    n_groups: i64,
    pm: Option<&[i32; 5]>,
) -> Option<Meta> {
    let mut b = Bits::new(sub, e::ELEMENT_PARSE);
    let mut m = Meta::default();
    let mut stage = 0;
    let mut size: u64 = 0;
    let mut start: usize = 0;
    let r = (|| -> R<()> {
        if b_alternative {
            if b.flag()? {
                let n = if b.flag()? { b.u(5)? } else { 32 };
                for _ in 0..n {
                    b.u(8)?;
                }
            }
            let mut nt = b.u(2)? as i64 + 1;
            if nt == 4 {
                nt += b.vb(2)? as i64;
            }
            for _ in 0..nt {
                b.u(3)?;
                b.u(4)?;
                if b.flag()? {
                    b.u(4)?;
                }
                if b.flag()? {
                    b.u(6)?;
                }
                if b.flag()? {
                    b.u(5)?;
                }
                for _ in 0..n_substreams {
                    if b.flag()? && b.flag()? {
                        b.vb(2)?;
                    }
                }
            }
        }
        if b.flag()? {
            let mut n = b.u(4)? as u64 + 1;
            if n == 16 {
                n += b.vb(2)?;
            }
            b.align();
            b.p = b.p.wrapping_add((8 * n) as usize);
        }
        m.dialnorm = -(b.u(7)? as f64) / 4.0;
        m.valid = true;
        if b.flag()? {
            further_loudness_info_v(&mut b, &mut m, false)?;
        }
        size = b.u(5)? as u64;
        if b.flag()? {
            size += b.vb(3)? << 5;
        }
        start = b.p;
        stage = 1;
        m.has_drc = drc_frame(&mut b, hcb, b_pres_ndot, state, ch_mode, fl, &mut m)?;
        stage = 2;
        b.p = start.wrapping_add(size as usize);
        mix_metadata(&mut b, n_groups, pm, &mut m)?;
        Ok(())
    })();
    if r.is_err() {
        if stage == 0 {
            return None;
        }
        if stage == 1 {
            m.has_drc = false;
            b.p = start.wrapping_add(size as usize);
            let _ = mix_metadata(&mut b, n_groups, pm, &mut m);
        }
    }
    Some(m)
}

pub(super) fn curve_points(
    m: &DrcMode,
    profile: i32,
    tc: &mut [f64; 6],
    has_th: &mut bool,
) -> Option<Curve> {
    let mut p = Curve {
        l0l: 0.0,
        l0h: 0.0,
        gmb: 0.0,
        lmb: 0.0,
        gsb: 0.0,
        lsb: 0.0,
        gmc: 0.0,
        lmc: 0.0,
        gsc: 0.0,
        lsc: 0.0,
        has_gsb: false,
        has_gsc: false,
    };
    if m.default_profile != 0 {
        if !(1..=5).contains(&profile) {
            return None;
        }
        let pr = &PROFILE[profile as usize];
        p.l0l = pr.v[0];
        p.l0h = pr.v[1];
        p.gmb = pr.v[2];
        p.lmb = pr.v[3];
        p.gmc = pr.v[4];
        p.lmc = pr.v[5];
        p.has_gsb = false;
        p.lsb = p.l0l;
        p.has_gsc = pr.has_sc;
        p.gsc = pr.v[7];
        p.lsc = if p.has_gsc { pr.v[6] } else { p.l0h };
        *tc = pr.tc;
        *has_th = true;
        return Some(p);
    }
    if m.has_curve == 0 {
        return None;
    }
    p.l0l = (0 - m.nb_low) as f64;
    p.l0h = (0 + m.nb_high) as f64;
    p.gmb = m.g_max_boost as f64;
    if m.n_boost != 0 {
        p.has_gsb = true;
        p.gsb = (1 + m.g_sec_boost) as f64;
        p.lsb = p.l0l - (1 + m.l_sec_boost) as f64;
    } else {
        p.lsb = p.l0l;
    }
    p.lmb = if p.gmb > 0.0 {
        p.lsb - (1 + m.l_max_boost) as f64
    } else {
        p.l0l
    };
    p.gmc = (0 - m.g_max_cut) as f64;
    if m.n_cut != 0 {
        p.has_gsc = true;
        p.gsc = (0 - (1 + m.g_sec_cut)) as f64;
        p.lsc = p.l0h + (1 + m.l_sec_cut) as f64;
    } else {
        p.lsc = p.l0h;
    }
    p.lmc = if p.gmc < 0.0 {
        p.lsc + (1 + m.l_max_cut) as f64
    } else {
        p.l0h
    };
    if m.tc_default != 0 {
        tc[0] = 100.0;
        tc[1] = 3000.0;
        tc[2] = 10.0;
        tc[3] = 1000.0;
        *has_th = false;
    } else {
        tc[0] = (m.tc[0] * 5) as f64;
        tc[1] = (m.tc[1] * 40) as f64;
        tc[2] = (m.tc[2] * 5) as f64;
        tc[3] = (m.tc[3] * 20) as f64;
        *has_th = m.adaptive != 0;
        tc[4] = m.th[0] as f64;
        tc[5] = m.th[1] as f64;
    }
    Some(p)
}

/// The DRC curve's gain (dB) at level x; pv: l0l l0h gmb lmb gsb lsb gmc lmc gsc lsc.
pub fn curve_gain(x: f64, pv: &[f64; 10]) -> f64 {
    let [l0l, l0h, gmb, lmb, gsb, lsb, gmc, lmc, gsc, lsc] = *pv;
    if x < lmb {
        return gmb;
    }
    if x <= lsb {
        let d = lsb - lmb;
        return if d != 0.0 {
            gsb + (gmb - gsb) * ((lsb - x) / d)
        } else {
            gsb
        };
    }
    if x <= l0l {
        let d = l0l - lsb;
        return if d != 0.0 { gsb * ((l0l - x) / d) } else { 0.0 };
    }
    if x <= l0h {
        return 0.0;
    }
    if x <= lsc {
        let d = lsc - l0h;
        return if d != 0.0 { gsc * ((x - l0h) / d) } else { 0.0 };
    }
    if x <= lmc {
        let d = lmc - lsc;
        return if d != 0.0 {
            gsc + (gmc - gsc) * ((x - lsc) / d)
        } else {
            gsc
        };
    }
    gmc
}

pub(super) fn select_mode(c: &DrcConfig, t: f64) -> Option<&DrcMode> {
    let mut best: Option<&DrcMode> = None;
    for m in c.m.iter().take(c.n_modes.max(0) as usize) {
        let lo = if m.lo < m.hi { m.lo } else { m.hi };
        let hi = if m.lo < m.hi { m.hi } else { m.lo };
        if lo < t && t < hi && best.is_none_or(|b| m.id > b.id) {
            best = Some(m);
        }
    }
    best
}
