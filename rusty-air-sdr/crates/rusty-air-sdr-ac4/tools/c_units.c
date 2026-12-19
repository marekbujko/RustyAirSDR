/* SPDX-License-Identifier: Apache-2.0 */
/* Access units of an AC-4 file (sync frames, MPEG-TS or MP4) as read by
   libac4dec's ac4in_read: per frame a uint32 little-endian length (0 = a
   lost or CRC-failed frame) and the frame's bytes.
   cc -O2 -I<libac4dec>/c/include c_units.c <libac4dec>/c/libac4dec.a -lm */
#include <stdio.h>
#include <stdlib.h>
#include "ac4dec_input.h"

int main(int argc, char **argv)
{
    FILE *f;
    long n, i, sz;
    uint8_t *d;
    ac4in_frame *fr = NULL;
    ac4in_info info;
    if (argc < 3) {
        fprintf(stderr, "usage: c_units IN OUT.units\n");
        return 2;
    }
    f = fopen(argv[1], "rb");
    if (!f)
        return 1;
    fseek(f, 0, SEEK_END);
    sz = ftell(f);
    fseek(f, 0, SEEK_SET);
    d = malloc((size_t)sz + 1);
    if (fread(d, 1, (size_t)sz, f) != (size_t)sz)
        return 1;
    fclose(f);
    n = ac4in_read(d, (size_t)sz, &fr, &info);
    if (n < 0) {
        fprintf(stderr, "not AC-4\n");
        return 1;
    }
    f = fopen(argv[2], "wb");
    for (i = 0; i < n; i++) {
        uint32_t l = (uint32_t)fr[i].len;
        uint8_t h[4] = { l & 255, (l >> 8) & 255, (l >> 16) & 255, l >> 24 };
        fwrite(h, 1, 4, f);
        if (l)
            fwrite(fr[i].p, 1, l, f);
    }
    fclose(f);
    fprintf(stderr, "%ld frames\n", n);
    return 0;
}
