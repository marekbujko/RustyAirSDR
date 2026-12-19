// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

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

    pub(super) fn transmitted(&self, g: &DrcGains, n_slot: usize, out: &mut [[f64; LEV_CH]]) {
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

pub(super) fn scale_db_set(b: &mut Bits, v: &mut f64) -> R<bool> {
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

pub(super) fn v0_basic(b: &mut Bits, cm: i32, m: &mut Meta) -> R<()> {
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

pub(super) fn two_lev(b: &mut Bits) -> R<()> {
    if b.flag()? {
        b.bit()?;
    }
    Ok(())
}

pub(super) fn v0_extended(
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
