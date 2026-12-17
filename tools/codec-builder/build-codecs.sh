#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

# RustyAirSDR voice codec build helper for macOS and Linux.
# Run it yourself:  bash tools/codec-builder/build-codecs.sh
# It asks which plug-ins you want, shows a patent/licence notice, and fetches the upstream source ONLY after you type "yes".
# RustyAirSDR (the app and the project) hosts and ships no codec binary and no codec source. See docs/CODECS-BUILD-HELPER.md.
set -u

REPO_URL="https://github.com/arancormonk/mbelib-neo"
# Pinned upstream commit (mbelib-neo 2.6.2, GPL-2.0-or-later). The script refuses to build any other commit.
PIN_COMMIT="a3c7bbdae9eb21cbfab57006c1a5daca7bdcba7f"
# PFFFT, which mbelib-neo needs. Its build downloads commit 77a7ecda from arancormonk/pffft, which was renamed
# pffft-neo with a new history in December 2026, so that commit is gone. The mirror has a commit with the same
# tree (the same files); docs/CODECS.md, "Where the source comes from".
PFFFT_PIN="77a7ecda1f58f041168636c99be3e6e968d984d7"
PFFFT_URL="https://github.com/ruslanjan/pffft"
PFFFT_COMMIT="b59626585a4e1e5f40cbfdfdead545eb3d7d8023"
PFFFT_TREE="56d27654d291daace894cd9ec2a1205f6f7b5ce9"

# Non-interactive use (you have read the notice below and accept it):
#   bash build-codecs.sh --ids all --yes [--src <mbelib-neo source dir you already downloaded>] [--out <codecs folder>]
# For OnAir in the browser (test.on-air.dev):  --web  builds WebAssembly plug-ins (rusty-air-sdr-codec-<id>.wasm) with Emscripten (emcc,
# https://emscripten.org) into ./rusty-air-sdr-codecs-web/; import them in RustyAirSDR > Settings > Codecs > Import codec files.
# For RustyAirSDR on an Android phone:  --android  builds the plug-ins for 64-bit ARM Android with the Android NDK
# (set ANDROID_NDK_HOME to its folder) into ./rusty-air-sdr-codecs-android/ and makes rusty-air-sdr-codecs-android.zip; import the zip in the
# app: More > Help > Voice codecs > Import .so or .zip (rusty-air-sdr/docs/CODECS.md, "Build the plug-ins for Android").
# TETRAPOL:  --tetrapol-src <onair_codec_tetrapol.c, its folder, or the zip of the OnAir SDR codec set>  (see extra-codecs.sh);
# with --rust and no --tetrapol-src, tetrapol is built in Rust only.
# Rust plug-ins:  --rust  also builds the Rust plug-ins (ambe2, tetra, ysf, imbe, ambe, aeroambe, iridium, tetrapol) and puts them in use; the C ones are built as before
# and kept in <codecs folder>/c.  --use c|rust --ids "..."  switches between the two without building (see rust-codecs.sh).
ARG_IDS=""; ARG_YES=""; ARG_SRC=""; ARG_OUT=""; ARG_WEB=""; ARG_ANDROID=""; ARG_TETRAPOL=""; ARG_RUST=""; ARG_USE=""
while [ $# -gt 0 ]; do
  case "$1" in
    --ids) ARG_IDS="$2"; shift 2 ;;
    --yes) ARG_YES="yes"; shift ;;
    --src) ARG_SRC="$2"; shift 2 ;;
    --out) ARG_OUT="$2"; shift 2 ;;
    --web) ARG_WEB="yes"; shift ;;
    --android) ARG_ANDROID="yes"; shift ;;
    --tetrapol-src) ARG_TETRAPOL="$2"; shift 2 ;;
    --rust) ARG_RUST="yes"; shift ;;
    --use) ARG_USE="$2"; shift 2 ;;
    -h|--help) sed -n 2,5p "$0"; echo "Options: --ids all|\"tetra ambe2 ...\"  --yes  --src DIR  --out DIR  --web  --android  --tetrapol-src FILE|DIR|ZIP  --rust  --use c|rust"; exit 0 ;;
    *) echo "unknown option: $1"; exit 1 ;;
  esac
done

HERE="$(cd "$(dirname "$0")" && pwd)"
WRAPPER="$HERE/rusty_air_sdr_codec_wrapper.c"

OS="$(uname -s)"
case "$OS" in
  Darwin) EXT="dylib"; OUTDIR="$HOME/Library/Application Support/OnAir/codecs"; SHARED="-dynamiclib" ;;
  Linux)  EXT="so";    OUTDIR="${XDG_DATA_HOME:-$HOME/.local/share}/onair/codecs"; SHARED="-shared" ;;
  *) echo "This script is for macOS and Linux. On Windows use build-codecs.ps1."; exit 1 ;;
esac
if [ -n "$ARG_WEB" ]; then   # the browser: WebAssembly modules, imported in the app (nothing is copied into a system folder)
  EXT="wasm"; OUTDIR="$PWD/rusty-air-sdr-codecs-web"
fi

die() { echo "ERROR: $*" >&2; exit 1; }
# shellcheck source=tools/codec-builder/extra-codecs.sh
. "$HERE/extra-codecs.sh" || die "extra-codecs.sh not found next to this script ($HERE). Use the whole tools/codec-builder folder."
# shellcheck source=tools/codec-builder/rust-codecs.sh
. "$HERE/rust-codecs.sh" || die "rust-codecs.sh not found next to this script ($HERE). Use the whole tools/codec-builder folder."
if [ -n "$ARG_RUST$ARG_USE" ] && [ -n "$ARG_WEB$ARG_ANDROID" ]; then die "--rust and --use are for this computer's plug-ins, not --web or --android"; fi

CCBIN="cc"; CMAKE_ANDROID=""; ANDROID_API=26   # Android 8.0, the oldest system of the RustyAirSDR app
if [ -n "$ARG_ANDROID" ]; then   # the phone: 64-bit ARM libraries, built with the NDK and imported in the app
  [ -z "$ARG_WEB" ] || die "use --android or --web, not the two"
  NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK:-}}}"
  if [ -z "$NDK" ]; then   # not set: the newest NDK in the usual folders of the Android SDK
    for SDKDIR in "${ANDROID_HOME:-}" "${ANDROID_SDK_ROOT:-}" "$HOME/Android/Sdk" "$HOME/Library/Android/sdk"; do
      [ -n "$SDKDIR" ] && [ -d "$SDKDIR/ndk" ] || continue
      NDK="$(ls -d "$SDKDIR"/ndk/*/ 2>/dev/null | sort -V | tail -n 1)"; NDK="${NDK%/}"
      [ -n "$NDK" ] && break
    done
  fi
  if [ -z "$NDK" ] || [ ! -f "$NDK/build/cmake/android.toolchain.cmake" ]; then
    echo "The Android NDK was not found. Install it (r27 or later) in one of these ways:"
    echo "  - Android Studio: Settings > Languages & Frameworks > Android SDK > SDK Tools > NDK (Side by side)"
    echo "  - the command line tools of the SDK: sdkmanager --install \"ndk;27.2.12479018\""
    echo "  - the NDK zip from https://developer.android.com/ndk/downloads (unpack it in a folder of your choice)"
    echo "Then tell the script where it is, for example:"
    echo "  export ANDROID_NDK_HOME=\"\$HOME/Android/Sdk/ndk/27.2.12479018\"      (Linux)"
    echo "  export ANDROID_NDK_HOME=\"\$HOME/Library/Android/sdk/ndk/27.2.12479018\"   (macOS)"
    die "set ANDROID_NDK_HOME to the folder of the Android NDK (the folder that contains build/ and toolchains/)"
  fi
  echo "Android NDK: $NDK"
  case "$OS" in Darwin) NDKHOST="darwin-x86_64" ;; *) NDKHOST="linux-x86_64" ;; esac
  CCBIN="$NDK/toolchains/llvm/prebuilt/$NDKHOST/bin/aarch64-linux-android$ANDROID_API-clang"
  [ -x "$CCBIN" ] || die "the NDK compiler was not found: $CCBIN"
  CMAKE_ANDROID="-DCMAKE_TOOLCHAIN_FILE=$NDK/build/cmake/android.toolchain.cmake -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-$ANDROID_API -DBUILD_SHARED_LIBS=OFF"
  # 16 kB pages: Android 15 phones need libraries that are aligned for them
  EXT="so"; SHARED="-shared -Wl,-z,max-page-size=16384"; OUTDIR="$PWD/rusty-air-sdr-codecs-android"
fi
need() { command -v "$1" >/dev/null 2>&1 || MISSING="$MISSING $1"; }

[ -n "$ARG_OUT" ] && OUTDIR="$ARG_OUT"
echo "RustyAirSDR voice codec build helper"
echo "=============================="
echo
echo "Plug-ins you can build (each one decodes the voice of one or more modes):"
echo "  tetra  TETRA voice (unencrypted calls only)"
echo "  ambe2  AMBE+2 for DMR, NXDN, dPMR"
echo "  ambe   AMBE for D-STAR"
echo "  imbe   IMBE for P25"
echo "  ysf    Yaesu System Fusion (only the 7-byte V/D mode 2 frames)"
if [ -z "$ARG_WEB" ]; then
echo "  aeroambe  Inmarsat Aero voice"
echo "  iridium   Iridium voice"
echo "  tetrapol  TETRAPOL voice (C only with --tetrapol-src: its decoder file is not in this repository; with --rust, Rust)"
fi
echo
if [ -n "$ARG_IDS" ]; then CHOICE="$ARG_IDS"; else
printf 'Which ones? Type ids separated by spaces, or "all": '
read -r CHOICE
fi
if [ "$CHOICE" = "all" ]; then
  CHOICE="tetra ambe2 ambe imbe ysf"
  if [ -z "$ARG_WEB" ]; then
    CHOICE="$CHOICE aeroambe iridium"
    if [ -n "$ARG_TETRAPOL$ARG_RUST" ]; then CHOICE="$CHOICE tetrapol"; else echo "(tetrapol is not in \"all\": no --tetrapol-src or --rust was given)"; fi
  fi
fi
LIST=""; EXTRA=""; RUSTONLY=""   # LIST: the plug-ins that use mbelib-neo. EXTRA: the others (extra-codecs.sh). RUSTONLY: no C build
for id in $CHOICE; do
  case "$id" in
    tetra|ambe2|ambe|imbe|ysf) LIST="$LIST $id" ;;
    aeroambe|iridium|tetrapol)
      [ -z "$ARG_WEB" ] || die "$id cannot be built for the browser by this helper"
      if [ "$id" = "tetrapol" ] && [ -z "$ARG_USE" ]; then   # (--use copies files: it needs no source)
        if [ -n "$ARG_TETRAPOL" ]; then
          tetrapol_find || die "onair_codec_tetrapol.c was not found in: $ARG_TETRAPOL"
        elif [ -n "$ARG_RUST" ]; then
          RUSTONLY="$RUSTONLY $id"; continue   # the Rust plug-in needs no decoder file; no C one is built
        else
          die "tetrapol needs --tetrapol-src <onair_codec_tetrapol.c, its folder, or the zip of the OnAir SDR codec set>, or --rust for the Rust plug-in"
        fi
      fi
      EXTRA="$EXTRA $id" ;;
    *) die "unknown plug-in id: $id" ;;
  esac
done
[ -n "$LIST$EXTRA$RUSTONLY" ] || die "nothing chosen"
if [ -n "$ARG_USE" ]; then   # switch between the C and the Rust plug-ins: nothing is built or downloaded
  echo "Switching to the $ARG_USE plug-ins in $OUTDIR:"; rust_use "$ARG_USE" "$LIST$EXTRA"; exit 0
fi
RUSTLIST=""; [ -n "$ARG_RUST" ] && RUSTLIST="$(rust_ids_of "$LIST$EXTRA$RUSTONLY")"
[ -z "$ARG_RUST" ] || [ -n "$RUSTLIST" ] || echo "(--rust: none of the chosen plug-ins has a Rust version yet; they are built in C)"

cat <<EOF

IMPORTANT, please read.
 - These speech codecs (TETRA ACELP, IMBE, AMBE, AMBE+2) may be covered by patents in some countries.
 - Building and using them is your own choice and your own responsibility. Check the rules where you live,
   including the rules on listening to radio traffic. RustyAirSDR never decodes encrypted calls.
 - RustyAirSDR does not include, download or link these codecs, and the RustyAirSDR project hosts no codec files.
 - If you continue, THIS script (running on your computer, at your request) will download source code from its authors,
   under their licence, then compile it on your computer and copy the plug-in files into:
   $OUTDIR
 - Chosen plug-ins:$LIST$EXTRA$RUSTONLY
EOF
[ -z "$RUSTONLY" ] || echo " -$RUSTONLY: Rust plug-in only (no --tetrapol-src was given, so no C plug-in is built)."
if [ -n "$LIST" ]; then
  echo " -$LIST: the script will download mbelib-neo from $REPO_URL"
  echo "   at commit $PIN_COMMIT (GPL-2.0-or-later), and the PFFFT library it needs from $PFFFT_URL"
  echo "   (BSD-style licence)."
fi
for id in $EXTRA; do extra_notice "$id"; done
[ -z "$RUSTLIST" ] || rust_notice "$RUSTLIST"
echo
if [ -n "$ARG_YES" ]; then ANSWER="yes"; echo "(--yes given: notice accepted)"; else
printf 'Type yes to continue (anything else stops here, nothing is downloaded): '
read -r ANSWER
fi
[ "$ANSWER" = "yes" ] || { echo "Stopped. Nothing was downloaded."; exit 0; }

MISSING=""
if [ -n "$ARG_WEB" ]; then need cmake; need emcc; need emcmake; elif [ -n "$ARG_ANDROID" ]; then [ -z "$LIST" ] || need cmake; else [ -z "$LIST" ] || need cmake; need cc; fi
NEEDGIT=""
[ -n "$LIST" ] && NEEDGIT="yes"   # mbelib-neo and its PFFFT come from git
case " $EXTRA " in *" aeroambe "*|*" iridium "*) NEEDGIT="yes" ;; esac
[ -z "$RUSTLIST" ] || { NEEDGIT="yes"; need cargo; }
[ -z "$NEEDGIT" ] || need git
if [ -n "$MISSING" ]; then
  echo "Missing tools:$MISSING"
  [ -n "$ARG_WEB" ] && echo "emcc and emcmake come with the Emscripten SDK: https://emscripten.org/docs/getting_started/downloads.html (then: source emsdk_env.sh)."
  if [ "$OS" = "Darwin" ]; then echo "Install them with Xcode command line tools (xcode-select --install) and Homebrew (brew install cmake git)."
  else echo "Install them with your package manager, for example: sudo apt install git cmake build-essential"; fi
  case "$MISSING" in *cargo*) echo "cargo comes with Rust: https://rustup.rs" ;; esac
  echo "Nothing was installed or downloaded. Run this script again afterwards."
  exit 1
fi
[ -f "$WRAPPER" ] || die "rusty_air_sdr_codec_wrapper.c not found next to this script ($HERE). Use the whole tools/codec-builder folder."

WORK="$(mktemp -d "${TMPDIR:-/tmp}/rusty-air-sdr-codecs.XXXXXX")" || die "cannot make a work folder"
echo "Work folder: $WORK (you can delete it afterwards)"

mkdir -p "$OUTDIR" || die "cannot make $OUTDIR"
DONE=""
if [ -n "$LIST" ]; then   # the plug-ins that use mbelib-neo
if [ -n "$ARG_SRC" ]; then
  [ -f "$ARG_SRC/CMakeLists.txt" ] || die "--src $ARG_SRC is not an mbelib-neo source folder"
  echo "Using the mbelib-neo source you gave: $ARG_SRC (nothing is downloaded)"
  cp -R "$ARG_SRC" "$WORK/src" || die "cannot copy the source"
else
echo "Fetching mbelib-neo source ..."
git clone --quiet "$REPO_URL" "$WORK/src" || die "download failed"
git -C "$WORK/src" checkout --quiet "$PIN_COMMIT" || die "pinned commit not found"
[ "$(git -C "$WORK/src" rev-parse HEAD)" = "$PIN_COMMIT" ] || die "commit check failed"
fi

# PFFFT from the mirror when the source pins 77a7ecda and does not bundle it (third_party/pffft-<sha>.tar.gz)
PFFFT_SHA="$(sed -n 's/^PFFFT_SHA=//p' "$WORK/src/tools/ci-dependency-pins.env" 2>/dev/null)"
PFFFT_ARG=""
if [ "$PFFFT_SHA" = "$PFFFT_PIN" ] && [ ! -f "$WORK/src/third_party/pffft-$PFFFT_SHA.tar.gz" ]; then
  echo "Fetching PFFFT source ..."
  git init -q "$WORK/pffft" || die "git init failed"
  GIT_TERMINAL_PROMPT=0 git -C "$WORK/pffft" fetch -q --depth 1 "$PFFFT_URL" "$PFFFT_COMMIT" \
    || GIT_TERMINAL_PROMPT=0 git -C "$WORK/pffft" fetch -q --depth 1 "$PFFFT_URL" "$PFFFT_COMMIT" || die "PFFFT download failed ($PFFFT_URL)"
  git -C "$WORK/pffft" checkout -q FETCH_HEAD || die "PFFFT checkout failed"
  [ "$(git -C "$WORK/pffft" rev-parse 'HEAD^{tree}')" = "$PFFFT_TREE" ] || die "PFFFT check failed: not the files of $PFFFT_PIN"
  PFFFT_ARG="-DFETCHCONTENT_SOURCE_DIR_MBELIB_PFFFT=$WORK/pffft"
fi

echo "Building mbelib-neo ..."
# MBELIB_ENABLE_NATIVE=OFF: mbelib-neo's Release build otherwise compiles with -march=native, so a plug-in built on a
# CPU with AVX-512 crashes (illegal instruction) on any CPU without it, and plug-in files get copied between computers.
# SIMD stays on: SSE2, which every x86-64 CPU has, and AVX2 kernels that mbelib-neo picks at run time when the CPU has them.
CMK="cmake"; [ -n "$ARG_WEB" ] && CMK="emcmake cmake -DBUILD_SHARED_LIBS=OFF"   # the browser: static only
# shellcheck disable=SC2086
$CMK $CMAKE_ANDROID $PFFFT_ARG -S "$WORK/src" -B "$WORK/build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_POSITION_INDEPENDENT_CODE=ON \
  -DMBELIB_ENABLE_NATIVE=OFF \
  -DMBELIB_BUILD_TESTS=OFF -DMBELIB_BUILD_EXAMPLES=OFF -DMBELIB_WARNINGS_AS_ERRORS=OFF >"$WORK/cmake.log" 2>&1 \
  || { tail -n 30 "$WORK/cmake.log"; die "cmake configure failed (log: $WORK/cmake.log)"; }
cmake --build "$WORK/build" >"$WORK/build.log" 2>&1 || { tail -n 30 "$WORK/build.log"; die "build failed (log: $WORK/build.log)"; }

LIB="$(find "$WORK/build" -name 'libmbe*static*.a' | head -n 1)"
[ -n "$LIB" ] || LIB="$(find "$WORK/build" -name 'libmbe*.a' | head -n 1)"
[ -n "$LIB" ] || die "static library not found in $WORK/build"
VER="$(find "$WORK/build" -name version.h -path '*mbelib-neo*' | head -n 1)"
[ -n "$VER" ] || die "generated version.h not found in $WORK/build"
GENINC="$(dirname "$(dirname "$VER")")"

for id in $LIST; do
  OUT="$WORK/rusty-air-sdr-codec-$id.$EXT"
  UPPER="$(echo "$id" | tr '[:lower:]' '[:upper:]')"
  echo "Building plug-in $id ..."
  # MBE_STATIC: the static mbelib-neo is linked in, so on Windows (MSYS2) its header must not mark the functions dllimport (#468)
  # shellcheck disable=SC2086
  if [ -n "$ARG_WEB" ]; then
    # a standalone module: its own memory, only these functions exported (OnAir in the browser: core/src/codec/wasm_module.cpp)
    emcc -O2 -sSTANDALONE_WASM --no-entry -sALLOW_MEMORY_GROWTH=1 \
      -sEXPORTED_FUNCTIONS=_rusty_air_sdr_speech_open,_rusty_air_sdr_speech_close,_rusty_air_sdr_speech_sample_rate,_rusty_air_sdr_speech_decode,_malloc,_free \
      -DMBE_STATIC=1 -DCODEC_"$UPPER" -I"$WORK/src/include" -I"$GENINC" "$WRAPPER" "$LIB" -lm -o "$OUT" 2>"$WORK/cc-$id.log" \
      && cp "$OUT" "$OUTDIR/" && DONE="$DONE $id" || { tail -n 20 "$WORK/cc-$id.log"; echo "  plug-in $id failed (see above)"; }
    continue
  fi
  if "$CCBIN" $SHARED -fPIC -O2 -DMBE_STATIC=1 -DCODEC_"$UPPER" -I"$WORK/src/include" -I"$GENINC" "$WRAPPER" "$LIB" -lm -o "$OUT" 2>"$WORK/cc-$id.log"; then
    cp "$OUT" "$OUTDIR/" && DONE="$DONE $id"
  else
    tail -n 20 "$WORK/cc-$id.log"; echo "  plug-in $id failed (see above)"
  fi
done
fi
for id in $EXTRA; do build_extra "$id"; done
if [ -n "$RUSTLIST" ]; then   # --rust: keep the C plug-ins in c/, then build the Rust ones and put them in use
  for id in $RUSTLIST; do rust_keep_c "$id"; done
  rust_build "$RUSTLIST"
fi

echo
if [ -n "$DONE" ]; then
  echo "Installed into $OUTDIR:$DONE"
  if [ -n "$ARG_ANDROID" ]; then
    ZIP="$PWD/rusty-air-sdr-codecs-android.zip"
    if command -v zip >/dev/null 2>&1 && (cd "$OUTDIR" && rm -f "$ZIP" && zip -q "$ZIP" rusty-air-sdr-codec-*.so); then echo "Zip: $ZIP"; fi
    echo "Next: copy the zip (or the .so files) to the phone, open RustyAirSDR, More > Help > Voice codecs > Import .so or .zip."
  elif [ -n "$ARG_WEB" ]; then echo "Next: open RustyAirSDR in the browser, Settings > Codecs > Import codec files, and pick these .wasm files (or a .zip of them)."
  else echo "Next: open RustyAirSDR, Help > Voice codecs, press Rescan, and accept the notice for each codec."; fi
else
  echo "No plug-in was built."
fi
echo "You can delete $WORK now."
