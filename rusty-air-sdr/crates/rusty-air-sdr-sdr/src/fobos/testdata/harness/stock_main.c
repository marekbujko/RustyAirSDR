// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Test harness: runs RigExpert's libfobos on a fake libusb (see ../../tests.rs).
#include "fobos.c" // build with -I<libfobos>/fobos
extern FILE *LOG; extern const char *HW;
static uint32_t lcg = 12345;
static uint16_t rnd(void){ lcg = lcg*1103515245u + 12345u; return (lcg >> 8) & 0xffff; }
int main(int argc, char **argv){
  LOG = stdout; if (argc > 1) HW = argv[1];
  struct fobos_dev_t *d = 0;
  printf("# open\n"); fobos_rx_open(&d, 0);
  printf("# rate 8e6\n"); fobos_rx_set_samplerate(d, 8e6, 0);
  double fs[] = {100e6, 433.92e6, 1090e6, 2250e6, 2400e6, 2600e6, 3050e6, 3150e6, 3300e6, 3500e6, 3800e6, 4400e6, 5800e6, 6900e6};
  for (int i=0;i<14;i++){ double a=0; printf("# freq %.0f\n", fs[i]); fobos_rx_set_frequency(d, fs[i], &a); printf("# actual %.3f\n", a); }
  printf("# gain 2 10\n"); fobos_rx_set_lna_gain(d,2); fobos_rx_set_vga_gain(d,10);
  printf("# rate 40e6\n"); fobos_rx_set_samplerate(d, 40e6, 0);
  printf("# direct 1\n"); fobos_rx_set_direct_sampling(d,1);
  printf("# direct 0\n"); fobos_rx_set_direct_sampling(d,0);
  printf("# clock 1\n"); fobos_rx_set_clk_source(d,1);
  printf("# close\n");
  // the conversion, on a copy of the state before close
  struct fobos_dev_t c = *d;
  fobos_rx_close(d);
  printf("# convert\n");
  c.rx_frequency_band = 0; c.rx_swap_iq = 1; c.rx_direct_sampling = 0;
  int n = 4096; int16_t *raw = malloc(n*4); float *out = malloc(n*8);
  for (int blk=0; blk<6; blk++){
    for (int i=0;i<2*n;i++){ uint16_t r = rnd(); raw[i] = (int16_t)((i&1) ? (8192 + ((r & 0x0fff) - 2048)) : (8192 + (((r>>4) & 0x07ff) - 1024))) | (r & 0xc000); }
    if (blk==4){ c.rx_direct_sampling = 1; }
    if (blk==5){ c.rx_direct_sampling = 0; c.rx_swap_iq = 0; }
    fobos_rx_convert_samples(&c, raw, n*4, out);
    for (int i=0;i<2*n;i+=331) printf("%d %d %.9g\n", blk, i, out[i]);
  }
  return 0;
}
