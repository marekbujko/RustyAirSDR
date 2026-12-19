// SPDX-License-Identifier: Apache-2.0
//! ASPX_ACPL_3's upmix on random parameters and QMF input, printing per-frame hashes like tools/acpl_check.c (no
//! stream at hand codes 5_X in ASPX_ACPL_3, so the tool is compared on its own). Usage: acpl_check SEED FRAMES

use rusty_air_sdr_ac4::acpl::{AcplState, AcplWork, acpl_run};
use rusty_air_sdr_ac4::aspx::{ACPL_NB, AcplFrame, GRP_CONCEALED, GRP_DATA};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn ri(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }
    fn rf(&mut self) -> f64 {
        ((self.next() >> 11) as f64 / 9007199254740992.0 - 0.5) * 2.0e4
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let seed: u64 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
    let nf: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(200);
    let mut r = Rng(0x9E3779B97F4A7C15 ^ seed);
    const NTS: [i32; 6] = [24, 32, 30, 16, 8, 6];
    const NPB: [i32; 4] = [15, 12, 9, 7];
    let mut s = AcplState::new();
    let mut w = AcplWork::new();
    let nts = NTS[r.ri(0, 5) as usize];
    for f in 0..nf {
        let kind = r.ri(0, 9);
        let n = if r.ri(0, 7) != 0 { nts } else { r.ri(0, nts) };
        let mut fr = AcplFrame {
            kind: if kind < 2 { GRP_CONCEALED } else { GRP_DATA },
            ..Default::default()
        };
        fr.cfg.num_param_bands = NPB[r.ri(0, 3) as usize];
        fr.cfg.quant_mode_0 = r.ri(0, 1);
        fr.cfg.quant_mode_1 = r.ri(0, 1);
        fr.interp = r.ri(0, 1);
        fr.n_sets = r.ri(1, 2);
        fr.ts[0] = r.ri(0, nts - 1);
        fr.ts[1] = r.ri(fr.ts[0], nts - 1);
        for p in 0..11 {
            for q in 0..2 {
                for b in 0..ACPL_NB {
                    fr.q[p][q][b] = r.ri(-24, 24);
                }
            }
        }
        for k in 0..2 {
            for t in 0..n as usize {
                for sb in 0..64 {
                    w.xr[k][t][sb] = r.rf();
                    w.xi[k][t][sb] = r.rf();
                }
            }
        }
        acpl_run(
            &mut s,
            &mut w,
            if kind == 9 { None } else { Some(&fr) },
            n as usize,
            nts,
        );
        let mut h: u64 = 1469598103934665603;
        for k in 0..5 {
            for t in 0..n as usize {
                for sb in 0..64 {
                    for u in [w.zr[k][t][sb].to_bits(), w.zi[k][t][sb].to_bits()] {
                        h ^= u;
                        h = h.wrapping_mul(1099511628211);
                    }
                }
            }
        }
        println!("{f} {n} {h:016x}");
    }
}
