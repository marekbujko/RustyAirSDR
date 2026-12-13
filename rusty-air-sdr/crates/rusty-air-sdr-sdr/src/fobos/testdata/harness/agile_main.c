// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Test harness: runs RigExpert's libfobos on a fake libusb (see ../../tests.rs).
#include "fobos_sdr.c" // build with -I<libfobos-sdr-agile>/fobos
extern FILE *LOG; extern int BCD; extern const char *HW;
static uint32_t lcg = 777;
static uint16_t rnd(void){ lcg = lcg*1103515245u + 12345u; return (lcg >> 8) & 0xffff; }
int main(int argc, char **argv){
  LOG = stdout; BCD = 0x0101;
  struct fobos_sdr_dev_t *d = 0;
  printf("# open\n"); fobos_sdr_open(&d, 0);
  printf("# rate 8e6\n"); fobos_sdr_set_samplerate(d, 8e6);
  printf("# freq 433920000\n"); fobos_sdr_set_frequency(d, 433.92e6);
  printf("# gain 2 10\n"); fobos_sdr_set_lna_gain(d,2); fobos_sdr_set_vga_gain(d,10);
  printf("# direct 1\n"); fobos_sdr_set_direct_sampling(d,1);
  printf("# direct 0\n"); fobos_sdr_set_direct_sampling(d,0);
  printf("# clock 1\n"); fobos_sdr_set_clk_source(d,1);
  struct fobos_sdr_dev_t c = *d;
  printf("# close\n"); fobos_sdr_close(d);
  printf("# convert\n");
  int bytes = 4*0x4000; int16_t *raw = malloc(bytes); float *out = malloc(bytes*2);
  for (int blk=0; blk<6; blk++){
    for (int i=0;i<bytes/2;i++){ uint16_t r = rnd(); raw[i] = (int16_t)(8192 + ((r & 0x0fff) - 2048)) & 0x3fff; }
    uint16_t fl = blk==1 ? 0x8000 : blk==2 ? 0x4000 : blk==3 ? 0xC000 : 0;
    raw[0] |= fl; raw[1] |= fl;
    c.rx_direct_sampling = blk==4;
    fobos_sdr_convert_all(&c, (unsigned char*)raw, bytes, out);
    for (int i=0;i<bytes/2;i+=331) printf("%d %d %.9g\n", blk, i, out[i]);
  }
  return 0;
}
