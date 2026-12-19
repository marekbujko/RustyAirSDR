// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

pub(super) fn ajoc_side(
    b: &mut Bits,
    bk: &[Huff],
    n_dmx: usize,
    n_umx: usize,
    st: &mut ObjState,
    fr: &mut AjocFrame,
) -> R<()> {
    const NB: [u8; 8] = [23, 15, 12, 9, 7, 5, 3, 1];
    let nd = b.u(3)? as usize;
    let mut ss = [0u8; AJOC_NU];
    let mut dryp = [[0u8; AJOC_ND]; AJOC_NU];
    let mut wetp = [[0u8; AJOC_ND]; AJOC_NU];
    fr.nd = nd as i32;
    for d in 0..nd {
        fr.en[d] = b.bit()? as i32;
    }
    for o in 0..n_umx {
        fr.present[o] = b.bit()? as u8;
    }
    let ndp = b.u(2)? as usize;
    fr.ndp = ndp as i32;
    for dp in 0..ndp {
        fr.start[dp] = b.u(5)? as i32;
        fr.ramp[dp] = b.u(6)? as i32 + 1;
    }
    for o in 0..n_umx {
        fr.nb[o] = 0;
        fr.qs[o] = 0;
        ss[o] = 0;
        for ch in 0..n_dmx {
            dryp[o][ch] = 1;
        }
        for d in 0..nd {
            wetp[o][d] = 1;
        }
        if ndp != 0 && fr.present[o] != 0 {
            fr.nb[o] = NB[b.u(3)? as usize];
            fr.qs[o] = b.bit()? as u8;
            ss[o] = b.bit()? as u8;
            if ss[o] != 0 {
                for ch in 0..n_dmx {
                    dryp[o][ch] = b.bit()? as u8;
                }
                for d in 0..nd {
                    wetp[o][d] = if fr.en[d] != 0 { b.bit()? as u8 } else { 0 };
                }
            }
        }
    }
    let nodt = b.flag()?;
    let mut v = [0i32; 23];
    for o in 0..n_umx {
        let nb = fr.nb[o] as usize;
        let qs = fr.qs[o] != 0;
        let nqd = if qs { 51 } else { 101 };
        let nqw = if qs { 21 } else { 41 };
        if fr.present[o] == 0 {
            continue;
        }
        for dp in 0..ndp {
            let dfonly = dp == 0 && nodt;
            let fine = if qs { 0 } else { 1 };
            for ch in 0..n_dmx {
                let sent = ss[o] == 0 || dryp[o][ch] != 0;
                let df = if sent {
                    ajoc_huff(b, bk, 0, fine, nb, dfonly, &mut v)?
                } else {
                    0
                };
                q_diff(
                    sent,
                    df,
                    &v,
                    nb,
                    nqd,
                    &mut st.qd[o][ch],
                    &mut st.nd_[o][ch],
                    &mut fr.q[dp][o][ch],
                );
            }
            for d in 0..nd {
                let sent = ss[o] == 0 || wetp[o][d] != 0;
                let df = if sent {
                    ajoc_huff(b, bk, 1, fine, nb, dfonly, &mut v)?
                } else {
                    0
                };
                q_diff(
                    sent,
                    df,
                    &v,
                    nb,
                    nqw,
                    &mut st.qw[o][d],
                    &mut st.nw_[o][d],
                    &mut fr.q[dp][o][AJOC_ND + d],
                );
            }
        }
    }
    Ok(())
}

pub(super) fn dmx_de_data(b: &mut Bits, n_dmx: usize, n_umx: usize, st: &mut ObjState) -> R<()> {
    let cfg = b.flag()?;
    let keep = b.flag()?;
    if cfg {
        b.u(2)?;
        st.n_dlg = 0;
        for _ in 0..n_umx {
            if b.flag()? {
                st.n_dlg += 1;
            }
        }
    }
    if !keep {
        for _ in 0..st.n_dlg {
            for _ in 0..n_dmx {
                if b.flag()? && b.u(3)? != 7 {
                    b.bit()?;
                }
            }
        }
    }
    Ok(())
}

/// ajoc.input_order (Pseudocode 14a) -> pos[0 .. n_fb)
pub fn ajoc_input_order(n_fb: usize, pos: &mut [usize]) {
    if n_fb > 3 {
        let n_off = 2 + n_fb % 2;
        for i in 0..n_off {
            pos[i] = n_fb - n_off + i;
        }
        for i in 0..n_fb - n_off {
            pos[n_off + i] = i;
        }
    } else {
        for (i, p) in pos.iter_mut().enumerate().take(n_fb) {
            *p = i;
        }
    }
}

/// The rest of audio_data_ajoc after the downmix's A-SPX blocks; bk: the twelve AC4T_AJOC_BOOKS.
pub fn ajoc_tail(
    b: &mut Bits,
    bk: &[Huff],
    info: &TocSub,
    ifr: bool,
    st: &mut ObjState,
    fr: &mut AjocFrame,
) -> R<()> {
    let lfe = info.lfe != 0;
    let l = if lfe { 1 } else { 0 };
    let n_dmx = info.n_dmx as usize + l;
    let n_umx = info.n_umx as usize + l;
    let mut dt = [0i8; 17];
    let mut ut = [0i8; 65];
    for i in 0..n_dmx {
        dt[i] = if lfe && i == 0 {
            RN_LFE as i8
        } else {
            info.dmx_type[i - l]
        };
    }
    for i in 0..n_umx {
        ut[i] = if lfe && i == 0 {
            RN_LFE as i8
        } else {
            info.umx_type[i - l]
        };
    }
    if !st.init {
        st.dmx = [Obj::default(); 17];
        for o in st.umx.iter_mut() {
            *o = Obj::default();
        }
        st.blocks = 1;
        st.init = true;
    }
    fr.n_dev = 0;
    if info.static_dmx == 0 {
        if b.flag()? {
            st.blocks = oamd_timing_data(b, &mut st.dt)?;
        }
        let mut nb = st.blocks;
        let dblk = &mut fr.dblk;
        dyndata_single(b, &mut st.dmx, n_dmx, &dt, nb, ifr, |k, i, o| {
            dblk[k][i] = o
        })?;
        if nb > OAMD_NB as i32 {
            nb = OAMD_NB as i32;
        }
        block_updates(&st.dt, nb.max(0) as usize, &mut fr.dev);
        fr.n_dev = nb;
        if nb == 0 {
            fr.dblk[0] = st.dmx;
            fr.dev[0] = [0, 0];
            fr.n_dev = 1;
        }
        if b.flag()? {
            let bits = ((b.vb(3)? + 1) * 8) as usize;
            let p0 = b.p;
            if b.flag()? {
                b.u(3)?;
            }
            if b.p - p0 > bits {
                return Err(e::ELEMENT_PARSE);
            }
            b.p = p0 + bits;
        }
    }
    ajoc_side(b, bk, info.n_dmx as usize, info.n_umx as usize, st, fr)?;
    dmx_de_data(b, info.n_dmx as usize, info.n_umx as usize, st)?;
    if b.flag()? {
        st.blocks = oamd_timing_data(b, &mut st.ut)?;
    } else if b.flag()? {
        st.ut = st.dt;
    }
    let mut nb = st.blocks;
    let ublk = &mut fr.ublk;
    dyndata_single(b, &mut st.umx, n_umx, &ut, nb, ifr, |k, i, o| {
        ublk[k][i] = o
    })?;
    if nb > OAMD_NB as i32 {
        nb = OAMD_NB as i32;
    }
    block_updates(&st.ut, nb.max(0) as usize, &mut fr.uev);
    fr.n_uev = nb;
    if nb == 0 {
        fr.ublk[0].copy_from_slice(&st.umx);
        fr.uev[0] = [0, 0];
        fr.n_uev = 1;
    }
    Ok(())
}

/// elements.objs_tail: the oamd_substream of group g for its direct-coded substream s.
pub fn objs_tail(
    b: &mut Bits,
    g: &TocGroup,
    s: &TocSub,
    ndot: bool,
    alternative: bool,
    st: &mut ObjState,
    fr: &mut AjocFrame,
) -> R<()> {
    let n = g.n_obj;
    let k0 = s.oamd_offset;
    let nk = s.n_types;
    if n > 64 || k0 + nk > n || nk > 17 {
        return Err(e::ELEMENT_PARSE);
    }
    if !st.init {
        for o in st.umx.iter_mut() {
            *o = Obj::default();
        }
        st.blocks = 1;
        st.n_grp = n;
        st.init = true;
    }
    if st.n_grp != n {
        return Err(e::ELEMENT_PARSE);
    }
    if b.flag()? {
        oamd_common_data(b)?;
    }
    if b.flag()? {
        st.blocks = oamd_timing_data(b, &mut st.dt)?;
    }
    let mut nb = st.blocks;
    let (n, k0, nk) = (n.max(0) as usize, k0.max(0) as usize, nk.max(0) as usize);
    if !alternative {
        for i in 0..n {
            let dyn_ = g.obj_type[i] == OBJ_DYN && g.obj_lfe[i] == 0;
            for k in 0..nb.max(0) as usize {
                if g.obj_ajoc[i] == 0 {
                    object_info_block(b, &mut st.umx[i], ndot && k == 0, dyn_)?;
                }
                if k < OAMD_NB && i >= k0 && i < k0 + nk {
                    fr.dblk[k][i - k0] = st.umx[i];
                }
            }
        }
    }
    if nb > OAMD_NB as i32 {
        nb = OAMD_NB as i32;
    }
    if alternative || nb == 0 {
        fr.dblk[0][..nk].copy_from_slice(&st.umx[k0..k0 + nk]);
        fr.dev[0] = [0, 0];
        fr.n_dev = 1;
        return Ok(());
    }
    block_updates(&st.dt, nb as usize, &mut fr.dev);
    fr.n_dev = nb;
    Ok(())
}
