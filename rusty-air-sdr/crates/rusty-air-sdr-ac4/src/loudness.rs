// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! Loudness normalisation and DRC (TS 103 190-1 5.7.9, 4.3.13): the presentation substream's dialnorm and
//! drc_frame (TS 103 190-2 6.2.2.3), the mixing and custom downmix metadata, and the output stage. Port of
//! libac4dec `loudness.c`.

use crate::MAX_FRAME;
use crate::bits::{Bits, Huff, R, e};
use crate::render::{
    CDMX_NG, Cdmx, G_B, G_F1, G_F2, G_T1, G_T2A, G_T2B, G_T2C, G_T2D, G_T2E, G_T2F,
};

const DRC_CB_OFF: i32 = 127;
pub const DRC_AUTO: i32 = -1;
pub const DRC_OFF: i32 = -2;
pub const LEV_CH: usize = 16;
pub const MAX_SG: usize = 8;

pub const LC_LORO: usize = 0;
pub const LC_LTRT: usize = 1;
pub const LC_5X: usize = 2;
pub const LC_5X2: usize = 3;
pub const LC_7X: usize = 4;
pub const LC_7X4: usize = 5;
pub const LC_7X2: usize = 6;
pub const LC_5X4: usize = 7;
pub const LC_C5X2: usize = 8;
pub const LC_C5X: usize = 9;
pub const LC_CLORO: usize = 10;
pub const LC_CLTRT: usize = 11;
pub const LC_9X4: usize = 12;
pub const LC_N: usize = 13;

/// IMDCT_K * 2^14.5: the decoder's full scale.
pub fn full_scale() -> f64 {
    (2.0f64 * 1536.0).sqrt() * 2f64.powf(14.5)
}

const MODE_RANGE: [[f64; 2]; 4] = [[-31.0, -27.0], [-26.0, -17.0], [-16.0, 0.0], [-16.0, 0.0]];

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct DrcMode {
    pub id: i32,
    pub lo: f64,
    pub hi: f64,
    pub curve_flag: i32,
    pub default_profile: i32,
    pub gains_config: i32,
    pub has_curve: i32,
    pub nb_low: i32,
    pub nb_high: i32,
    pub g_max_boost: i32,
    pub l_max_boost: i32,
    pub n_boost: i32,
    pub g_sec_boost: i32,
    pub l_sec_boost: i32,
    pub g_max_cut: i32,
    pub l_max_cut: i32,
    pub n_cut: i32,
    pub g_sec_cut: i32,
    pub l_sec_cut: i32,
    pub tc_default: i32,
    pub tc: [i32; 4],
    pub adaptive: i32,
    pub th: [i32; 2],
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct DrcConfig {
    pub valid: bool,
    pub n_modes: i32,
    pub eac3_profile: i32,
    pub m: [DrcMode; 8],
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct DrcGains {
    pub present: bool,
    pub n_ch: i32,
    pub n_sf: i32,
    pub n_band: i32,
    pub g: [[[i32; 4]; 8]; 3],
}

/// One frame's loudness metadata (ac4_meta).
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Meta {
    pub valid: bool,
    pub dialnorm: f64,
    pub has_truepk: bool,
    pub truepk: f64,
    pub sg_state: i32,
    pub n_sg: i32,
    pub sg: [f64; MAX_SG],
    pub has_assoc: bool,
    pub has_sc: [bool; 4],
    pub sc: [f64; 4],
    pub cdmx: Cdmx,
    pub has_lc: bool,
    pub lc_has: [bool; LC_N],
    pub lc: [f64; LC_N],
    pub has_drc: bool,
    pub cfg: DrcConfig,
    pub reset: i32,
    pub gains: [DrcGains; 8],
}

fn further_loudness_info_v(b: &mut Bits, m: &mut Meta, v0: bool) -> R<()> {
    let v = b.u(2)?;
    if v == 3 {
        b.u(4)?;
    }
    let t = b.u(4)?;
    if t != 0 {
        if b.flag()? {
            b.u(3)?;
        }
        b.bit()?;
    }
    if b.flag()? {
        b.u(11)?;
    }
    if b.flag()? {
        b.u(11)?;
        b.u(3)?;
    }
    for i in 0..4 {
        if b.flag()? {
            let x = b.u(11)?;
            if i == 2 {
                m.has_truepk = true;
                m.truepk = (x as f64 - 1024.0) / 10.0;
            }
        }
    }
    if b.flag()? {
        let mut n = 0;
        while b.bit()? == 0 {
            n += 1;
            if n > 32 {
                return Err(e::ELEMENT_PARSE);
            }
        }
        b.bit()?;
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
    if v0 {
        if b.flag()? {
            let mut ex = b.u(5)? as u64;
            if ex == 31 {
                ex += b.vb(4)?;
            }
            let rest: i64 = if b.flag()? {
                b.u(8)?;
                ex as i64 - 9
            } else {
                ex as i64 - 1
            };
            if rest > 0 {
                if b.p as u64 + rest as u64 > b.nbits as u64 {
                    return Err(b.eof_code);
                }
                b.p += rest as usize;
            }
        }
        return Ok(());
    }
    if b.flag()? {
        b.u(8)?;
    }
    if b.flag()? {
        let mut ex = b.u(5)? as u64;
        if ex == 31 {
            ex += b.vb(4)?;
        }
        if (b.p as u64).saturating_add(ex) > b.nbits as u64 {
            return Err(b.eof_code);
        }
        b.p += ex as usize;
    }
    Ok(())
}

const GAIN_F1: [f64; 8] = [3.0, 1.5, 0.0, -1.5, -3.0, -4.5, -6.0, f64::NEG_INFINITY];
const GAIN_CODE: [f64; 8] = [0.0, -1.5, -3.0, -4.5, -6.0, -9.0, -12.0, f64::NEG_INFINITY];

fn cdmx_set(c: &mut Cdmx, occ: usize, k: usize, v: f64) {
    c.g[occ][k] = v;
    c.has_g[occ][k] = true;
}

fn gc(b: &mut Bits) -> R<f64> {
    Ok(GAIN_CODE[b.u(3)? as usize])
}

fn cdmx_t4(b: &mut Bits, c: &mut Cdmx, occ: usize, back: bool) -> R<()> {
    for h in 0..2 {
        let a = if h == 1 { G_T2D } else { G_T2A };
        let s = if h == 1 { G_T2E } else { G_T2B };
        let cc = if h == 1 { G_T2F } else { G_T2C };
        if b.flag()? {
            let v = gc(b)?;
            cdmx_set(c, occ, a, v);
            cdmx_set(c, occ, s, GAIN_CODE[7]);
        } else if back {
            if b.flag()? {
                let v = gc(b)?;
                cdmx_set(c, occ, s, v);
            } else {
                let v = gc(b)?;
                cdmx_set(c, occ, cc, v);
                cdmx_set(c, occ, s, GAIN_CODE[7]);
            }
        } else {
            let v = gc(b)?;
            cdmx_set(c, occ, s, v);
        }
    }
    Ok(())
}

fn cdmx_t2(b: &mut Bits, c: &mut Cdmx, occ: usize, back: bool) -> R<()> {
    if b.flag()? {
        let v = gc(b)?;
        cdmx_set(c, occ, G_T2A, v);
        cdmx_set(c, occ, G_T2B, GAIN_CODE[7]);
    } else if back {
        if b.flag()? {
            let v = gc(b)?;
            cdmx_set(c, occ, G_T2B, v);
        } else {
            let v = gc(b)?;
            cdmx_set(c, occ, G_T2C, v);
            cdmx_set(c, occ, G_T2B, GAIN_CODE[7]);
        }
    } else {
        let v = gc(b)?;
        cdmx_set(c, occ, G_T2B, v);
    }
    Ok(())
}

fn cdmx_params(b: &mut Bits, c: &mut Cdmx, bs: i32, occ: usize) -> R<()> {
    if bs == 0 || bs == 3 {
        if b.flag()? {
            let v = GAIN_F1[b.u(3)? as usize];
            cdmx_set(c, occ, G_F1, v);
        } else {
            let v = gc(b)?;
            cdmx_set(c, occ, G_F2, v);
        }
    }
    if bs < 2 {
        if occ == 0 {
            cdmx_t4(b, c, occ, false)?;
        } else if occ == 1 || occ == 4 {
            let v = gc(b)?;
            cdmx_set(c, occ, G_T1, v);
        } else if occ == 3 {
            cdmx_t4(b, c, occ, true)?;
        }
        if occ <= 2 {
            let v = gc(b)?;
            cdmx_set(c, occ, G_B, v);
        }
    }
    if bs == 2 {
        if occ == 0 {
            cdmx_t4(b, c, occ, false)?;
        } else if occ == 1 {
            let v = gc(b)?;
            cdmx_set(c, occ, G_T1, v);
        }
    }
    if (3..=4).contains(&bs) {
        if occ == 0 {
            cdmx_t2(b, c, occ, false)?;
        } else if occ == 3 {
            cdmx_t2(b, c, occ, true)?;
        }
        if occ <= 2 {
            let v = gc(b)?;
            cdmx_set(c, occ, G_B, v);
        }
    }
    if bs == 5 && occ == 0 {
        cdmx_t2(b, c, occ, false)?;
    }
    Ok(())
}

fn custom_dmx_data(b: &mut Bits, pm: &[i32; 5]) -> R<Cdmx> {
    let mut c = Cdmx {
        lfe_mixgain: -1,
        ..Default::default()
    };
    let cm = pm[0];
    let back = pm[2] != 0;
    let pairs = pm[3];
    let mut bs = -1;
    if (11..=14).contains(&cm) {
        if pairs == 2 {
            if cm >= 13 && back {
                bs = 0;
            }
            if cm <= 12 {
                bs = if back { 1 } else { 2 };
            }
        }
        if pairs == 1 {
            if cm >= 13 && back {
                bs = 3;
            }
            if cm <= 12 {
                bs = if back { 4 } else { 5 };
            }
        }
    }
    c.bs_ch_config = bs;
    if bs >= 0 && b.flag()? {
        let n = b.u(2)? + 1;
        for _ in 0..n {
            let occ = b.u(if bs == 2 || bs == 5 { 1 } else { 3 })? as usize;
            c.g[occ] = [0.0; CDMX_NG];
            c.has_g[occ] = [false; CDMX_NG];
            c.has_cfg[occ] = true;
            cdmx_params(b, &mut c, bs, occ)?;
        }
    }
    if (cm >= 3 || pm[1] >= 3) && b.flag()? {
        c.has_stereo = true;
        c.loro_c = GAIN_F1[b.u(3)? as usize];
        c.loro_s = GAIN_F1[b.u(3)? as usize];
        if b.flag()? {
            c.has_ltrt = true;
            c.ltrt_c = GAIN_F1[b.u(3)? as usize];
            c.ltrt_s = GAIN_F1[b.u(3)? as usize];
        }
        if pm[4] != 0 && b.flag()? {
            c.lfe_mixgain = b.u(5)? as i32;
        }
        c.pref = b.u(2)? as i32;
    }
    c.present = true;
    Ok(c)
}

fn lc_val(b: &mut Bits, has: &mut [bool; LC_N], v: &mut [f64; LC_N], k: usize) -> R<()> {
    let x = b.u(5)?;
    has[k] = true;
    v[k] = if x == 31 {
        0.0
    } else {
        (15.0 - x as f64) / 2.0
    };
    Ok(())
}

fn loud_corr(b: &mut Bits, cm: i32, core: i32, m: &mut Meta) -> R<()> {
    let mut has = [false; LC_N];
    let mut v = [0.0f64; LC_N];
    let mut imm = false;
    if cm > 4 {
        imm = b.flag()?;
    }
    if cm > 1 {
        if b.flag()? {
            lc_val(b, &mut has, &mut v, LC_LORO)?;
        }
        if b.flag()? {
            lc_val(b, &mut has, &mut v, LC_LTRT)?;
        }
    }
    if cm > 4 {
        if b.flag()? {
            lc_val(b, &mut has, &mut v, LC_5X)?;
        }
        if imm {
            if b.flag()? {
                lc_val(b, &mut has, &mut v, LC_5X2)?;
            }
            if b.flag()? {
                lc_val(b, &mut has, &mut v, LC_7X)?;
            }
        }
    }
    if cm > 10 && imm {
        if b.flag()? {
            lc_val(b, &mut has, &mut v, LC_7X4)?;
        }
        if b.flag()? {
            lc_val(b, &mut has, &mut v, LC_7X2)?;
        }
        if b.flag()? {
            lc_val(b, &mut has, &mut v, LC_5X4)?;
        }
    }
    if core >= 5 && b.flag()? {
        lc_val(b, &mut has, &mut v, LC_C5X2)?;
    }
    if core >= 3 {
        if b.flag()? {
            lc_val(b, &mut has, &mut v, LC_C5X)?;
        }
        if b.flag()? {
            lc_val(b, &mut has, &mut v, LC_CLORO)?;
            lc_val(b, &mut has, &mut v, LC_CLTRT)?;
        }
    }
    m.has_lc = true;
    m.lc_has = has;
    m.lc = v;
    Ok(())
}

fn mix_metadata(b: &mut Bits, n_groups: i64, pm: Option<&[i32; 5]>, m: &mut Meta) -> R<()> {
    if n_groups > 1 && b.flag()? {
        if b.flag()? {
            m.sg_state = 1;
        } else {
            let mut g = [0.0f64; MAX_SG];
            for i in 0..n_groups {
                let v = b.u(6)?;
                if (i as usize) < MAX_SG {
                    g[i as usize] = if v == 63 {
                        f64::NEG_INFINITY
                    } else {
                        -0.25 * v as f64
                    };
                }
            }
            m.n_sg = if n_groups < MAX_SG as i64 {
                n_groups as i32
            } else {
                MAX_SG as i32
            };
            let n = m.n_sg as usize;
            m.sg[..n].copy_from_slice(&g[..n]);
            m.sg_state = 2;
        }
    }
    if b.flag()? {
        let mut v = [0.0f64; 4];
        let mut has = [false; 4];
        for k in 0..4 {
            has[k] = b.flag()?;
            if has[k] {
                let x = b.u(8)?;
                v[k] = if k < 3 {
                    if x == 0xFF {
                        f64::NEG_INFINITY
                    } else {
                        -0.3 * x as f64
                    }
                } else if x < 0xF0 {
                    1.5 * x as f64
                } else {
                    0.0
                };
            }
        }
        m.sc = v;
        m.has_sc = has;
        m.has_assoc = true;
    }
    if let Some(pm) = pm {
        let c = custom_dmx_data(b, pm)?;
        m.cdmx = c;
        loud_corr(b, pm[0], pm[1], m)?;
    }
    Ok(())
}

/// metadata.v0_loudness: dialnorm and truepk at the start of a sus_ver 0 basic_metadata at bit `bit`.
pub fn v0_metadata(sub: &[u8], bit: usize) -> Option<Meta> {
    let mut b = Bits::new(sub, e::ELEMENT_PARSE);
    if bit > b.nbits {
        return None;
    }
    b.p = bit;
    let r = (|| -> R<Meta> {
        let mut m = Meta {
            dialnorm: -(b.u(7)? as f64) / 4.0,
            ..Default::default()
        };
        if b.flag()? && b.flag()? {
            if b.u(2)? == 3 {
                b.u(4)?;
            }
            if b.u(4)? != 0 {
                if b.flag()? {
                    b.u(3)?;
                }
                b.bit()?;
            }
            if b.flag()? {
                b.u(11)?;
            }
            if b.flag()? {
                b.u(11)?;
                b.u(3)?;
            }
            for _ in 0..2 {
                if b.flag()? {
                    b.u(11)?;
                }
            }
            if b.flag()? {
                m.has_truepk = true;
                m.truepk = (b.u(11)? as f64 - 1024.0) / 10.0;
            }
        }
        m.valid = true;
        Ok(m)
    })();
    r.ok()
}

fn compression_curve(b: &mut Bits, m: &mut DrcMode) -> R<()> {
    m.nb_low = b.u(4)? as i32;
    m.nb_high = b.u(4)? as i32;
    m.g_max_boost = b.u(4)? as i32;
    m.n_boost = 0;
    if m.g_max_boost > 0 {
        m.l_max_boost = b.u(5)? as i32;
        m.n_boost = b.bit()? as i32;
        if m.n_boost != 0 {
            m.g_sec_boost = b.u(4)? as i32;
            m.l_sec_boost = b.u(5)? as i32;
        }
    }
    m.g_max_cut = b.u(5)? as i32;
    m.n_cut = 0;
    if m.g_max_cut > 0 {
        m.l_max_cut = b.u(6)? as i32;
        m.n_cut = b.bit()? as i32;
        if m.n_cut != 0 {
            m.g_sec_cut = b.u(5)? as i32;
            m.l_sec_cut = b.u(5)? as i32;
        }
    }
    m.tc_default = b.bit()? as i32;
    m.adaptive = 0;
    if m.tc_default == 0 {
        for i in 0..4 {
            m.tc[i] = b.u(8)? as i32;
        }
        m.adaptive = b.bit()? as i32;
        if m.adaptive != 0 {
            m.th[0] = b.u(5)? as i32;
            m.th[1] = b.u(5)? as i32;
        }
    }
    Ok(())
}

fn drc_config(b: &mut Bits) -> R<DrcConfig> {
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

fn drc_subframes(fl: i32) -> i32 {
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

fn drc_gains(b: &mut Bits, hcb: &Huff, cfg: i32, n_ch: i32, n_sf: i32, g: &mut DrcGains) -> R<()> {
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
fn drc_frame(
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

struct Curve {
    l0l: f64,
    l0h: f64,
    gmb: f64,
    lmb: f64,
    gsb: f64,
    lsb: f64,
    gmc: f64,
    lmc: f64,
    gsc: f64,
    lsc: f64,
    has_gsb: bool,
    has_gsc: bool,
}

struct Profile {
    v: [f64; 8],
    has_sc: bool,
    tc: [f64; 6],
}

const PROFILE: [Profile; 6] = [
    Profile {
        v: [0.0; 8],
        has_sc: false,
        tc: [0.0; 6],
    },
    Profile {
        v: [0.0, 5.0, 6.0, -12.0, -24.0, 35.0, 15.0, -5.0],
        has_sc: true,
        tc: [100.0, 3000.0, 10.0, 1000.0, 15.0, 20.0],
    },
    Profile {
        v: [-10.0, 10.0, 6.0, -22.0, -24.0, 40.0, 20.0, -5.0],
        has_sc: true,
        tc: [100.0, 3000.0, 10.0, 1000.0, 15.0, 20.0],
    },
    Profile {
        v: [0.0, 5.0, 12.0, -24.0, -24.0, 35.0, 15.0, -5.0],
        has_sc: true,
        tc: [100.0, 10000.0, 10.0, 1000.0, 15.0, 20.0],
    },
    Profile {
        v: [-10.0, 10.0, 12.0, -34.0, -15.0, 40.0, 0.0, 0.0],
        has_sc: false,
        tc: [100.0, 3000.0, 10.0, 1000.0, 15.0, 20.0],
    },
    Profile {
        v: [0.0, 5.0, 15.0, -19.0, -24.0, 35.0, 15.0, -5.0],
        has_sc: true,
        tc: [100.0, 1000.0, 10.0, 200.0, 10.0, 10.0],
    },
];

fn curve_points(m: &DrcMode, profile: i32, tc: &mut [f64; 6], has_th: &mut bool) -> Option<Curve> {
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

fn select_mode(c: &DrcConfig, t: f64) -> Option<&DrcMode> {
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

const SLOT: usize = 64;
const KB1: [f64; 3] = [1.53512485958697, -2.69169618940638, 1.19839281085285];
const KA1: [f64; 3] = [1.0, -1.69065929318241, 0.73248077421585];
const KB2: [f64; 3] = [1.0, -2.0, 1.0];
const KA2: [f64; 3] = [1.0, -1.99004745483398, 0.99007225036621];

/// The output stage: loudness normalisation and DRC.
pub struct Leveler {
    pub n_ch: usize,
    pub drc: i32,
    pub mode_id: i32,
    pub target: f64,
    pub rate: f64,
    w: [f64; LEV_CH],
    grp: [usize; LEV_CH],
    z1: [[f64; LEV_CH]; 2],
    z2: [[f64; LEV_CH]; 2],
    lin: f64,
    has_lin: bool,
    dfr: Box<Meta>,
    has_dfr: bool,
    g_s: f64,
    l_s: f64,
    has_s: bool,
    kw: Vec<Vec<f64>>,
}

impl Leveler {
    pub fn new(
        n_ch: usize,
        slot: &[i32],
        backs: bool,
        target: f64,
        drc: i32,
        rate: f64,
    ) -> Leveler {
        const W: [f64; 12] = [
            1.0, 1.0, 1.0, 0.0, 1.41, 1.41, 1.0, 1.0, 1.41, 1.41, 1.0, 1.0,
        ];
        const GRP: [usize; 12] = [0, 0, 1, 0, 2, 2, 2, 2, 2, 2, 2, 2];
        let mut lv = Leveler {
            n_ch,
            drc,
            mode_id: -1,
            target,
            rate,
            w: [0.0; LEV_CH],
            grp: [0; LEV_CH],
            z1: [[0.0; LEV_CH]; 2],
            z2: [[0.0; LEV_CH]; 2],
            lin: 0.0,
            has_lin: false,
            dfr: Box::default(),
            has_dfr: false,
            g_s: 0.0,
            l_s: 0.0,
            has_s: false,
            kw: vec![vec![0.0; MAX_FRAME]; LEV_CH],
        };
        for k in 0..n_ch {
            let mut sl = slot[k];
            if !(0..12).contains(&sl) {
                sl = 6;
            }
            let sl = sl as usize;
            lv.w[k] = if backs && (sl == 6 || sl == 7) {
                1.41
            } else {
                W[sl]
            };
            lv.grp[k] = GRP[sl];
        }
        lv
    }

    fn transmitted(&self, g: &DrcGains, n_slot: usize, out: &mut [[f64; LEV_CH]]) {
        for s in 0..n_slot {
            let mut sf = (s as i32 * g.n_sf / n_slot as i32) as i32;
            if sf > g.n_sf - 1 {
                sf = g.n_sf - 1;
            }
            for k in 0..self.n_ch {
                let mut gi = if g.n_ch == 1 { 0 } else { self.grp[k] as i32 };
                let mut db = 0.0;
                if gi > g.n_ch - 1 {
                    gi = g.n_ch - 1;
                }
                for j in 0..g.n_band.max(0) as usize {
                    db += g.g[gi as usize][sf as usize][j] as f64;
                }
                db /= g.n_band as f64;
                out[s][k] = 2f64.powf(db / 6.0);
            }
        }
    }

    /// One output frame, planar, decoder units in, units of full scale out; md None (concealed) keeps the last.
    pub fn frame(&mut self, md: Option<&Meta>, pcm: &mut [&mut [f64]], n: usize) {
        let fs = full_scale();
        let mut gains = [[0.0f64; LEV_CH]; MAX_FRAME / SLOT + 1];
        let n_slot = n.div_ceil(SLOT);
        let mut fresh = false;
        for k in 0..self.n_ch {
            for i in 0..n {
                pcm[k][i] /= fs;
            }
        }
        if let Some(md) = md {
            if md.valid {
                self.lin = md.dialnorm;
                self.has_lin = true;
            }
        }
        let lin = if self.has_lin { self.lin } else { self.target };
        let norm = 2f64.powf((self.target - lin) / 6.0);
        if let Some(md) = md {
            if md.valid && md.has_drc {
                *self.dfr = *md;
                self.has_dfr = true;
                fresh = true;
            }
        }
        for s in 0..n_slot {
            for k in 0..self.n_ch {
                gains[s][k] = 1.0;
            }
        }
        if self.drc != DRC_OFF {
            for k in 0..self.n_ch {
                let mut z0 = self.z1[0][k];
                let mut z1 = self.z1[1][k];
                let mut y0 = self.z2[0][k];
                let mut y1 = self.z2[1][k];
                for i in 0..n {
                    let x = pcm[k][i];
                    let v = KB1[0] * x + z0;
                    z0 = KB1[1] * x + z1 - KA1[1] * v;
                    z1 = KB1[2] * x - KA1[2] * v;
                    let y = KB2[0] * v + y0;
                    y0 = KB2[1] * v + y1 - KA2[1] * y;
                    y1 = KB2[2] * v - KA2[2] * y;
                    self.kw[k][i] = y;
                }
                self.z1[0][k] = z0;
                self.z1[1][k] = z1;
                self.z2[0][k] = y0;
                self.z2[1][k] = y1;
            }
        }
        if self.drc != DRC_OFF && self.has_dfr {
            let cfg = self.dfr.cfg;
            let m = if self.drc == DRC_AUTO {
                select_mode(&cfg, self.target).copied()
            } else {
                cfg.m
                    .iter()
                    .take(cfg.n_modes.max(0) as usize)
                    .find(|m| m.id == self.drc)
                    .copied()
            };
            if let Some(m) = m {
                self.mode_id = m.id;
                if m.curve_flag == 0 {
                    let g = self.dfr.gains[m.id as usize];
                    if g.present {
                        self.transmitted(&g, n_slot, &mut gains);
                    }
                } else {
                    let mut tc = [0.0f64; 6];
                    let mut has_th = false;
                    if let Some(p) = curve_points(&m, cfg.eac3_profile, &mut tc, &mut has_th) {
                        let pv = [
                            p.l0l,
                            p.l0h,
                            p.gmb,
                            p.lmb,
                            if p.has_gsb { p.gsb } else { 0.0 },
                            p.lsb,
                            p.gmc,
                            p.lmc,
                            if p.has_gsc { p.gsc } else { 0.0 },
                            p.lsc,
                        ];
                        if fresh && self.dfr.reset > 0 {
                            self.has_s = false;
                        }
                        let t = SLOT as f64 * 1000.0 / self.rate;
                        for s in 0..n_slot {
                            let mut ms = 0.0;
                            let e = if (s + 1) * SLOT < n {
                                (s + 1) * SLOT
                            } else {
                                n
                            };
                            for k in 0..self.n_ch {
                                let mut acc = 0.0;
                                for i in s * SLOT..e {
                                    acc += self.kw[k][i] * self.kw[k][i];
                                }
                                ms += self.w[k] * (acc / (e - s * SLOT) as f64);
                            }
                            let lvl = ms;
                            let x = -0.691 + 10.0 * (lvl + 1e-30).log10() - lin;
                            let gl = 10f64.powf(curve_gain(x, &pv) / 20.0);
                            if !self.has_s {
                                self.g_s = gl;
                                self.l_s = lvl;
                                self.has_s = true;
                            } else {
                                let mut tau = if lvl > self.l_s { tc[0] } else { tc[1] };
                                if has_th && lvl > 0.0 && self.l_s > 0.0 {
                                    let r = 10.0 * (lvl / self.l_s).log10();
                                    if r > tc[4] {
                                        tau = tc[2];
                                    } else if -r > tc[5] {
                                        tau = tc[3];
                                    }
                                }
                                let al = if tau > 0.0 { 2f64.powf(-t / tau) } else { 0.0 };
                                self.g_s = al * self.g_s + (1.0 - al) * gl;
                                self.l_s = al * self.l_s + (1.0 - al) * lvl;
                            }
                            for k in 0..self.n_ch {
                                gains[s][k] = self.g_s;
                            }
                        }
                    }
                }
            }
        }
        for s in 0..n_slot {
            for k in 0..self.n_ch {
                let g = norm * gains[s][k];
                let mut i = s * SLOT;
                while i < (s + 1) * SLOT && i < n {
                    pcm[k][i] *= g;
                    i += 1;
                }
            }
        }
    }
}

fn scale_db_set(b: &mut Bits, v: &mut f64) -> R<bool> {
    if !b.flag()? {
        return Ok(false);
    }
    let x = b.u(8)?;
    *v = if x == 0xff {
        f64::NEG_INFINITY
    } else {
        -0.3 * x as f64
    };
    Ok(true)
}

fn v0_basic(b: &mut Bits, cm: i32, m: &mut Meta) -> R<()> {
    b.u(7)?;
    if !b.flag()? {
        return Ok(());
    }
    if b.flag()? {
        further_loudness_info_v(b, m, true)?;
    }
    if cm == 1 && b.flag()? {
        b.u(3)?;
        b.u(2)?;
    }
    if cm > 1 {
        if b.flag()? {
            b.u(6)?;
            if b.flag()? {
                b.u(5)?;
            }
            if b.flag()? {
                b.u(6)?;
            }
            if b.flag()? {
                b.u(5)?;
            }
            if matches!(cm, 4 | 6 | 8 | 10 | 12 | 14 | 15) && b.flag()? {
                b.u(5)?;
            }
            b.u(2)?;
        }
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
    Ok(())
}

fn two_lev(b: &mut Bits) -> R<()> {
    if b.flag()? {
        b.bit()?;
    }
    Ok(())
}

fn v0_extended(
    b: &mut Bits,
    cm: i32,
    assoc: bool,
    dialog: bool,
    m: &mut Meta,
    dmax: &mut i32,
) -> R<()> {
    if assoc {
        m.has_assoc = true;
        for i in 0..3 {
            let mut v = m.sc[i];
            m.has_sc[i] = scale_db_set(b, &mut v)?;
            m.sc[i] = v;
        }
        m.has_sc[3] = false;
        if cm == 0 {
            let x = b.u(8)?;
            m.has_sc[3] = true;
            m.sc[3] = if x < 0xf0 { 1.5 * x as f64 } else { 0.0 };
        }
    }
    if dialog {
        if b.flag()? {
            *dmax = b.u(2)? as i32;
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
            two_lev(b)?;
        }
        if (1..=15).contains(&cm) {
            two_lev(b)?;
            two_lev(b)?;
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

/// bitstream_version 0 / 1, phase E (metadata.v0_substream_metadata): the metadata() of an audio substream sub,
/// read with channel mode cm. -> None when not even dialnorm parses; else the meta and dialog_max_gain's code
/// (-1: not sent). What parses is kept.
#[allow(clippy::too_many_arguments)]
pub fn v0_sub_metadata(
    sub: &[u8],
    cm: i32,
    iframe: bool,
    assoc: bool,
    dialog: bool,
    drc: bool,
    state: &mut DrcConfig,
    hcb: &Huff,
    fl: i32,
) -> Option<(Meta, i32)> {
    let mut b = Bits::new(sub, e::ELEMENT_PARSE);
    let p0 = (|| -> R<Option<usize>> {
        let mut asz = b.u(15)? as u64;
        if b.flag()? {
            asz += b.vb(7)? << 15;
            b.align();
        }
        if asz > sub.len() as u64 {
            return Ok(None);
        }
        Ok(Some(b.p + 8 * asz as usize))
    })();
    let p0 = match p0 {
        Ok(Some(p)) => p,
        _ => return None,
    };
    let mut out = v0_metadata(sub, p0)?;
    let mut dmax = -1;
    let mut m = out;
    let _ = (|| -> R<()> {
        b.p = p0;
        v0_basic(&mut b, cm, &mut m)?;
        let mut dm = -1;
        let mut e = m;
        e.has_assoc = false;
        v0_extended(&mut b, cm, assoc, dialog, &mut e, &mut dm)?;
        out.has_assoc = e.has_assoc;
        out.has_sc = e.has_sc;
        out.sc = e.sc;
        dmax = dm;
        b.u(7)?;
        if b.flag()? {
            b.vb(3)?;
        }
        if drc {
            let mut dm_ = Meta::default();
            if drc_frame(&mut b, hcb, iframe, state, cm, fl, &mut dm_)? {
                out.has_drc = true;
                out.cfg = dm_.cfg;
                out.reset = dm_.reset;
                out.gains = dm_.gains;
            }
        }
        Ok(())
    })();
    Some((out, dmax))
}
