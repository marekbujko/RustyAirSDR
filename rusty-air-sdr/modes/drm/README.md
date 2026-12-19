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
Stereo (`aacdec/tests_stereo.rs`): no DRM stereo recording is at hand, so `aacdec/lc2drm.rs` (test only) turns fdk-aac
2.0.3 AAC-LC stereo access units (1024 frame, no band above the last 960 band, so also valid 960 blocks) into DRM
frames, every Huffman codeword a priority codeword. 12, 24 and 48 kHz excerpts with long and short windows, M/S (mask
and all bands), intensity stereo, TNS and VCB11 are within 1 LSB (RMS <= 0.29) of the patched FAAD2; 24 kHz + SBR
(HE-AAC stereo, coupled and independent SBR channel pairs) decodes with good SBR data in every frame; damaged stereo
frames with a CRC made to fit never panic. The material is made by the codecs repo's `tools/drm-aac-compare/stereo.sh`.

Checked by hand against FAAD2 2.11.2 (DRM build, float) and fdk-aac 2.0.3 (an outside tool) on 10 Dream and
sigidwiki recordings (tools and frame dumps: `examples/drm_frames.rs`, `examples/drm_aac_pcm.rs`):

* Core (no SBR): at most 0.017 LSB from FAAD2 on five streams, one of them damaged. FAAD2 2.11.2 leaves out the
  de-interleave of short-window spectra after Huffman codeword reordering, which fdk-aac does; with it both agree
  (fdk-aac within 2 LSB, it is fixed point). The FAAD2 reference has that fix as a patch.
* Core: FFmpeg 6.1.1 decoding the AAC-LC stream written here (a third decoder) is within 0.008 LSB of ours on the
  four clean mono streams.
* SBR: the SBR data read equals FAAD2's on every frame both take. fdk-aac decodes the AAC-LC + SBR stream written
  here to the very same samples as it decodes the DRM frames, so what is left is `rusty_aac`'s SBR against the
  others': below each stream's crossover (one QMF band under k0) within 1 LSB of FAAD2 (Deutsche Welle 0.88,
  RTL 0.35, cvc 0.52); in the SBR band the three decoders differ in noise phase, not level (band energies equal on
  average, 99.9 % of frame x band cells within 1 dB of fdk-aac on Deutsche Welle). On RTL the long-term SBR level
  from 4.5 to 12 kHz is 0.16 to 0.20 dB above fdk-aac's and FAAD2's (which agree); 60 % of its cells within 1 dB is
  what different noise in the SBR band gives. Where FAAD2 restarts SBR after a header (the comparison mode
  `--faad-sbr`, after damaged SBR data) its first frames differ below the crossover too (Deutschlandradio, one run).
* Stereo (synthetic frames, see Tests): within 0.18 LSB of FAAD2 at 12, 24 and 48 kHz; fdk-aac within 2.5 LSB (fixed
  point; it alone differs at one frame, the encoder's last). Three differences in the stereo path found with fuzzed
  frames are now as FAAD2: a set LTP bit in the first channel refuses the frame; with M/S in all bands
  (`ms_mask_present` 2) intensity bands are not inverted (ISO/IEC 14496-3; `rusty_aac` inverts them, so it gets a
  mask); intensity bands in the left channel are silent and still take M/S. Intensity positions are clamped to
  -120..=100 (FAAD2 clamps to +-120, `rusty_aac` refuses past 100; past 100 is silent either way). Stereo + SBR: SBR
  data equal to FAAD2's, below the crossover within 0.28 LSB, 97 % of SBR band cells within 1 dB of FAAD2. fdk-aac
  reads the 1024 encoder's SBR time grids with DRM's 15 slots differently, so it is no reference for these frames.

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
