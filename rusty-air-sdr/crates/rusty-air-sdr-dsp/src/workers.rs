// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The shared pool of DSP threads. Work that is many independent receivers
//! of one block (the channels of the Wide search and of "Whole span", the
//! listening channels) runs on it, so that it spreads over the cores
//! instead of loading one thread.
//!
//! The pool is made at its first use. It has one thread less than the
//! computer has cores (the engine and the window keep one), at least 1
//! and at most [`MAX_THREADS`]. Its threads are named
//! `rusty-air-sdr-dsp<n>` (the system shows the first 15 characters).

use std::sync::OnceLock;

/// Most threads of the pool.
pub const MAX_THREADS: usize = 16;

/// The number of threads for `cores` cores.
pub fn threads_for(cores: usize) -> usize {
    cores.saturating_sub(1).clamp(1, MAX_THREADS)
}

/// The pool (None when the system refused to start its threads: the
/// callers then do the work on their own thread).
pub fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads_for(cores))
            .thread_name(|i| format!("rusty-air-sdr-dsp{i}"))
            .build()
            .map_err(|e| log_error(&e))
            .ok()
    })
    .as_ref()
}

fn log_error(e: &rayon::ThreadPoolBuildError) {
    eprintln!("dsp workers: cannot start the pool ({e}); working on one thread");
}

/// Run `f` on each item, on the pool when there are at least two items and
/// the pool runs, else one after another on this thread. The items are
/// independent; `f` must not wait for another item.
pub fn for_each<T: Send>(items: &mut [T], f: impl Fn(&mut T) + Sync + Send) {
    use rayon::prelude::*;
    match pool() {
        Some(p) if items.len() >= 2 => p.install(|| items.par_iter_mut().for_each(&f)),
        _ => items.iter_mut().for_each(f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(threads_for(0), 1);
        assert_eq!(threads_for(1), 1);
        assert_eq!(threads_for(2), 1);
        assert_eq!(threads_for(8), 7);
        assert_eq!(threads_for(64), MAX_THREADS);
    }

    #[test]
    fn every_item_once() {
        let mut v: Vec<u64> = (0..100).collect();
        for_each(&mut v, |x| *x *= 2);
        assert_eq!(v, (0..100).map(|x| x * 2).collect::<Vec<_>>());
        let mut one = [3u64];
        for_each(&mut one, |x| *x += 1);
        assert_eq!(one, [4]);
    }
}
