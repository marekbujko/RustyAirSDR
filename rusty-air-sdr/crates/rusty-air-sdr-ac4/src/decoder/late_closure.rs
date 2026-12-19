// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Felbs (libac4dec); Rust port 2026 OnAir contributors.

#[allow(unused_imports)]
use super::*;

impl Decoder {
    /// Ac4Stream._late_closure, run when the first aspx_config is accepted
    pub(super) fn late_closure(&mut self) {
        let pend = std::mem::take(&mut self.pend);
        let mut ver = vec![-1i8; pend.len()];
        let fresh = |x: &[i32; 4]| AspxState {
            xover: *x,
            ..Default::default()
        };
        let mut st = fresh(&self.fstate.xover);
        let (mut n_ver, mut n_ok) = (0i32, 0i32);
        for i in 0..pend.len() {
            ver[i] = -1;
            st.missing = false;
            let Some(ok) = self.late_one(&pend[i], &mut st) else {
                continue;
            };
            if !st.missing {
                ver[i] = ok as i8;
                n_ver += 1;
                n_ok += ok as i32;
            }
            if !ok {
                st = fresh(&self.fstate.xover);
            }
        }
        if n_ver != 0 && !((n_ok as f64) < LATE_MAJORITY * n_ver as f64) {
            for i in 0..pend.len() {
                if ver[i] != 0 {
                    continue;
                }
                let Some(s) = self.rec_slot(pend[i].index) else {
                    continue;
                };
                if self.recs[s].i.code != 0 {
                    continue;
                }
                let brk = self.recs[s].i.seq_jump;
                self.rec_conceal(s, e::AUDIO_LATE);
                self.recs[s].i.seq_jump = brk;
            }
        }
    }

    // ------------------------------------------------------------ parse
    /// Parse and check frame data into record s; nx = the next frame.
    pub(super) fn parse_frame(
        &mut self,
        data: Option<&[u8]>,
        nx: Option<&[u8]>,
        has_next: bool,
        s: usize,
    ) {
        let fstate0 = self.fstate;
        let aq0 = self.aq;
        let aq10 = self.aq1;
        if self.element == ELEMENT_AJOC {
            self.obj_bak = self.obj.clone();
        }
        let mut pv = ParseVars {
            resume: -1,
            seq: -1,
        };
        let res = self.parse_body(data, nx, has_next, s, &mut pv);
        let Err(code) = res else { return };
        // fail
        self.fstate = fstate0;
        if self.element == ELEMENT_AJOC {
            std::mem::swap(&mut self.obj, &mut self.obj_bak);
        }
        self.aq = aq0;
        self.aq1 = aq10;
        let idx = self.recs[s].i.index;
        if self.pend.last().is_some_and(|p| p.index == idx) {
            self.pend.pop();
        }
        self.rec_conceal(s, code);
        let nxt = if has_next { peek_counter(nx) } else { -1 };
        if pv.resume >= 0 {
            self.seq_prev = pv.resume;
        } else if pv.seq >= 0 && nxt >= 0 && seq_continues(nxt, pv.seq) {
            self.seq_prev = pv.seq;
        } else if self.seq_prev >= 0 {
            self.seq_prev = seq_next(self.seq_prev);
        }
    }
}
