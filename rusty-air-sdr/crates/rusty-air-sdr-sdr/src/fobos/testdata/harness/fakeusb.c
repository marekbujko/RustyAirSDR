// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
// Test harness: runs RigExpert's libfobos on a fake libusb (see ../../tests.rs).
// fake libusb: one device, logs control transfers
#include <libusb.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
FILE *LOG = 0; int BCD = 0; const char *HW = "3.0.0";
static int dummy_dev, dummy_h;
int libusb_init(libusb_context **c){ *c=(libusb_context*)1; return 0; }
void libusb_exit(libusb_context *c){}
ssize_t libusb_get_device_list(libusb_context *c, libusb_device ***l){ *l = malloc(2*sizeof(void*)); (*l)[0]=(libusb_device*)&dummy_dev; (*l)[1]=0; return 1; }
void libusb_free_device_list(libusb_device **l, int u){ free(l); }
int libusb_get_device_descriptor(libusb_device *d, struct libusb_device_descriptor *dd){ memset(dd,0,sizeof *dd); dd->idVendor=0x16d0; dd->idProduct=0x132e; dd->bcdDevice= getenv("FAKE_BCD") ? 0x0101 : BCD; dd->iSerialNumber=3; return 0; }
int libusb_open(libusb_device *d, libusb_device_handle **h){ *h=(libusb_device_handle*)&dummy_h; return 0; }
void libusb_close(libusb_device_handle *h){}
int libusb_claim_interface(libusb_device_handle *h, int i){ return 0; }
int libusb_get_string_descriptor_ascii(libusb_device_handle *h, uint8_t i, unsigned char *d, int l){ strcpy((char*)d,"0000ABCD1234"); return 12; }
int libusb_control_transfer(libusb_device_handle *h, uint8_t rt, uint8_t req, uint16_t v, uint16_t ix, unsigned char *data, uint16_t len, unsigned int to){
  int in = rt & 0x80; if (!LOG) LOG = stderr;
  if (in) {
    const char *s = v==0 ? HW : v==1 ? "3.1.0" : "b1";
    memset(data,0,len); strncpy((char*)data,s,len);
    fprintf(LOG,"in %02x %04x %04x %d\n", req, v, ix, len);
    return len;
  }
  fprintf(LOG,"out %02x %04x %04x", req, v, ix);
  for (int i=0;i<len;i++) fprintf(LOG," %02x", data[i]);
  fprintf(LOG,"\n");
  return len;
}
// unused stream functions
struct libusb_transfer *libusb_alloc_transfer(int n){ return calloc(1,sizeof(struct libusb_transfer)); }
void libusb_free_transfer(struct libusb_transfer *t){ free(t); }
#include <unistd.h>
static struct libusb_transfer *Q[256]; static int QN = 0; static int CANCEL[256];
int libusb_submit_transfer(struct libusb_transfer *t){ if (!getenv("FAKE_STREAM")) return -1; Q[QN]=t; CANCEL[QN]=0; QN++; return 0; }
int libusb_cancel_transfer(struct libusb_transfer *t){ for (int i=0;i<QN;i++) if (Q[i]==t) CANCEL[i]=1; return 0; }
static double PH = 0;
int libusb_handle_events_timeout_completed(libusb_context *c, struct timeval *tv, int *done){
  usleep(2000);
  if (QN == 0) return 0;
  struct libusb_transfer *t = Q[0]; int cancelled = CANCEL[0];
  for (int i=1;i<QN;i++){ Q[i-1]=Q[i]; CANCEL[i-1]=CANCEL[i]; } QN--;
  if (cancelled) { t->status = LIBUSB_TRANSFER_CANCELLED; t->actual_length = 0; }
  else { int16_t *w = (int16_t*)t->buffer; for (int i=0;i<t->length/4;i++){ PH += 0.1; w[2*i] = 8192 + (int)(4000*__builtin_sin(PH)); w[2*i+1] = 8192 + (int)(4000*__builtin_cos(PH)); }
         t->status = LIBUSB_TRANSFER_COMPLETED; t->actual_length = t->length; }
  t->callback(t);
  return 0;
}
const char *libusb_error_name(int e){ return "x"; }
int libusb_bulk_transfer(libusb_device_handle *h, unsigned char ep, unsigned char *d, int l, int *a, unsigned int t){ return -1; }
int libusb_release_interface(libusb_device_handle *h, int i){ return 0; }
int libusb_reset_device(libusb_device_handle *h){ return 0; }
int libusb_dev_mem_free(libusb_device_handle *h, unsigned char *b, size_t l){ return 0; }
unsigned char *libusb_dev_mem_alloc(libusb_device_handle *h, size_t l){ return 0; }
