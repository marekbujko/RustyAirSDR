/* SPDX-License-Identifier: Apache-2.0 */
/* libac4dec over an access-unit file (c_units.c format), for comparing
   the Rust port (examples/ac4_pcm.rs writes the same format).
   Output per frame: int32 status, int64 index, int32 sequence_counter,
   iframe, seq_jump, n_channels, n_samples, sample_rate, char reason[32],
   then n_channels x n_samples f64 (planar).
   Options: element= layout= channels= lookahead= presentation= language=
   target= drc= de= substream= assoc= ch_mode= present= stereo_dmx=
   internal no_guard loudness no_mix ajoc_core
   cc -O2 -ffp-contract=off -I<libac4dec>/c/include c_pcm.c
      <libac4dec>/c/libac4dec.a -lm */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "ac4dec.h"

static void put(FILE *o, const ac4dec_frame *fr)
{
    int32_t v[8];
    int64_t ix = fr->index;
    char r[32];
    int c;
    v[0] = fr->status;
    fwrite(v, 4, 1, o);
    fwrite(&ix, 8, 1, o);
    v[0] = fr->sequence_counter;
    v[1] = fr->iframe;
    v[2] = fr->seq_jump;
    v[3] = fr->n_channels;
    v[4] = fr->n_samples;
    v[5] = fr->sample_rate;
    fwrite(v, 4, 6, o);
    memset(r, 0, sizeof(r));
    if (fr->reason)
        strncpy(r, fr->reason, 31);
    fwrite(r, 1, 32, o);
    for (c = 0; c < fr->n_channels; c++)
        fwrite(fr->pcm[c], 8, (size_t)fr->n_samples, o);
}

int main(int argc, char **argv)
{
    ac4dec_config c;
    ac4dec *d;
    ac4dec_frame fr;
    FILE *in, *o;
    int i;
    uint8_t *buf = malloc(70000);
    memset(&c, 0, sizeof(c));
    if (argc < 3) {
        fprintf(stderr, "usage: c_pcm IN.units OUT [opt=val ...]\n");
        return 2;
    }
    for (i = 3; i < argc; i++) {
        const char *a = argv[i], *v = strchr(a, '=');
        v = v ? v + 1 : "";
#define OPT(n) (!strncmp(a, n "=", strlen(n) + 1))
        if (OPT("element")) c.element = atoi(v);
        else if (OPT("layout")) c.layout = atoi(v);
        else if (OPT("channels")) c.channels = atoi(v);
        else if (OPT("lookahead")) c.lookahead = atoi(v);
        else if (OPT("presentation")) c.presentation = atoi(v);
        else if (OPT("language")) strncpy(c.language, v, 15);
        else if (OPT("target")) c.target_level = atof(v);
        else if (OPT("drc")) c.drc = atoi(v);
        else if (OPT("de")) c.de_level = atof(v);
        else if (OPT("substream")) c.substream = atoi(v);
        else if (OPT("assoc")) c.assoc_gain = atof(v);
        else if (OPT("ch_mode")) c.ch_mode = atoi(v);
        else if (OPT("present")) c.present = atoi(v);
        else if (OPT("stereo_dmx")) c.stereo_dmx = atoi(v);
        else if (!strcmp(a, "internal")) c.internal_rate = 1;
        else if (!strcmp(a, "no_guard")) c.no_guard = 1;
        else if (!strcmp(a, "loudness")) c.loudness = 1;
        else if (!strcmp(a, "no_mix")) c.no_mix = 1;
        else if (!strcmp(a, "ajoc_core")) c.ajoc_core = 1;
        else {
            fprintf(stderr, "unknown option %s\n", a);
            return 2;
        }
    }
    d = ac4dec_open(&c);
    if (!d) {
        fprintf(stderr, "bad config\n");
        return 2;
    }
    in = fopen(argv[1], "rb");
    o = fopen(argv[2], "wb");
    if (!in || !o)
        return 1;
    for (;;) {
        uint8_t h[4];
        uint32_t l;
        if (fread(h, 1, 4, in) != 4)
            break;
        l = h[0] | (h[1] << 8) | (h[2] << 16) | ((uint32_t)h[3] << 24);
        if (l > 65537 || fread(buf, 1, l, in) != l)
            break;
        if (ac4dec_decode_frame(d, l ? buf : NULL, l, &fr))
            put(o, &fr);
    }
    while (ac4dec_flush(d, &fr))
        put(o, &fr);
    fclose(o);
    ac4dec_close(d);
    return 0;
}
