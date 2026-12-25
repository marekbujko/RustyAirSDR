// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The thread that writes one clip.

use super::*;

/// Writes the samples `start..end` of the ring to `path`; waits for those that did not come yet.
pub(super) fn save(
    sh: Arc<Shared>,
    r: Arc<Ring>,
    path: PathBuf,
    start: u64,
    mut end: u64,
    center: Hz,
    sigmf: bool,
) {
    let mut when = r.time_of(start);
    let format = r.format();
    let bps = format.bytes_per_sample();
    let mut err = String::new();
    // the clip ends before its time
    let mut early = None;
    let (mut written, mut missing, mut gap) = (0u64, 0u64, 0u64);
    let mut kept = Kept::default();
    let meta = |when: SystemTime, samples: u64| {
        let info = SigmfInfo {
            format: Some(format),
            rate: r.rate,
            center,
            datetime: iso_ms(when),
            samples,
            description: "RustyAirSDR time machine: the samples around a trigger".into(),
            ..Default::default()
        };
        write_sigmf_beside(&path, info)
    };
    // before the data file: the library lists the clip by the meta file, from the first moment
    let mut own_meta = false;
    if sigmf {
        match meta(when, 0) {
            Ok(_) => own_meta = true,
            // not an error yet: the end of the clip tries again and tells
            Err(e) => log::warn!("the SigMF file of a running clip: {e}"),
        }
    }
    // a file that came to this name since `trigger` stays as it is
    let file = std::fs::File::create_new(&path);
    let own_data = file.is_ok();
    match file {
        Err(e) => err = crate::storage::cannot_create(&path, &e),
        Ok(f) => {
            let mut f = std::io::BufWriter::with_capacity(1 << 20, f);
            let mut pos = start;
            let mut last_head = r.head.load(Ordering::Acquire);
            let mut last_move = Instant::now();
            let mut blk = Vec::with_capacity(bps << 20);
            while pos < end {
                if r.cancel.load(Ordering::Relaxed) {
                    early = Some(Reason::Stopped);
                    break;
                }
                // `cut` after `head`: a head with samples after a cut is never taken without it
                let head = r.head.load(Ordering::Acquire);
                let (cut, why) = Reason::of(r.cut.load(Ordering::Acquire));
                if cut < end {
                    end = cut.max(pos);
                    early = Some(why);
                }
                if head != last_head {
                    last_head = head;
                    last_move = Instant::now();
                }
                let upto = head.min(end);
                if r.enough.load(Ordering::Relaxed) {
                    end = upto.max(pos);
                }
                if upto <= pos {
                    if r.enough.load(Ordering::Relaxed) || pos >= end {
                        break; // the app closes, or a cut: keep what there is
                    }
                    if last_move.elapsed() > Duration::from_secs(3) {
                        early = Some(Reason::Stopped);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                let n = (upto - pos).min(1 << 20);
                blk.clear();
                for p in pos..pos + n {
                    r.get(p, &mut blk);
                }
                // the first samples can be overwritten while we copied: with a full ring the oldest ones always go
                let lost = r.oldest().saturating_sub(pos).min(n);
                missing += lost;
                if written == 0 {
                    // the file starts later
                    pos += lost;
                    blk.drain(..bps * lost as usize);
                    if blk.is_empty() {
                        continue;
                    }
                    when = r.time_of(pos);
                } else {
                    // keep the timing of what follows
                    gap += lost;
                    blk[..bps * lost as usize].fill(0);
                }
                if let Err(e) = f.write_all(&blk) {
                    err = format!("cannot write {} (disk full?): {e}", path.display());
                    break;
                }
                let n = (blk.len() / bps) as u64;
                count(&mut kept, &r, pos, &blk);
                written += n;
                pos += n;
                sh.save_pos.store(pos - start, Ordering::Relaxed);
            }
            if let Err(e) = f.flush().and_then(|()| crate::storage::check(&path))
                && err.is_empty()
            {
                err = format!("cannot write {}: {e}", path.display());
            }
        }
    }
    if err.is_empty() && written == 0 {
        err = "no samples were saved".into();
    }
    let ok = err.is_empty();
    if !ok {
        // only what this clip made
        if own_data {
            let _ = std::fs::remove_file(&path);
        }
        if own_meta {
            let _ = std::fs::remove_file(path.with_extension("sigmf-meta"));
        }
    } else if sigmf && let Err(e) = meta(when, written) {
        // the samples are good: the name has the rate and the frequency
        err = format!("saved without its SigMF file: {e}");
    }
    if ok && gap > 0 && err.is_empty() {
        let s = gap as f64 / r.rate;
        err = format!("the clip is saved, but {s:.3} s inside it are empty: the storage was too slow");
    }
    let mut res = sh.results.lock().unwrap_or_else(|e| e.into_inner());
    if ok {
        res.saves += 1;
        res.last_path = path;
        res.last_seconds = written as f64 / r.rate;
        res.last_missing = missing;
    }
    res.error = err;
    res.empty = kept.empty(written, format, format, IqTapPoint::Radio).filter(|_| ok);
    res.early = early.filter(|_| ok).map(Reason::text);
    drop(res);
    sh.busy.store(false, Ordering::Release);
}

/// Adds the samples of the ring from `pos` on, whose bytes are `blk`.
fn count(kept: &mut Kept, r: &Ring, mut pos: u64, blk: &[u8]) {
    let bps = r.format().bytes_per_sample();
    // the size of the bigger one of I and Q, in steps
    let level = |s: &[u8]| match s {
        [i, q] => u16::from((*i as i8).unsigned_abs().max((*q as i8).unsigned_abs())),
        [i, i2, q, q2] => i16::from_le_bytes([*i, *i2]).unsigned_abs().max(i16::from_le_bytes([*q, *q2]).unsigned_abs()),
        _ => 0,
    };
    let mut rest = blk;
    while !rest.is_empty() {
        let n = ((PART - pos % PART) as usize * bps).min(rest.len());
        let (part, next) = rest.split_at(n);
        let mut zeros = 0;
        for s in part.chunks_exact(bps) {
            let v = level(s);
            zeros += u64::from(v == 0);
            kept.alive += u64::from(v > 0);
            kept.strong += u64::from(v > 1);
        }
        let lost = u64::from(r.part(pos).load(Ordering::Relaxed)).min(zeros);
        kept.lost += lost;
        kept.alive += lost;
        pos += (n / bps) as u64;
        rest = next;
    }
}
