# Moving the voice codecs to a newer mbelib-neo

The C codec helpers and the Rust plug-ins are pinned to mbelib-neo commit `a3c7bbda` (2.6.2 plus two commits,
20 October 2026). This page lists what a move to a newer mbelib-neo would take and what it would bring. It is not
planned yet.

## Why this came up

mbelib-neo `a3c7bbda` builds its FFT from PFFFT commit `77a7ecda` of `github.com/arancormonk/pffft`. In December 2026
that repository went away. Its author now keeps the library as **pffft-neo** (`github.com/arancormonk/pffft-neo`), a
new repository with a separate history (first commit 22 November 2026). None of its commits has the same source
files as `77a7ecda`, so the pinned commit can no longer be downloaded. Our reading, not confirmed by the author:
pffft-neo is a rewrite and relicensing of their fork as a project of its own, and the old fork was removed.

For now the helpers fetch the exact files of `77a7ecda` from a mirror, `github.com/ruslanjan/pffft` (commit
`b5962658`; its tree `56d27654` is identical to the tree of `77a7ecda`, and the helpers check the tree). Nothing else
changed: the C plug-ins built this way give the same PCM as before.

## What a newer mbelib-neo brings

On 7 December 2026 the newest commit is `2c67e241` (2.6.15 plus 3 commits), 88 commits after our pin. It embeds
pffft-neo (`fd97fd63`), so it builds without the mirror. Most of those commits change how the decoders sound, to
match DVSI's own decoders more closely:

- **AMBE+2 (DMR, NXDN, dPMR, P25 phase 2):** silence frames, mutes, lost frames and tones handled as DVSI does;
  V/UV rows 13 to 31 (rate-33 pulsed state, decoding on 56 bands); gain capped at 13; DVSI's fixed high-pass over time
  on the rate-33 output; output rounded to the nearest 16-bit value.
- **AMBE (D-STAR):** gain levels, the mid-frame model, pulse trains after tones, adaptive smoothing.
- **IMBE (P25 phase 1):** DVSI's grid pitch, mid-frame pulse train, quiet-frame level, call-progress tones,
  rounding.
- **All MBE codecs:** DVSI's phase source, a 75 Hz third-order high-pass and an adaptive low cut, a new
  `src/core/mbe_subframe.c` (about 3,000 lines).
- **TETRA:** no change in `src/tetra`.

In size: 37 files under `src/` changed, about 12,900 lines added and 650 removed.

## What it would take

1. **C helpers:** a new `PIN_COMMIT` / `$PinCommit` in the three helpers (`tools/codec-builder/build-codecs.sh`,
   `tools/codec-builder/build-codecs.ps1`, `rusty-air-sdr/tools/codecs/build-codecs.ps1`). The PFFFT mirror code
   would then do nothing (it acts only when mbelib-neo pins `77a7ecda`) and could be removed later. Check that
   the C wrapper (`rusty_air_sdr_codec_wrapper.c`) still matches the public API.
2. **Rust plug-ins (rusty-air-sdr-codecs):** the AMBE+2 port (and later AMBE, IMBE, YSF) follows the C code
   line by line, so every decoder change above has to be ported again: about 4,000 lines of new decoder logic
   in `ambe3600x2450.c`, `mbe_subframe.c`, `mbelib.c` and `mbe_adaptive.h` for AMBE+2 alone. TETRA stays as it is.
3. **FFT:** the Rust FFT is a port of PFFFT's scalar path at `77a7ecda`. pffft-neo may have changed that path:
   compare it, and port it again if the numbers differ.
4. **Checks again:** the C oracle (scalar, `-ffp-contract=off`) built at the new pin, and the same sample-for-sample
   comparisons: synthetic frames (seeds 1 to 5), the real DMR frame dumps, CI on Linux, Windows (MINGW64) and
   macOS. The pinned hashes in the codec repo change.
5. **Users:** voice will sound slightly different after the upgrade (closer to a DVSI radio). The C and Rust options
   must move together, so that switching with `--use c` / `--use rust` still compares like with like.

## Options

- **Stay on `a3c7bbda` with the PFFFT mirror** (now). No work, no sound change. The risk is that the mirror is
  our own copy: keep it.
- **Move both C and Rust to the newest mbelib-neo.** Better sound by DVSI's measure, no mirror. The cost is the
  re-port and re-check above, one codec at a time, starting with AMBE+2 (the one most used).
- **Move only the C helpers.** Quick, but the Rust and C plug-ins would then sound different, and switching
  between them would no longer be a like-for-like fallback. Not recommended.
