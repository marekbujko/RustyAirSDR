<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<!-- Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors -->
# rusty-air-sdr-mode-drm: Digital Radio Mondiale (DRM30 and DRM+)

Port of the C++ row DRM (`core/src/drm`, group "Broadcast Radio"), mode id `drm`. One receiver handles both DRM30
(robustness modes A-D, 4.5-20 kHz) and DRM+ (mode E, 100 kHz). Input is complex baseband at 192 kHz with the DRM
signal centred at 0 Hz; the DRM30 lane is decimated by 4 to 48 kHz, the DRM+ lane runs at 192 kHz.

## What it does

* **Acquisition**: guard-interval correlation for every robustness mode (A-D on the 48 kHz lane, E on the 192 kHz
  lane), whole-carrier frequency offset from the frequency reference tones (A-D) or the gain-reference power
  pattern (E), frame sync from the time-reference cells. Searches run on a fixed absolute sample grid and input is
  processed in fixed 4800-sample chunks, so the decodes do not depend on the caller's block size.
* **Tracking and channel estimation**: gain references with linear time interpolation and windowed-sinc frequency
  interpolation, timing tracking from the pilots, fine frequency loop.
* **FAC** (CRC-8): mode, occupancy, interleaving, MSC/SDC modes, services and service ids, confirmed before a
  configuration change is accepted.
* **SDC** (CRC-16, with combining of repeated SDC blocks): multiplex description, labels, language and country,
  audio and application info, time.
* **MSC**: multilevel coding (4/16/64-QAM, all protection levels, rates from tables 27/28 with tail puncturing),
  own soft Viterbi for the K=7 rate-1/6 mother code with iterative MLC decoding, bit and cell interleaving, short
  and long time interleaving, energy dispersal.
* **Audio super frames**: AAC (border header) and xHE-AAC (frame directory, CRC per access unit) are split into
  audio frames; their metadata (size, CRC state) is reported.
* **AAC sound** (`aacdec`, `sound.rs`): the DRM frame (ER AAC with the 960 transform, VCB11 and Huffman codeword
  reordering, CRC-8) is read and written again as an AAC-LC block with its SBR data (read backwards, own CRC-8) in a
  fill element, which `rusty_aac` (the DAB+ and TV decoder) decodes; out at 48 kHz stereo. 12, 24 and 48 kHz, mono,
  stereo, with or without SBR. A bad frame is refused and the decoder starts again from silence (as FAAD2); the
  sound fades out the last good frame and then keeps its time with silence, also over lost super frames. Bad SBR
  data only costs that frame its SBR (as fdk-aac; FAAD2 waits for the next SBR header). DRM parametric stereo (SBR
  extension 0) is read but not reconstructed: such services play in mono and the status says so. MPEG parametric
  stereo (extension 2) goes to `rusty_aac`. xHE-AAC is not decoded. `er.rs`, `sbr.rs` and `sbr_tables.rs` are
  ported from FAAD2 2.11.2 and stay GPL-2.0-or-later with FAAD2's notice.
* **Text messages** -> `TextOut` channel `text` and a `Decode`.
* **Packet mode data** (CRC-16, continuity) -> MOT (header and directory mode, via `rusty_air_sdr_dab::mot`) -> MOT
  slideshow PNG/JPEG -> `ImageOut` (`slide{n}`); Journaline and TPEG are identified and counted.
* Services table (`drm-services`) and multiplex table (`drm-multiplex`), a status line and a `service` parameter.

Generator (`txgen.rs`, the C++ has one): builds FAC, SDC (label, language, country, time, app info), MSC with AAC
or xHE-AAC pattern frames, text messages and a two-slide PNG MOT slideshow, OFDM for modes A-E, with noise, carrier
offset and sample-rate offset.

## Tests (`cargo test --release -p rusty-air-sdr-mode-drm`, about 12 s)

AAC sound (`aacdec/tests.rs`, frames from the Dream sample recordings in `tests/data`): 16 Radio Netherlands frames
(12 kHz, long and grouped short windows) within 1 LSB (RMS <= 0.29) of FAAD2 2.11.2 with DRM support and the
short-window fix below; 40 Deutsche Welle frames (24 kHz + SBR) read with their SBR data; a bad CRC refused; 150
rounds of damaged frames (bit flips, cuts, random bytes) never panic and give finite sound; concealment keeps time.

Checked by hand against FAAD2 2.11.2 (DRM build, float) and fdk-aac 2.0.3 (an outside tool) on 10 Dream and
sigidwiki recordings (tools and frame dumps: `examples/drm_frames.rs`, `examples/drm_aac_pcm.rs`):

* Core (no SBR): at most 0.017 LSB from FAAD2 on five streams, one of them damaged. FAAD2 2.11.2 leaves out the
  de-interleave of short-window spectra after Huffman codeword reordering, which fdk-aac does; with it both agree
  (fdk-aac within 2 LSB, it is fixed point). The FAAD2 reference has that fix as a patch.
* SBR: the SBR data read equals FAAD2's on every frame both take. fdk-aac decodes the AAC-LC + SBR stream written
  here to the very same samples as it decodes the DRM frames, so what is left is `rusty_aac`'s SBR against the
  others': below 4 kHz within 1 LSB of FAAD2; in the SBR band the three decoders differ in noise phase, not level
  (band energies equal on average, 99.9 % of frame x band cells within 1 dB of fdk-aac on Deutsche Welle).

Generator -> noise (deterministic PRNG) -> receiver; every test checks the label, the text message, the slides
(exact pixels) and that each audio frame matches the transmitted pattern exactly.

* Mode B 64-QAM clean and at 20 dB with long interleaving; modes A (two occupancies), C and D at 25 dB; mode E at 20 dB.
* 16-QAM MSC with 4-QAM SDC at 15 dB; xHE-AAC frames pass their CRC (modes B and E).
* Offsets: +37 Hz, -1234.5 Hz, +250 Hz with +40 ppm, -60 ppm (mode B); 3 kHz with 30 ppm (mode E).
* Block sizes 1, 37 and 4096 give the same decodes; random, NaN, empty input and wrong mode parameters do not panic.
* Thresholds (no frame lost, SNR in the nominal bandwidth): B 64-QAM 18 dB, B 16-QAM with 4-QAM SDC 10 dB,
  E 16-QAM 10 dB, E 4-QAM 6 dB. Sweep (`snr_sweep`, ignored): B 64-QAM fails at 14 dB, 16 dB loses 10/150 frames;
  B SDC in 16-QAM fails at 8 dB; E 16-QAM at 8 dB loses 5 frames.
* MLC round trip at every rate, text and super-frame builders, xHE packer/parser round trip.

## Differences from the C++

* Acquisition searches run on a fixed sample grid and input is processed in fixed chunks, so decodes are the same
  for any block size.
* The generator refuses xHE-AAC configurations whose super frame would overflow the 12-bit frame directory.

## Not ported

* **Audio sound**: DRM parametric stereo is played in mono; xHE-AAC (USAC) is not decoded (a later codec). The
  "Audio frames ok / bad" counts are the super frame split; the decoder's own counts (CRC-8 checked) are in the
  "Sound" row.
* Journaline object decoding (only identified by application id), TPEG decoding (only counted), stream-mode data.
* Receiver refinements of the C++: Wiener time filtering, common phase error correction, fade hold, separate SRO
  corrector, mirrored-spectrum search, background resync, channel impulse response plots, AFS.
* SDC entities 2, 3, 4, 6, 7, 14 (alternative frequencies, schedules, region) are skipped; hierarchical modulation.
* Generator: Annex B fading channel simulation, data services in mode E, a real AAC encoder (pattern frames only).
* `rusty_air_sdr_fec`'s Viterbi is rate 1/2 only, so the crate has its own rate-1/6 decoder.
