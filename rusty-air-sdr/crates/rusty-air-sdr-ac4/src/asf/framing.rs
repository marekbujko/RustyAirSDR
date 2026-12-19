// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub(super) fn transf_len_long(fl: i32, t: i32) -> i32 {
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

pub(super) fn transf_len_short(fl: i32, t: i32) -> i32 {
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

pub(super) fn n_grp_bits_short(fl: i32, t: i32) -> i32 {
    const A: [i32; 4] = [7, 3, 1, 0];
    const B: [i32; 3] = [3, 1, 0];
    if fl >= 768 {
        A[t as usize]
    } else {
        B[t as usize]
    }
}

pub fn sfb_for(length: i32) -> Option<&'static Sfb> {
    AC4T_SFB.iter().find(|t| t.length == length)
}

pub(super) fn n_msfb_bits(length: i32) -> u32 {
    if length >= 384 {
        6
    } else if length >= 192 {
        5
    } else {
        4
    }
}

pub(super) fn n_side_bits(length: i32) -> u32 {
    if length >= 480 {
        5
    } else if length >= 240 || length == 384 {
        4
    } else {
        3
    }
}

pub(super) fn n_msfbl_bits(fl: i32) -> u32 {
    if fl >= 1536 { 3 } else { 2 }
}

impl Framing {
    #[inline]
    pub fn tab(&self, g: usize) -> &'static Sfb {
        self.gtab[g].expect("sfb table")
    }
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
    pub(super) fn cb(&self, i: i32) -> &Huff {
        &self.cb[i as usize - 1]
    }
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

pub(super) fn nw0_of(f: &Framing) -> i32 {
    1 << (3 - f.tl[0])
}

pub(super) fn framing_derive(f: &mut Framing) {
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

pub(super) fn n_sect_bits(f: &Framing, g: usize) -> u32 {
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

pub(super) fn framing_lfe(b: &mut Bits, fl: i32) -> R<Framing> {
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

pub(super) fn section_data(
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

pub(super) fn read_ext(b: &mut Bits) -> R<i32> {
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
pub(super) fn spectral_data(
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
