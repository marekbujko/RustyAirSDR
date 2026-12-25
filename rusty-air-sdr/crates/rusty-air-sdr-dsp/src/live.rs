// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! A channel filter whose width changes while one listens, without a click or a gap.
//!
//! The new filter first runs over the recent input, so it starts with a full history. Then the sound goes over from
//! the old filter to the new one in some milliseconds. The two have different delays (a narrow filter is longer), and
//! a mix of the same tone at two delays has holes. So the output of the shorter filter is held back while the two are
//! mixed, and that extra delay comes and goes in small steps. After the change nothing of it is left: the output is
//! that of a receiver that had the new filter from its start.

use crate::{ComplexFir, SsbDemod};
use rusty_air_sdr_core::Complex32;
use std::f32::consts::{PI, TAU};

/// The rate of the channel, samples a second.
const FS: f32 = 48_000.0;
/// The mix of the old and the new filter takes this many samples (10 ms).
const FADE: usize = 480;
/// The same for filters whose delays are too far apart to be lined up.
const LONG_FADE: usize = 1_920;
/// The extra delay comes or goes in this many samples for each sample of it, within limits.
const GLIDE_PER_SAMPLE: usize = 12;
const GLIDE: (usize, usize) = (480, 9_600);
/// The largest difference of the delays that is lined up, samples (50 ms).
const MAX_SHIFT: f32 = 2_400.0;
/// The turn of the phase that is left after a change goes away at 2 Hz, radians for each sample.
const TURN_STEP: f32 = TAU * 2.0 / FS;
/// Samples beside the one that is read: the interpolation needs them.
const SPARE: usize = 4;

/// A filter from the 48 kHz input to the 48 kHz channel.
pub trait ChannelFilter {
    /// The input that is kept to start a new filter, samples: the longest `settle` and [`MAX_SHIFT`].
    const HISTORY: usize;
    /// Filter a block into `out` (cleared first). Output `n` belongs to input `n`, `delay` samples before.
    fn run(&mut self, iq: &[Complex32], out: &mut Vec<Complex32>);
    /// The delay, samples.
    fn delay(&self) -> f32;
    /// After this many samples the output does not depend on what was before them.
    fn settle(&self) -> usize;
    /// The filter works on groups of this many input samples.
    fn group(&self) -> usize {
        1
    }
    /// The phase that the filter adds at every frequency, radians.
    fn turn(&self) -> f32 {
        0.0
    }
}

impl ChannelFilter for ComplexFir {
    const HISTORY: usize = 4_096;
    fn run(&mut self, iq: &[Complex32], out: &mut Vec<Complex32>) {
        self.process(iq, out);
    }
    fn delay(&self) -> f32 {
        ComplexFir::delay(self)
    }
    fn settle(&self) -> usize {
        self.taps().len()
    }
}

/// The Weaver demodulator is a filter whose output is the analytic signal of the sound. All widths have the same
/// delay, but each centre turns the phase by another angle.
impl ChannelFilter for SsbDemod {
    const HISTORY: usize = 4_096;
    fn run(&mut self, iq: &[Complex32], out: &mut Vec<Complex32>) {
        out.clear();
        out.extend(iq.iter().map(|&x| self.analytic_sample(x)));
    }
    fn delay(&self) -> f32 {
        self.centre_and_delay().1
    }
    fn settle(&self) -> usize {
        2 * self.centre_and_delay().1 as usize + 1
    }
    fn turn(&self) -> f32 {
        let (centre, delay) = self.centre_and_delay();
        (std::f64::consts::TAU * (centre * f64::from(delay) / f64::from(FS)).fract()) as f32
    }
}

/// The output of one filter; `start` is the number of the first sample since the receiver began.
#[derive(Default)]
struct Lane {
    buf: Vec<Complex32>,
    start: usize,
}

impl Lane {
    fn end(&self) -> usize {
        self.start + self.buf.len()
    }
    /// The sample `back` before sample `n`, between the samples too (cubic).
    fn at(&self, n: usize, back: f32) -> Complex32 {
        let whole = back.floor();
        let t = back - whole;
        let first = n as isize - self.start as isize - whole as isize;
        let get = |older: isize| {
            let i = (first - older).clamp(0, self.buf.len() as isize - 1);
            self.buf[i as usize]
        };
        if t == 0.0 {
            return get(0);
        }
        let (a, b, c, d) = (get(-1), get(0), get(1), get(2));
        let slope_b = (c - a) * 0.5;
        let slope_c = (d - b) * 0.5;
        let (t2, t3) = (t * t, t * t * t);
        b * (2.0 * t3 - 3.0 * t2 + 1.0)
            + slope_b * (t3 - 2.0 * t2 + t)
            + c * (3.0 * t2 - 2.0 * t3)
            + slope_c * (t3 - t2)
    }
    fn forget_before(&mut self, n: usize) {
        let k = n.saturating_sub(self.start).min(self.buf.len());
        self.buf.drain(..k);
        self.start += k;
    }
}

/// A change on its way.
struct Change<F> {
    next: F,
    old: Lane,
    new: Lane,
    /// How much later the new filter is than the old one, samples.
    shift: f32,
    turn: f32,
    /// Samples given since the change began, and how they are divided.
    t: usize,
    wait: usize,
    glide: usize,
    fade: usize,
}

impl<F> Change<F> {
    fn done(&self) -> bool {
        self.t >= self.wait + self.glide + self.fade
    }
    /// For sample `t`: the extra delays of the old and of the new filter, and the part of the new one (0 to 1).
    fn plan(&self) -> (f32, f32, f32) {
        let smooth = |t: usize, len: usize| {
            let u = (t as f32 / len.max(1) as f32).min(1.0);
            0.5 - 0.5 * (PI * u).cos()
        };
        let t = self.t.saturating_sub(self.wait);
        if self.shift > 0.0 {
            // the old one goes back to the time of the new one, then they mix
            let old = self.shift * smooth(t, self.glide);
            (old, 0.0, smooth(t.saturating_sub(self.glide), self.fade))
        } else {
            let left = 1.0 - smooth(t.saturating_sub(self.fade), self.glide);
            (0.0, -self.shift * left, smooth(t, self.fade))
        }
    }
}

/// The filter of the channel, and the change to another one.
pub struct LiveFilter<F> {
    now: F,
    change: Option<Change<F>>,
    /// The filter to go to after the change that is on its way.
    waiting: Option<F>,
    /// The newest input, and the count of all input and output samples.
    past: Vec<Complex32>,
    inputs: usize,
    outputs: usize,
    /// The newest output of `now`.
    tail: Vec<Complex32>,
    turn: f32,
    tmp: Vec<Complex32>,
}

impl<F: ChannelFilter> LiveFilter<F> {
    /// A channel with `filter` from its first sample.
    pub fn new(filter: F) -> Self {
        LiveFilter {
            now: filter,
            change: None,
            waiting: None,
            past: Vec::new(),
            inputs: 0,
            outputs: 0,
            tail: Vec::new(),
            turn: 0.0,
            tmp: Vec::new(),
        }
    }

    /// Go over to `filter`: at once before the first sample, else from the next block on. A change that is on its way
    /// ends first; of the filters set meanwhile only the last one is used.
    pub fn set(&mut self, filter: F) {
        if self.inputs == 0 {
            self.now = filter;
        } else {
            self.waiting = Some(filter);
        }
    }

    /// The filter in use, and in the blocks of a change the one it goes to: what is after the filter and depends on
    /// it can go over with it, by the `mix` of [`LiveFilter::process`].
    pub fn pair(&mut self) -> (&mut F, Option<&mut F>) {
        (&mut self.now, self.change.as_mut().map(|c| &mut c.next))
    }

    fn begin(&mut self, mut next: F) {
        let shift = (next.delay() - self.now.delay()).round();
        let near = shift.abs() <= MAX_SHIFT;
        let shift = if near { shift } else { 0.0 };
        let need = next.settle();
        let from = self.inputs - self.past.len().min(need + shift.abs() as usize + SPARE);
        // as a filter that ran from the start
        let from = from.next_multiple_of(next.group()).min(self.inputs);
        let ran = self.inputs - from;
        let mut new = Lane {
            buf: Vec::new(),
            start: from,
        };
        next.run(&self.past[self.past.len() - ran..], &mut new.buf);
        let glide = GLIDE_PER_SAMPLE * shift.abs() as usize;
        self.change = Some(Change {
            old: Lane {
                buf: self.tail.clone(),
                start: self.outputs - self.tail.len(),
            },
            new,
            shift,
            turn: (self.turn + self.now.turn() - next.turn() + PI).rem_euclid(TAU) - PI,
            t: 0,
            wait: need.saturating_sub(ran + next.group()),
            glide: if shift == 0.0 {
                0
            } else {
                glide.clamp(GLIDE.0, GLIDE.1)
            },
            fade: if near { FADE } else { LONG_FADE },
            next,
        });
    }

    /// Filter a block into `out`. `mix` is empty, or it has for each sample the part of the new filter (0 to 1).
    pub fn process(
        &mut self,
        iq: &[Complex32],
        out: &mut Vec<Complex32>,
        mix: &mut Vec<f32>,
    ) {
        mix.clear();
        if self.change.as_ref().is_some_and(Change::done)
            && let Some(c) = self.change.take()
        {
            self.now = c.next;
            self.turn = c.turn;
        }
        if self.change.is_none()
            && let Some(next) = self.waiting.take()
        {
            self.begin(next);
        }
        self.inputs += iq.len();
        self.past.extend_from_slice(iq);
        let over = self.past.len().saturating_sub(F::HISTORY);
        if over > F::HISTORY / 4 {
            self.past.drain(..over);
        }
        let Some(c) = &mut self.change else {
            self.now.run(iq, out);
            self.outputs += out.len();
            keep_tail(&mut self.tail, out);
            self.turn = unwind(out, self.turn);
            return;
        };
        self.now.run(iq, &mut self.tmp);
        c.old.buf.extend_from_slice(&self.tmp);
        c.next.run(iq, &mut self.tmp);
        c.new.buf.extend_from_slice(&self.tmp);
        out.clear();
        let (turn_old, turn_new) = (cis(self.turn), cis(c.turn));
        let mut n = self.outputs;
        while !c.done() && n < c.old.end().min(c.new.end()) {
            let (back_old, back_new, w) = c.plan();
            let old = c.old.at(n, back_old) * turn_old;
            let new = c.new.at(n, back_new) * turn_new;
            out.push(old * (1.0 - w) + new * w);
            mix.push(w);
            c.t += 1;
            n += 1;
        }
        if c.done() {
            while n < c.new.end() {
                out.push(c.new.at(n, 0.0) * turn_new);
                mix.push(1.0);
                n += 1;
            }
            self.tail.clear();
            keep_tail(&mut self.tail, &c.new.buf);
        }
        self.outputs = n;
        let keep = n.saturating_sub(c.shift.abs() as usize + SPARE);
        c.old.forget_before(keep);
        c.new.forget_before(keep);
    }
}

fn cis(turn: f32) -> Complex32 {
    Complex32::from_polar(1.0, turn)
}

/// Keep the last [`SPARE`] samples of `tail` and `more`.
fn keep_tail(tail: &mut Vec<Complex32>, more: &[Complex32]) {
    tail.extend_from_slice(&more[more.len().saturating_sub(SPARE)..]);
    tail.drain(..tail.len().saturating_sub(SPARE));
}

/// Turn the samples by `turn` radians, which goes to 0. Returns what is left.
fn unwind(out: &mut [Complex32], mut turn: f32) -> f32 {
    for x in out {
        if turn == 0.0 {
            break;
        }
        *x *= cis(turn);
        turn -= turn.clamp(-TURN_STEP, TURN_STEP);
    }
    turn
}
