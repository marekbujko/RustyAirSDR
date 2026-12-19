// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! ASF (MDCT core) bitstream parse: framing (asf_transform_info / asf_psy_info), section, spectral, scale factor
//! and noise fill data, stereo side information (all sap_modes), and the channel element walks (TS 103 190-1
//! 4.2.6 - 4.2.10, TS 103 190-2 6.2.4). Port of libac4dec `asf.c`.

use crate::bits::{Bits, Huff, R, e};
use crate::tables::{AC4T_SFB, Sfb};
use crate::{MAX_FRAME, MAX_SFB, MAX_WIN};

const MAX_QUANT: i32 = 8191;
const MAX_EXT_N: i32 = 8;
const SF_CENTRE: i32 = 60;
const SNF_CENTRE: i32 = 17;
pub const SF_NONE: i16 = -32768;

pub const NCH: usize = 8;
pub const MAX_ST: usize = 9;
pub const K_L: usize = 0;
pub const K_R: usize = 1;
pub const K_C: usize = 2;
pub const K_LFE: usize = 3;
pub const K_LS: usize = 4;
pub const K_RS: usize = 5;
pub const K_X1: usize = 6;
pub const K_X2: usize = 7;

pub const ACPL1_NONE: i32 = 0;
pub const ACPL1_5X: i32 = 1;
pub const ACPL1_PAIR: i32 = 2;
pub const ACPL1_ICE: i32 = 3;

fn transf_len_long(fl: i32, t: i32) -> i32 {
    const L2048: [i32; 4] = [128, 256, 512, 1024];
    const L1920: [i32; 4] = [120, 240, 480, 960];
    const L1536: [i32; 4] = [96, 192, 384, 768];
    let t = t as usize;
    if fl == 2048 {
        L2048[t]
    } else if fl == 1920 {
        L1920[t]
    } else {
        L1536[t]
    }
}

fn transf_len_short(fl: i32, t: i32) -> i32 {
    match fl {
        1024 => 128 << t,
        960 => 120 << t,
        768 => 96 << t,
        512 => {
            if t < 3 {
                128 << t
            } else {
                0
            }
        }
        384 => {
            if t < 3 {
                96 << t
            } else {
                0
            }
        }
        _ => 0,
    }
}

const N_GRP_BITS: [[i32; 4]; 4] = [[15, 10, 8, 7], [10, 7, 4, 3], [8, 4, 3, 1], [7, 3, 1, 1]];

fn n_grp_bits_short(fl: i32, t: i32) -> i32 {
    const A: [i32; 4] = [7, 3, 1, 0];
    const B: [i32; 3] = [3, 1, 0];
    if fl >= 768 {
        A[t as usize]
    } else {
        B[t as usize]
    }
}

const CB_MOD: [i32; 12] = [0, 3, 3, 3, 3, 9, 9, 8, 8, 13, 13, 17];
const CB_OFF: [i32; 12] = [0, 1, 1, 0, 0, 4, 4, 0, 0, 0, 0, 0];
const CB_DIM: [i32; 12] = [0, 4, 4, 4, 4, 2, 2, 2, 2, 2, 2, 2];

pub fn sfb_for(length: i32) -> Option<&'static Sfb> {
    AC4T_SFB.iter().find(|t| t.length == length)
}

fn n_msfb_bits(length: i32) -> u32 {
    if length >= 384 {
        6
    } else if length >= 192 {
        5
    } else {
        4
    }
}

fn n_side_bits(length: i32) -> u32 {
    if length >= 480 {
        5
    } else if length >= 240 || length == 384 {
        4
    } else {
        3
    }
}

fn n_msfbl_bits(fl: i32) -> u32 {
    if fl >= 1536 { 3 } else { 2 }
}

#[derive(Clone, Copy, Default)]
pub struct Framing {
    pub fl: i32,
    pub is_long: bool,
    pub tl: [i32; 2],
    pub lens: [i32; 2],
    pub different: bool,
    pub max_sfb: [i32; 2],
    pub n_max_sfb: i32,
    pub max_sfb_side: [i32; 2],
    pub n_max_sfb_side: i32,
    pub side: bool,
    pub num_windows: i32,
    pub num_groups: i32,
    pub w2g: [i32; MAX_WIN],
    pub nwin: [i32; MAX_WIN],
    pub glen: [i32; MAX_WIN],
    pub gmax: [i32; MAX_WIN],
    pub gbase: [i32; MAX_WIN],
    pub gtab: [Option<&'static Sfb>; MAX_WIN],
}

impl Framing {
    #[inline]
    pub fn tab(&self, g: usize) -> &'static Sfb {
        self.gtab[g].expect("sfb table")
    }
}

#[derive(Clone)]
pub struct Chan {
    pub lines: [i32; MAX_FRAME],
    pub n_lines: i32,
    pub sfs: [[i16; MAX_SFB]; MAX_WIN],
    pub has_snf: bool,
    pub snf: [[i16; MAX_SFB]; MAX_WIN],
}

impl Default for Chan {
    fn default() -> Self {
        Chan {
            lines: [0; MAX_FRAME],
            n_lines: 0,
            sfs: [[0; MAX_SFB]; MAX_WIN],
            has_snf: false,
            snf: [[0; MAX_SFB]; MAX_WIN],
        }
    }
}

#[derive(Clone, Copy)]
pub struct Stereo {
    pub sap_mode: i32,
    pub ms_used: [[u8; MAX_SFB]; MAX_WIN],
    pub coeff_all: bool,
    pub coeff_used: [[u8; MAX_SFB]; MAX_WIN],
    pub delta_code_time: i32,
    pub dpcm: [[i16; MAX_SFB]; MAX_WIN],
}

impl Default for Stereo {
    fn default() -> Self {
        Stereo {
            sap_mode: 0,
            ms_used: [[0; MAX_SFB]; MAX_WIN],
            coeff_all: false,
            coeff_used: [[0; MAX_SFB]; MAX_WIN],
            delta_code_time: 0,
            dpcm: [[0; MAX_SFB]; MAX_WIN],
        }
    }
}

/// The ASF books (1..11, scale factors, noise fill) and the stream's frame_len_base.
pub struct Books {
    pub cb: Vec<Huff>,
    pub sf: Huff,
    pub snf: Huff,
    pub fl: i32,
}

impl Books {
    pub fn new(fl: i32) -> Books {
        let b = &crate::tables::AC4T_BOOKS;
        Books {
            cb: (0..11).map(|i| Huff::build(&b[i]).expect("book")).collect(),
            sf: Huff::build(&b[11]).expect("book"),
            snf: Huff::build(&b[12]).expect("book"),
            fl,
        }
    }
    fn cb(&self, i: i32) -> &Huff {
        &self.cb[i as usize - 1]
    }
}

/// aspx_config(), Table 50.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct AspxCfg {
    pub quant_mode_env: i32,
    pub start_freq: i32,
    pub stop_freq: i32,
    pub master_freq_scale: i32,
    pub interpolation: i32,
    pub preflat: i32,
    pub limiter: i32,
    pub noise_sbg: i32,
    pub num_env_bits_fixfix: i32,
    pub freq_res_mode: i32,
}

/// acpl_config_2ch(), Table 60.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct AcplCfg {
    pub num_param_bands: i32,
    pub param_band: i32,
    pub quant_mode_0: i32,
    pub quant_mode_1: i32,
}

/// acpl_config_1ch(), Table 59.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Acpl1Cfg {
    pub num_param_bands: i32,
    pub param_band: i32,
    pub qmf_band: i32,
    pub quant_mode: i32,
}

#[derive(Clone, Copy, Default)]
pub struct Step {
    pub kind: i32,
    pub nk: i32,
    pub matsel: i32,
    pub st0: i32,
    pub key: [usize; 5],
}

#[derive(Clone, Copy, Default)]
pub struct Side {
    pub ka: usize,
    pub kb: usize,
    pub st: usize,
}

/// The parsed element (libac4dec `ac4_element`).
#[derive(Clone)]
pub struct Element {
    pub mode: i32,
    pub acpl3: bool,
    pub acpl1: i32,
    pub has_aspx_cfg: bool,
    pub has_acpl_cfg: bool,
    pub aspx_cfg: AspxCfg,
    pub acpl_cfg: AcplCfg,
    pub acpl1_cfg: Acpl1Cfg,
    pub n_blocks: i32,
    pub blk_grp: [i32; 4],
    pub blk_two: [i32; 4],
    pub n_acpl1: i32,
    pub comp_present: bool,
    pub comp_sync: bool,
    pub comp_n: i32,
    pub comp_on: [i32; 5],
    pub comp_avg: i32,
    pub r_silent: bool,
    pub comp_c: i32,
    pub comp_var: bool,
    pub tail: i32,
    pub audio_size: usize,
    pub audio_start: usize,
    pub bits_end: usize,
    pub fr: [Framing; NCH],
    pub ch: Vec<Chan>,
    pub has_ch: [bool; NCH],
    pub st: [Stereo; MAX_ST],
    pub n_st: usize,
    pub n_steps: usize,
    pub steps: [Step; 4],
    pub n_side: usize,
    pub side: [Side; 2],
    pub order: [usize; NCH],
    pub n_order: usize,
}

impl Default for Element {
    fn default() -> Self {
        Element {
            mode: 0,
            acpl3: false,
            acpl1: 0,
            has_aspx_cfg: false,
            has_acpl_cfg: false,
            aspx_cfg: AspxCfg::default(),
            acpl_cfg: AcplCfg::default(),
            acpl1_cfg: Acpl1Cfg::default(),
            n_blocks: 0,
            blk_grp: [0; 4],
            blk_two: [0; 4],
            n_acpl1: 0,
            comp_present: false,
            comp_sync: false,
            comp_n: 0,
            comp_on: [0; 5],
            comp_avg: 0,
            r_silent: false,
            comp_c: 0,
            comp_var: false,
            tail: 0,
            audio_size: 0,
            audio_start: 0,
            bits_end: 0,
            fr: [Framing::default(); NCH],
            ch: vec![Chan::default(); NCH],
            has_ch: [false; NCH],
            st: [Stereo::default(); MAX_ST],
            n_st: 0,
            n_steps: 0,
            steps: [Step::default(); 4],
            n_side: 0,
            side: [Side::default(); 2],
            order: [0; NCH],
            n_order: 0,
        }
    }
}

fn nw0_of(f: &Framing) -> i32 {
    1 << (3 - f.tl[0])
}

fn framing_derive(f: &mut Framing) {
    let mut base = 0;
    let nw0 = if f.different { nw0_of(f) } else { 0 };
    let use_side = f.side && f.n_max_sfb_side != 0;
    for g in 0..f.num_groups as usize {
        let (ms, nm) = if use_side {
            (f.max_sfb_side, f.n_max_sfb_side)
        } else {
            (f.max_sfb, f.n_max_sfb)
        };
        let half = if f.different && g as i32 >= f.w2g[nw0 as usize] {
            1
        } else {
            0
        };
        f.glen[g] = f.lens[half];
        f.gmax[g] = ms[if (half as i32) < nm {
            half
        } else {
            (nm - 1) as usize
        }];
        f.gtab[g] = sfb_for(f.glen[g]);
        f.gbase[g] = base;
        let t = f.tab(g);
        let m = f.gmax[g].min(t.num_sfb);
        base += t.off[m as usize] as i32 * f.nwin[g];
    }
}

fn n_sect_bits(f: &Framing, g: usize) -> u32 {
    let tlg;
    if f.fl >= 1536 {
        if f.is_long {
            return 5;
        }
        let half = if f.different && g as i32 >= f.w2g[nw0_of(f) as usize] {
            1
        } else {
            0
        };
        tlg = f.tl[half];
    } else {
        tlg = f.tl[0];
    }
    if tlg <= 2 { 3 } else { 5 }
}

pub fn framing_parse(b: &mut Bits, fl: i32) -> R<Framing> {
    framing_parse_ex(b, fl, false, false)
}

/// asf_transform_info + asf_psy_info (Tables 37, 38; Pseudocodes 2-5).
pub fn framing_parse_ex(
    b: &mut Bits,
    fl: i32,
    dual_maxsfb: bool,
    side_limited: bool,
) -> R<Framing> {
    let mut f = Framing {
        fl,
        ..Default::default()
    };
    let mut sfg = [0i32; MAX_WIN + 1];
    if fl >= 1536 {
        f.is_long = b.flag()?;
        if !f.is_long {
            f.tl[0] = b.ui(2)?;
            f.tl[1] = b.ui(2)?;
        }
        f.different = !f.is_long && f.tl[0] != f.tl[1];
        f.lens[0] = if f.is_long {
            fl
        } else {
            transf_len_long(fl, f.tl[0])
        };
        f.lens[1] = if f.is_long {
            fl
        } else {
            transf_len_long(fl, f.tl[1])
        };
    } else {
        f.tl[0] = b.ui(2)?;
        let l = transf_len_short(fl, f.tl[0]);
        f.lens = [l, l];
        if l == 0 {
            return Err(e::TRANSF_LEN);
        }
        f.is_long = l == fl;
        f.different = false;
    }
    let nh = if f.different { 2 } else { 1 };
    for i in 0..nh {
        let len = f.lens[i];
        if side_limited {
            f.max_sfb_side[i] = b.ui(n_side_bits(len))?;
            f.max_sfb[i] = f.max_sfb_side[i];
            f.n_max_sfb_side += 1;
        } else {
            f.max_sfb[i] = b.ui(n_msfb_bits(len))?;
            if dual_maxsfb {
                f.max_sfb_side[i] = b.ui(n_msfb_bits(len))?;
                f.n_max_sfb_side += 1;
            }
        }
        f.n_max_sfb += 1;
    }
    for i in 0..f.n_max_sfb as usize {
        if f.max_sfb[i] > sfb_for(f.lens[i]).expect("len").num_sfb {
            return Err(e::MAX_SFB);
        }
    }
    for i in 0..f.n_max_sfb_side as usize {
        if f.max_sfb_side[i] > sfb_for(f.lens[i]).expect("len").num_sfb {
            return Err(e::MAX_SFB);
        }
    }
    let n_grp = if fl >= 1536 {
        if f.is_long {
            0
        } else {
            N_GRP_BITS[f.tl[0] as usize][f.tl[1] as usize]
        }
    } else {
        n_grp_bits_short(fl, f.tl[0])
    } as usize;
    for v in sfg.iter_mut().take(n_grp) {
        *v = b.bit()? as i32;
    }
    f.num_windows = 1;
    f.num_groups = 1;
    f.w2g[0] = 0;
    if !f.is_long {
        f.num_windows = n_grp as i32 + 1;
        if f.different {
            let nw0 = nw0_of(&f) as usize;
            sfg[n_grp] = 0;
            let mut i = n_grp;
            while i > nw0 - 1 {
                sfg[i] = sfg[i - 1];
                i -= 1;
            }
            sfg[nw0 - 1] = 0;
            f.num_windows += 1;
        }
        for i in 0..f.num_windows as usize {
            f.w2g[i] = 0;
        }
        for i in 0..(f.num_windows - 1) as usize {
            if sfg[i] == 0 {
                f.num_groups += 1;
            }
            f.w2g[i + 1] = f.num_groups - 1;
        }
    }
    for i in 0..f.num_groups as usize {
        f.nwin[i] = 0;
    }
    for i in 0..f.num_windows as usize {
        f.nwin[f.w2g[i] as usize] += 1;
    }
    framing_derive(&mut f);
    Ok(f)
}

/// The same framing read for the side channel (its groups use max_sfb_side).
pub fn framing_side(src: &Framing) -> Framing {
    let mut f = *src;
    f.side = true;
    framing_derive(&mut f);
    f
}

fn framing_lfe(b: &mut Bits, fl: i32) -> R<Framing> {
    let mut f = Framing {
        fl,
        is_long: true,
        ..Default::default()
    };
    f.tl[0] = 3;
    f.lens = [fl, fl];
    f.max_sfb[0] = b.ui(n_msfbl_bits(fl))?;
    f.n_max_sfb = 1;
    f.num_windows = 1;
    f.num_groups = 1;
    f.nwin[0] = 1;
    framing_derive(&mut f);
    Ok(f)
}

#[derive(Clone, Copy, Default)]
struct Sect {
    cb: i32,
    s0: i32,
    s1: i32,
}

fn section_data(
    b: &mut Bits,
    max_sfb: i32,
    nbits: u32,
    sfb_cb: &mut [u8; MAX_SFB],
    sects: &mut [Sect],
) -> R<usize> {
    let esc = (1i32 << nbits) - 1;
    let mut k = 0;
    let mut n = 0;
    *sfb_cb = [0; MAX_SFB];
    while k < max_sfb {
        let cb = b.ui(4)?;
        if cb > 11 {
            return Err(e::SECT_CB);
        }
        let mut sect_len = 1;
        let incr = loop {
            let incr = b.ui(nbits)?;
            if incr != esc {
                break incr;
            }
            sect_len += esc;
        };
        sect_len += incr;
        let end = k + sect_len;
        if end > max_sfb {
            return Err(e::SECT_LEN);
        }
        for s in k..end {
            sfb_cb[s as usize] = cb as u8;
        }
        sects[n] = Sect { cb, s0: k, s1: end };
        n += 1;
        k = end;
    }
    Ok(n)
}

fn read_ext(b: &mut Bits) -> R<i32> {
    let mut n = 0;
    while b.bit()? != 0 {
        n += 1;
        if n > MAX_EXT_N {
            return Err(e::QUANT);
        }
    }
    Ok((1 << (n + 4)) + b.ui((n + 4) as u32)?)
}

#[allow(clippy::too_many_arguments)]
fn spectral_data(
    b: &mut Bits,
    bk: &Books,
    sects: &[Sect],
    f: &Framing,
    g: usize,
    lines: &mut [i32],
    total: i32,
) -> R<()> {
    let t = f.tab(g);
    let nw = f.nwin[g];
    let base = f.gbase[g];
    let n_sect = sects.len();
    let mut gend = if n_sect > 0 {
        base + t.off[sects[n_sect - 1].s1.min(t.num_sfb) as usize] as i32 * nw
    } else {
        0
    };
    if gend > total {
        gend = total;
    }
    for s in sects {
        let cb = s.cb;
        if cb == 0 {
            continue;
        }
        let dim = CB_DIM[cb as usize];
        let md = CB_MOD[cb as usize];
        let off = CB_OFF[cb as usize];
        let h = bk.cb(cb);
        let s0 = s.s0.min(t.num_sfb);
        let s1 = s.s1.min(t.num_sfb);
        let mut k = base + t.off[s0 as usize] as i32 * nw;
        let end = base + t.off[s1 as usize] as i32 * nw;
        while k < end {
            let idx = h.decode(b)?;
            let mut v = [0i32; 4];
            if dim == 4 {
                v[0] = idx / (md * md * md) - off;
                v[1] = (idx / (md * md)) % md - off;
                v[2] = (idx / md) % md - off;
                v[3] = idx % md - off;
            } else {
                v[0] = idx / md - off;
                v[1] = idx % md - off;
            }
            if off == 0 {
                for j in 0..dim as usize {
                    if v[j] != 0 && b.bit()? != 0 {
                        v[j] = -v[j];
                    }
                }
            }
            if cb == 11 {
                for j in 0..dim as usize {
                    if v[j] == 16 || v[j] == -16 {
                        let mag = read_ext(b)?;
                        v[j] = if v[j] < 0 { -mag } else { mag };
                    }
                }
            }
            let mut j = 0;
            while j < dim && k + j < gend {
                if v[j as usize] > MAX_QUANT || v[j as usize] < -MAX_QUANT {
                    return Err(e::QUANT);
                }
                lines[(k + j) as usize] = v[j as usize];
                j += 1;
            }
            k += dim;
        }
    }
    Ok(())
}

fn band_nonzero(c: &Chan, f: &Framing, g: usize, sfb: i32) -> bool {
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

fn sf_data(b: &mut Bits, bk: &Books, f: &Framing, c: &mut Chan) -> R<()> {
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

fn sap_data(b: &mut Bits, bk: &Books, f: &Framing, st: &mut Stereo) -> R<()> {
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

fn chparam_info(b: &mut Bits, bk: &Books, f: &Framing, st: &mut Stereo) -> R<()> {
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

/// Tables B.8 - B.19: max_sfb_master at the largest signalled transform length -> the max_sfb of a block of
/// another length.
struct MsfbMaster {
    lmax: i32,
    n_rows: i32,
    len: [i32; 4],
    v: &'static [&'static [u8]],
}

const MM_2048: [&[u8]; 4] = [
    &[
        0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 11, 11, 12, 12, 13, 13, 14, 15, 15, 16,
        17, 18, 19, 19, 20, 21,
    ],
    &[
        0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 10, 10, 11, 12, 13,
        14, 15, 16, 17,
    ],
    &[
        0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 6, 6, 7, 7, 8,
        8, 8,
    ],
    &[
        0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 4, 4, 4,
        5, 5,
    ],
];
const MM_1024: [&[u8]; 3] = [
    &[
        0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8, 9, 10, 11, 12, 14, 15, 16, 17, 18, 19, 20, 21,
        22, 23, 24, 25, 26, 27,
    ],
    &[
        0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, 6, 7, 8, 8, 8, 9, 9, 10, 11, 11, 12, 12,
        13, 13, 14,
    ],
    &[
        0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 5, 5, 5, 6, 6, 6, 7, 7, 8, 8,
        8, 9,
    ],
];
const MM_512: [&[u8]; 2] = [
    &[
        0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
        14, 15, 16, 17, 17,
    ],
    &[
        0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10,
        11, 12,
    ],
];
const MM_256: [&[u8]; 1] = [&[0, 1, 1, 2, 2, 3, 3, 4, 5, 6, 6, 7, 8, 9, 9, 10]];
const MM_384: [&[u8]; 2] = [
    &[0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8],
    &[0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4],
];
const MM_192: [&[u8]; 1] = [&[0, 1, 1, 2, 2, 3, 3, 4]];

const MSFB_MASTER: [MsfbMaster; 12] = [
    MsfbMaster {
        lmax: 2048,
        n_rows: 32,
        len: [1024, 512, 256, 128],
        v: &MM_2048,
    },
    MsfbMaster {
        lmax: 1024,
        n_rows: 32,
        len: [512, 256, 128, 0],
        v: &MM_1024,
    },
    MsfbMaster {
        lmax: 512,
        n_rows: 32,
        len: [256, 128, 0, 0],
        v: &MM_512,
    },
    MsfbMaster {
        lmax: 256,
        n_rows: 16,
        len: [128, 0, 0, 0],
        v: &MM_256,
    },
    MsfbMaster {
        lmax: 1920,
        n_rows: 32,
        len: [960, 480, 240, 120],
        v: &MM_2048,
    },
    MsfbMaster {
        lmax: 960,
        n_rows: 32,
        len: [480, 240, 120, 0],
        v: &MM_1024,
    },
    MsfbMaster {
        lmax: 480,
        n_rows: 32,
        len: [240, 120, 0, 0],
        v: &MM_512,
    },
    MsfbMaster {
        lmax: 240,
        n_rows: 16,
        len: [120, 0, 0, 0],
        v: &MM_256,
    },
    MsfbMaster {
        lmax: 1536,
        n_rows: 32,
        len: [768, 384, 192, 96],
        v: &MM_2048,
    },
    MsfbMaster {
        lmax: 768,
        n_rows: 32,
        len: [384, 192, 96, 0],
        v: &MM_1024,
    },
    MsfbMaster {
        lmax: 384,
        n_rows: 16,
        len: [192, 96, 0, 0],
        v: &MM_384,
    },
    MsfbMaster {
        lmax: 192,
        n_rows: 8,
        len: [96, 0, 0, 0],
        v: &MM_192,
    },
];

fn new_st(e: &mut Element) -> R<usize> {
    if e.n_st >= MAX_ST {
        return Err(e::ELEMENT_PARSE);
    }
    let i = e.n_st;
    e.n_st += 1;
    e.st[i].sap_mode = -1;
    Ok(i)
}

fn track(b: &mut Bits, bk: &Books, el: &mut Element, k: usize) -> R<()> {
    let f = el.fr[k];
    sf_data(b, bk, &f, &mut el.ch[k])?;
    el.has_ch[k] = true;
    el.order[el.n_order] = k;
    el.n_order += 1;
    Ok(())
}

fn add_step(el: &mut Element, kind: i32, matsel: i32, st0: usize, keys: &[usize]) {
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

fn two_ch(b: &mut Bits, bk: &Books, el: &mut Element, k0: usize, k1: usize, sd: bool) -> R<()> {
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

fn n_ch(b: &mut Bits, bk: &Books, el: &mut Element, keys: &[usize]) -> R<()> {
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

fn mono_data(b: &mut Bits, bk: &Books, lfe: bool, el: &mut Element, k: usize) -> R<()> {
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

fn master_framing(src: &Framing, master: i32, lmax: i32) -> R<Framing> {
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

fn largest_len(a: &Framing, b: &Framing) -> i32 {
    a.lens[0].max(a.lens[1]).max(b.lens[0]).max(b.lens[1])
}

fn companding_control(b: &mut Bits, num_chan: i32, el: &mut Element) -> R<()> {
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

fn audio_size(b: &mut Bits, el: &mut Element, objs_lfe: Option<&Books>) -> R<()> {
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

fn aspx_config(b: &mut Bits) -> R<AspxCfg> {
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

const NPB: [i32; 4] = [15, 12, 9, 7];

fn acpl_config_2ch(b: &mut Bits) -> R<AcplCfg> {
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

fn acpl_config_1ch(b: &mut Bits, partial: bool) -> R<Acpl1Cfg> {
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
fn set_blocks(el: &mut Element, n: i32, g0: i32, t0: i32, g1: i32, t1: i32, g2: i32, t2: i32) {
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

fn element_reset(el: &mut Element) {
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

fn add_ch_sides(b_el: &mut Element, s0: usize, base: [usize; 2]) -> R<()> {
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
