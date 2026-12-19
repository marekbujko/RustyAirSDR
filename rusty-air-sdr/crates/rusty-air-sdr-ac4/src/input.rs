// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.
//! AC-4 sync frames (TS 103 190-1 Annex H, ac4_syncframe): the frames of an elementary stream such as the PES
//! payload of an MPEG-TS AC-4 stream. Port of input.c (sync_frames, CRC) with a streaming splitter on top.

/// CRC-16 of ac4_syncframe (polynomial 0x8005, MSB first).
pub fn crc16(d: &[u8], mut crc: u32) -> u32 {
    for &b in d {
        crc ^= (b as u32) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
        crc &= 0xFFFF;
    }
    crc
}

fn skip_id3(d: &[u8], mut o: usize) -> usize {
    let n = d.len();
    while n >= o && n - o >= 10 && &d[o..o + 3] == b"ID3" {
        let mut sz = 0usize;
        for i in 6..10 {
            sz = (sz << 7) | (d[o + i] & 0x7F) as usize;
        }
        o += 10 + sz + if d[o + 5] & 0x10 != 0 { 10 } else { 0 };
        if o > n {
            return n;
        }
    }
    o
}

fn is_sync(d: &[u8], o: usize) -> bool {
    o + 2 <= d.len() && d[o] == 0xAC && (d[o + 1] == 0x40 || d[o + 1] == 0x41)
}

#[derive(Clone, Copy)]
struct Sf {
    hdr: usize,
    fs: usize,
    total: usize,
    crc: bool,
}

fn frame_at(d: &[u8], o: usize) -> Option<Sf> {
    let n = d.len();
    if o > n || n - o < 4 || !is_sync(d, o) {
        return None;
    }
    let mut fs = ((d[o + 2] as usize) << 8) | d[o + 3] as usize;
    let mut hdr = 4;
    if fs == 0xFFFF {
        if n - o < 7 {
            return None;
        }
        fs = ((d[o + 4] as usize) << 16) | ((d[o + 5] as usize) << 8) | d[o + 6] as usize;
        hdr = 7;
    }
    let crc = d[o + 1] == 0x41;
    Some(Sf {
        hdr,
        fs,
        total: hdr + fs + if crc { 2 } else { 0 },
        crc,
    })
}

fn plausible(d: &[u8], o: usize) -> bool {
    let n = d.len();
    let Some(f) = frame_at(d, o).filter(|f| f.fs != 0) else {
        return false;
    };
    let nx = o + f.total;
    if f.crc && f.total <= n - o && crc16(&d[o + 2..o + f.total], 0) == 0 {
        return true;
    }
    nx == n || is_sync(d, nx) || (nx + 3 <= n && &d[nx..nx + 3] == b"ID3")
}

/// What `sync_frames` met.
#[derive(Clone, Debug, Default)]
pub struct SyncInfo {
    pub n_frames: i64,
    pub n_crc: i64,
    pub n_crc_bad: i64,
    pub n_skipped: i64,
    pub n_truncated: i64,
}

/// The frames of a whole sync-frame stream (input.c sync_frames): a frame whose CRC fails is `None` (a lost frame).
pub fn sync_frames<'a>(d: &'a [u8], info: &mut SyncInfo) -> Vec<Option<&'a [u8]>> {
    let n = d.len();
    let mut out = Vec::new();
    let mut o = 0;
    while o < n {
        o = skip_id3(d, o);
        if o >= n {
            break;
        }
        let f = frame_at(d, o);
        let ok = match f {
            Some(f) => f.fs != 0 && !(o + f.total < n && !plausible(d, o)),
            None => false,
        };
        if !ok {
            let mut p = o + 1;
            while p + 1 < n {
                if is_sync(d, p) && plausible(d, p) {
                    break;
                }
                p += 1;
            }
            if p + 1 >= n {
                p = n;
            }
            info.n_skipped += (p - o) as i64;
            o = p;
            continue;
        }
        let f = f.unwrap();
        if f.total > n - o {
            info.n_truncated += 1;
            break;
        }
        info.n_frames += 1;
        if f.crc {
            info.n_crc += 1;
            if crc16(&d[o + 2..o + f.total], 0) != 0 {
                info.n_crc_bad += 1;
                out.push(None);
                o += f.total;
                continue;
            }
        }
        out.push(Some(&d[o + f.hdr..o + f.hdr + f.fs]));
        o += f.total;
    }
    out
}

/// Splits a sync-frame elementary stream that arrives in pieces (PES payloads). A frame is taken when its CRC holds
/// or, without a CRC, when the next sync word follows it, so a frame waits for the start of the next one. A frame
/// whose CRC fails comes out as `None` (lost).
#[derive(Default)]
pub struct SyncSplitter {
    buf: Vec<u8>,
    pub info: SyncInfo,
    /// largest frame taken so far (bytes with header), for the plausible size
    max_total: usize,
}

/// Bytes held at most before the splitter gives up on the data (a frame is at most 16 MiB by the syntax, AC-4 frames
/// in practice are a few kB).
const MAX_HOLD: usize = 1 << 20;
/// A frame is believed up to this many times the largest frame seen so far (at least `MIN_CAP` bytes).
const CAP_FACTOR: usize = 8;
const MIN_CAP: usize = 32 * 1024;

/// A sync word at `p` whose frame is confirmed by the data: its CRC holds, or the next sync word (or ID3) follows it.
fn confirmed(d: &[u8], p: usize, cap: usize) -> bool {
    let n = d.len();
    let Some(f) = frame_at(d, p).filter(|f| f.fs != 0 && f.total <= cap) else {
        return false;
    };
    if f.total > n - p {
        return false;
    }
    if f.crc && crc16(&d[p + 2..p + f.total], 0) == 0 {
        return true;
    }
    let nx = p + f.total;
    (nx + 2 <= n && is_sync(d, nx)) || (nx + 3 <= n && &d[nx..nx + 3] == b"ID3")
}

impl SyncSplitter {
    pub fn new() -> SyncSplitter {
        SyncSplitter::default()
    }

    /// The largest frame size believed.
    fn cap(&self) -> usize {
        if self.max_total == 0 {
            MAX_HOLD
        } else {
            (self.max_total * CAP_FACTOR).max(MIN_CAP)
        }
    }

    /// Data was lost: drop the partial frame.
    pub fn loss(&mut self) {
        self.buf.clear();
    }

    /// Feed bytes; `frame` is called for each frame found, in order.
    pub fn push(&mut self, data: &[u8], mut frame: impl FnMut(Option<&[u8]>)) {
        self.buf.extend_from_slice(data);
        let d = &self.buf[..];
        let n = d.len();
        let mut o = 0;
        loop {
            o = skip_id3(d, o);
            if o + 7 > n {
                break;
            }
            let Some(f) = frame_at(d, o).filter(|f| f.fs != 0) else {
                o += 1;
                self.info.n_skipped += 1;
                continue;
            };
            let cap = self.cap();
            let too_big = f.total > cap;
            if too_big || f.total > n - o {
                // A damaged frame_size must not hold the stream: a confirmed frame that starts inside the claimed span
                // (anywhere, when the size is past belief) ends this one, which is lost.
                let to = if too_big { n } else { o + f.total };
                if let Some(p) = (o + 1..to.min(n)).find(|&p| is_sync(d, p) && confirmed(d, p, cap))
                {
                    self.info.n_skipped += (p - o) as i64;
                    frame(None);
                    o = p;
                    continue;
                }
                if too_big && n - o > cap {
                    o += 1;
                    self.info.n_skipped += 1;
                    continue;
                }
                break;
            }
            let crc_ok = f.crc && crc16(&d[o + 2..o + f.total], 0) == 0;
            if !crc_ok {
                // the next sync word (or ID3) must follow
                let nx = o + f.total;
                if nx + 3 > n {
                    break;
                }
                if !(is_sync(d, nx) || &d[nx..nx + 3] == b"ID3") {
                    o += 1;
                    self.info.n_skipped += 1;
                    continue;
                }
            }
            self.info.n_frames += 1;
            if f.crc {
                self.info.n_crc += 1;
                if !crc_ok {
                    self.info.n_crc_bad += 1;
                    frame(None);
                    o += f.total;
                    continue;
                }
            }
            frame(Some(&d[o + f.hdr..o + f.hdr + f.fs]));
            self.max_total = self.max_total.max(f.total);
            o += f.total;
        }
        self.buf.drain(..o.min(n));
        if self.buf.len() > MAX_HOLD {
            self.buf.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syncframe(p: &[u8], crc: bool) -> Vec<u8> {
        let mut v = vec![0xAC, if crc { 0x41 } else { 0x40 }];
        if p.len() >= 0xFFFF {
            v.extend_from_slice(&[
                0xFF,
                0xFF,
                (p.len() >> 16) as u8,
                (p.len() >> 8) as u8,
                p.len() as u8,
            ]);
        } else {
            v.extend_from_slice(&[(p.len() >> 8) as u8, p.len() as u8]);
        }
        v.extend_from_slice(p);
        if crc {
            let c = crc16(&v[2..], 0);
            v.extend_from_slice(&[(c >> 8) as u8, c as u8]);
        }
        v
    }

    #[test]
    fn splitter_matches_batch_reader() {
        let frames: Vec<Vec<u8>> = (0..40)
            .map(|i| {
                (0..(20 + i * 37) % 900 + 5)
                    .map(|j| (j * 7 + i) as u8)
                    .collect()
            })
            .collect();
        let mut s = vec![1, 2, 3];
        let mut starts = Vec::new();
        for (i, f) in frames.iter().enumerate() {
            starts.push(s.len());
            s.extend(syncframe(f, i % 3 != 0));
        }
        // damage the payload of a frame with a CRC
        let st = starts[7];
        s[st + 6] ^= 0x10;
        let mut info = SyncInfo::default();
        let batch: Vec<Option<Vec<u8>>> = sync_frames(&s, &mut info)
            .into_iter()
            .map(|f| f.map(|x| x.to_vec()))
            .collect();
        assert_eq!(info.n_crc_bad, 1);
        assert_eq!(batch.len(), frames.len());
        let mut sp = SyncSplitter::new();
        let mut got: Vec<Option<Vec<u8>>> = Vec::new();
        for ch in s.chunks(97) {
            sp.push(ch, |f| got.push(f.map(|x| x.to_vec())));
        }
        // the last frame without a CRC waits for a successor
        sp.push(&[0xAC, 0x40, 0, 0, 0, 0, 0, 0], |f| {
            got.push(f.map(|x| x.to_vec()))
        });
        assert_eq!(got, batch);
    }

    /// A damaged frame_size in a stream without CRC (as the ATSC 3.0 remux writes it) loses that frame, and the
    /// splitter does not wait for the bytes the size claims.
    #[test]
    fn damaged_frame_size_does_not_stall() {
        let frames: Vec<Vec<u8>> = (0..300)
            .map(|i| {
                (0..900 + (i * 13) % 200)
                    .map(|j| (j * 31 + i * 7) as u8 & 0x7F)
                    .collect()
            })
            .collect();
        for case in 0..3 {
            let mut units: Vec<Vec<u8>> = frames.iter().map(|f| syncframe(f, false)).collect();
            let u = &mut units[100];
            match case {
                0 => u[2..4].copy_from_slice(&[0xF0, 0x00]),
                1 => u[2..4].copy_from_slice(&[0xFF, 0xFF]),
                _ => {
                    let fs = (((u[2] as usize) << 8) | u[3] as usize) + 256;
                    u[2..4].copy_from_slice(&[(fs >> 8) as u8, fs as u8]);
                }
            }
            let mut sp = SyncSplitter::new();
            let mut got: Vec<Option<Vec<u8>>> = Vec::new();
            for (i, u) in units.iter().enumerate() {
                sp.push(u, |f| got.push(f.map(|x| x.to_vec())));
                // a frame without CRC waits for the next one's sync word; one more for the damaged frame
                assert!(
                    got.len() + 2 >= i,
                    "case {case}: {} frames out after unit {i}",
                    got.len()
                );
            }
            let good = got.iter().filter(|f| f.is_some()).count();
            assert_eq!(good, 298, "case {case}");
            assert!(got.len() <= 299, "case {case}");
            assert_eq!(
                got.last().unwrap().as_deref(),
                Some(&frames[298][..]),
                "case {case}"
            );
        }
    }

    #[test]
    fn junk_does_not_panic() {
        let mut x = 99u32;
        let junk: Vec<u8> = (0..200_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                if x % 5 == 0 {
                    0xAC
                } else if x % 7 == 0 {
                    0x40
                } else {
                    x as u8
                }
            })
            .collect();
        let mut sp = SyncSplitter::new();
        for ch in junk.chunks(1000) {
            sp.push(ch, |_| {});
        }
        let mut info = SyncInfo::default();
        let _ = sync_frames(&junk, &mut info);
    }
}
