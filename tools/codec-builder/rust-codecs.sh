# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors
# shellcheck shell=bash

# Part of build-codecs.sh (it reads this file): the Rust codec plug-ins, an option beside the C ones.
#   --rust        also build the Rust plug-ins (rusty-air-sdr-codecs: ports of mbelib-neo, GPL-2.0-or-later, of the
#                 aeroambe plug-in with libaeroambe's mbelib, GPL-3.0-or-later, of osmo-ir77's Iridium vocoder,
#                 AGPL-3.0-or-later, and of OnAir's TETRAPOL decoder, GPL-3.0-or-later) for the
#                 chosen ids that have one, and make them the ones the app loads. The C plug-ins are built as before.
#                 Both are kept: <codecs folder>/c/ and <codecs folder>/rust/ (the app does not look in these folders).
#   --use c|rust  build nothing: copy the C or the Rust plug-ins of the chosen ids from c/ or rust/ into the codecs
#                 folder, so the app loads those. Use it to go back to the C plug-ins if a Rust one sounds wrong.
# The Rust plug-ins have the same file name and C interface as the C ones, so the app needs no setting for them.
# The main script sets: WORK OUTDIR EXT DONE ARG_RUST, and the function die.

RUST_URL="https://github.com/ruslanjan/rusty-air-sdr-codecs"
RUST_PIN="2f4f454875b7989567e582e33e57181ba4dacbfa"   # GPL-2.0-or-later (aeroambe, tetrapol GPL-3.0-or-later, iridium AGPL-3.0-or-later)
RUST_IDS="ambe2 tetra ysf imbe ambe aeroambe iridium tetrapol"   # ids that have a Rust plug-in at RUST_PIN; the others stay C

# Ids of the list in $1 that have a Rust plug-in.
rust_ids_of() {
  local id out=""
  for id in $1; do case " $RUST_IDS " in *" $id "*) out="$out $id" ;; esac; done
  echo "$out"
}

rust_notice() {   # $1 = the chosen ids that have a Rust plug-in
  echo " - Rust:$1: the script will also download rusty-air-sdr-codecs from $RUST_URL"
  echo "   at commit $RUST_PIN (GPL-2.0-or-later, aeroambe and tetrapol GPL-3.0-or-later, iridium AGPL-3.0-or-later; the tetra"
  echo "   codebooks are ETSI data under their own terms)"
  echo "   and build it with cargo. The Rust plug-ins become the ones"
  echo "   the app loads; the C ones stay in $OUTDIR/c (go back with: --use c --ids \"$1\")."
}

# Keeps a copy of a freshly built C plug-in in c/, so that --use c can bring it back.
rust_keep_c() {   # $1 = id
  local f="$OUTDIR/rusty-air-sdr-codec-$1.$EXT"
  [ -f "$f" ] || return 0
  mkdir -p "$OUTDIR/c" && cp "$f" "$OUTDIR/c/"
}

# Builds the Rust plug-ins of the ids in $1 into rust/ and installs them into the codecs folder.
rust_build() {
  local ids="$1" id lib
  [ -n "$ids" ] || return 0
  echo "Fetching rusty-air-sdr-codecs source ..."
  git clone --quiet "$RUST_URL" "$WORK/rust-src" || { echo "  download failed: the Rust plug-ins were not built"; return 0; }
  git -C "$WORK/rust-src" checkout --quiet "$RUST_PIN" || die "Rust codecs: pinned commit not found"
  [ "$(git -C "$WORK/rust-src" rev-parse HEAD)" = "$RUST_PIN" ] || die "Rust codecs: commit check failed"
  mkdir -p "$OUTDIR/rust"
  for id in $ids; do
    echo "Building Rust plug-in $id ..."
    if (cd "$WORK/rust-src" && cargo build --quiet --release --locked -p "rusty-air-sdr-codec-$id") >"$WORK/cargo-$id.log" 2>&1; then
      lib="$WORK/rust-src/target/release/librusty_air_sdr_codec_$id.$EXT"
      [ -f "$lib" ] || { echo "  Rust plug-in $id: $lib not found"; continue; }
      cp "$lib" "$OUTDIR/rust/rusty-air-sdr-codec-$id.$EXT" && cp "$lib" "$OUTDIR/rusty-air-sdr-codec-$id.$EXT" \
        && echo "  $id: the app now loads the Rust plug-in" && DONE="$DONE $id(rust)"
    else
      tail -n 20 "$WORK/cargo-$id.log"; echo "  Rust plug-in $id failed (see above); the C plug-in stays in use"
    fi
  done
}

# --use c|rust: copy the chosen variant of each id into the codecs folder. Builds and downloads nothing.
rust_use() {   # $1 = c or rust, $2 = ids
  local variant="$1" id f n=0
  case "$variant" in c|rust) ;; *) die "--use takes c or rust" ;; esac
  for id in $2; do
    f="$OUTDIR/$variant/rusty-air-sdr-codec-$id.$EXT"
    if [ -f "$f" ]; then
      cp "$f" "$OUTDIR/" || die "cannot copy $f (is the app running? close it or press Rescan afterwards)"
      echo "  $id: $variant plug-in in use"; n=$((n + 1))
    elif [ "$variant" = rust ] && [ -z "$(rust_ids_of "$id")" ]; then
      echo "  $id: has no Rust version yet, stays as it is"
    else
      echo "  $id: no $variant plug-in in $OUTDIR/$variant (build it first, with --rust for the Rust one)"
    fi
  done
  [ "$n" -gt 0 ] || die "nothing was switched"
  echo "Next: open RustyAirSDR, Help > Voice codecs, press Rescan."
}
