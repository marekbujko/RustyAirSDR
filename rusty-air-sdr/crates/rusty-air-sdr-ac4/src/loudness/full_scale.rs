// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

/// IMDCT_K * 2^14.5: the decoder's full scale.
pub fn full_scale() -> f64 {
    (2.0f64 * 1536.0).sqrt() * 2f64.powf(14.5)
}

pub(super) fn further_loudness_info_v(b: &mut Bits, m: &mut Meta, v0: bool) -> R<()> {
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

pub(super) fn cdmx_set(c: &mut Cdmx, occ: usize, k: usize, v: f64) {
    c.g[occ][k] = v;
    c.has_g[occ][k] = true;
}

pub(super) fn gc(b: &mut Bits) -> R<f64> {
    Ok(GAIN_CODE[b.u(3)? as usize])
}

pub(super) fn cdmx_t4(b: &mut Bits, c: &mut Cdmx, occ: usize, back: bool) -> R<()> {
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

pub(super) fn cdmx_t2(b: &mut Bits, c: &mut Cdmx, occ: usize, back: bool) -> R<()> {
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

pub(super) fn cdmx_params(b: &mut Bits, c: &mut Cdmx, bs: i32, occ: usize) -> R<()> {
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

pub(super) fn custom_dmx_data(b: &mut Bits, pm: &[i32; 5]) -> R<Cdmx> {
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

pub(super) fn lc_val(b: &mut Bits, has: &mut [bool; LC_N], v: &mut [f64; LC_N], k: usize) -> R<()> {
    let x = b.u(5)?;
    has[k] = true;
    v[k] = if x == 31 {
        0.0
    } else {
        (15.0 - x as f64) / 2.0
    };
    Ok(())
}

pub(super) fn loud_corr(b: &mut Bits, cm: i32, core: i32, m: &mut Meta) -> R<()> {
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

pub(super) fn mix_metadata(
    b: &mut Bits,
    n_groups: i64,
    pm: Option<&[i32; 5]>,
    m: &mut Meta,
) -> R<()> {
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

pub(super) fn compression_curve(b: &mut Bits, m: &mut DrcMode) -> R<()> {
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
