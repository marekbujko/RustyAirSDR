<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
<!-- Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors -->

# AAC test streams of `tests/aac.rs`

Made for these tests from a synthetic signal (tones, a sweep, noise bursts and clicks, written by a script; no
recording of anyone), encoded with fdkaac 1.0.0 on Fraunhofer FDK AAC 2.0.3 (used only as an encoder here, nothing of
it is in this repository):

| File | Encoder settings | Content |
|---|---|---|
| `he_v1_stereo_48k.loas` | `-p 5 -f 10 -b 64000` | HE-AAC (SBR), stereo, 48 kHz, LATM in LOAS, 1.2 s |
| `he_v1_mono_48k.adts` | `-p 5 -f 2 -b 32000` | HE-AAC, mono (implicit PS: decoded as stereo, as FFmpeg does), ADTS, 1.2 s |
| `he_v2_48k.adts` | `-p 29 -f 2 -b 32000` | HE-AAC v2 (SBR + Parametric Stereo), ADTS, 1.2 s |
| `lc_5ch1_48k.loas` | `-p 2 -f 10 -b 192000` | AAC-LC 5.1, LATM in LOAS, 0.6 s |

Each `.rms` file is the RMS of each 2048-sample block of FFmpeg 6.1.1's decode of the stream (`ffmpeg -i <file> -f
f32le`), after the player's down-mix to stereo (5.1: L = (FL + 0.707 C) x 0.7, R likewise). The larger set of 60
streams and the sample-by-sample comparison with FFmpeg and FAAD2 are in the rusty-air-sdr-codecs repository
(`tools/aac-compare`).
