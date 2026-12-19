/* SPDX-License-Identifier: Apache-2.0 */
/* ASPX_ACPL_3's upmix (ac4_acpl_run) on random parameters and QMF input:
   no stream at hand codes 5_X in ASPX_ACPL_3, so the tool is compared on
   its own. examples/acpl_check.rs makes the same inputs with the same
   generator and prints the same per-frame hashes.
   cc -O2 -ffp-contract=off -I<libac4dec>/c/include -I<libac4dec>/c/src
      acpl_check.c <libac4dec>/c/libac4dec.a -lm
   usage: acpl_check SEED FRAMES */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "ac4_internal.h"

static uint64_t rs;
static uint64_t rnd(void)
{
    rs ^= rs << 13;
    rs ^= rs >> 7;
    rs ^= rs << 17;
    return rs;
}
static int ri(int lo, int hi) { return lo + (int)(rnd() % (uint64_t)(hi - lo + 1)); }
static double rf(void) { return ((double)(rnd() >> 11) / 9007199254740992.0 - 0.5) * 2.0e4; }

int main(int argc, char **argv)
{
    static ac4_acpl_state s;
    static ac4_acpl_work w;
    static const int NTS[6] = { 24, 32, 30, 16, 8, 6 };
    static const int NPB[4] = { 15, 12, 9, 7 };
    int nf = argc > 2 ? atoi(argv[2]) : 200, f, nts, k, t, sb, p, q, b;
    rs = 0x9E3779B97F4A7C15ull ^ (uint64_t)atoll(argc > 1 ? argv[1] : "1");
    memset(&s, 0, sizeof(s));
    nts = NTS[ri(0, 5)];
    for (f = 0; f < nf; f++) {
        ac4_acpl_frame fr;
        const double (*xr[2])[64], (*xi[2])[64];
        double (*zr[5])[64], (*zi[5])[64];
        int kind = ri(0, 9), n = ri(0, 7) ? nts : ri(0, nts);
        uint64_t h = 1469598103934665603ull;
        memset(&fr, 0, sizeof(fr));
        fr.kind = kind < 2 ? AC4_GRP_CONCEALED : AC4_GRP_DATA;
        fr.cfg.num_param_bands = NPB[ri(0, 3)];
        fr.cfg.quant_mode_0 = ri(0, 1);
        fr.cfg.quant_mode_1 = ri(0, 1);
        fr.interp = ri(0, 1);
        fr.n_sets = ri(1, 2);
        fr.ts[0] = ri(0, nts - 1);
        fr.ts[1] = ri(fr.ts[0], nts - 1);
        for (p = 0; p < 11; p++)
            for (q = 0; q < 2; q++)
                for (b = 0; b < AC4_ACPL_NB; b++)
                    fr.q[p][q][b] = ri(-24, 24);
        for (k = 0; k < 2; k++)
            for (t = 0; t < n; t++)
                for (sb = 0; sb < 64; sb++) {
                    w.xr[k][t][sb] = rf();
                    w.xi[k][t][sb] = rf();
                }
        for (k = 0; k < 2; k++) {
            xr[k] = (const double (*)[64])w.xr[k];
            xi[k] = (const double (*)[64])w.xi[k];
        }
        for (k = 0; k < 5; k++) {
            zr[k] = w.zr[k];
            zi[k] = w.zi[k];
        }
        ac4_acpl_run(&s, &w, kind == 9 ? NULL : &fr, n, nts, xr, xi, zr, zi);
        for (k = 0; k < 5; k++)
            for (t = 0; t < n; t++)
                for (sb = 0; sb < 64; sb++) {
                    uint64_t u[2];
                    int j;
                    memcpy(&u[0], &w.zr[k][t][sb], 8);
                    memcpy(&u[1], &w.zi[k][t][sb], 8);
                    for (j = 0; j < 2; j++) {
                        h ^= u[j];
                        h *= 1099511628211ull;
                    }
                }
        printf("%d %d %016llx\n", f, n, (unsigned long long)h);
    }
    return 0;
}
