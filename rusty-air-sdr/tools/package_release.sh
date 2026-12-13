#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

# Makes one release archive in dist/ from the programs that Cargo built
# (.github/workflows/release.yml runs it from the repository root).
#   rusty-air-sdr/tools/package_release.sh <tag> <platform> <build-dir> <zip|tar.gz> [<suffix>]
# <platform> is the name in the file name: windows-x64, linux-x64, linux-arm64, linux-armv7 or macos-arm64
# (rustyairsdr-<tag>-<platform>.tar.gz); "windows" in it adds .exe to the programs, "linux" adds the linux/ folder.
# <build-dir> is the folder with the programs, for example
# rusty-air-sdr/target/release or rusty-air-sdr/target/<target>/small.
# <suffix> is added to the archive name, for example "-lite".
set -euo pipefail
[ $# -ge 4 ] || { echo "usage: $0 <tag> <platform> <build-dir> <zip|tar.gz> [<suffix>]"; exit 2; }
tag=$1; target=$2; build=$3; archive=$4; suffix=${5:-}
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
# the program names come from Cargo, so a rename of a [[bin]] needs no change here
meta=$(cd rusty-air-sdr && cargo metadata --no-deps --format-version 1)
bins=$(echo "$meta" | jq -r '.packages[] | select(.name=="rusty-air-sdr-app" or .name=="rusty-air-sdr-cli" or .name=="rusty-air-sdr-remote")
         | .targets[] | select(.kind[]=="bin") | .name' | tr -d '\r')
app=$(echo "$meta" | jq -r '.packages[] | select(.name=="rusty-air-sdr-app") | .targets[] | select(.kind[]=="bin") | .name' | tr -d '\r' | head -1)
# (tr: jq on Windows ends each line with CR LF, and the CR must not be a part of a file name)
exe=""; case "$target" in *windows*) exe=".exe" ;; esac
name="${app}-${tag}-${target}${suffix}"
mkdir -p "dist/$name"
for b in $bins; do cp "$build/$b$exe" "dist/$name/"; done
for f in README.md LICENSE ADDITIONAL-TERMS.md NOTICE.md THIRD_PARTY.md TRADEMARKS.md CONTRIBUTORS.md; do
    [ -f "$f" ] && cp "$f" "dist/$name/"
done
[ -f rusty-air-sdr/THIRD_PARTY.md ] && cp rusty-air-sdr/THIRD_PARTY.md "dist/$name/THIRD_PARTY-rust.md"
[ -n "$suffix" ] && [ -f rusty-air-sdr/docs/BUILD_FEATURES.md ] && cp rusty-air-sdr/docs/BUILD_FEATURES.md "dist/$name/"
[ -d LICENSES ] && cp -r LICENSES "dist/$name/"
# Linux: the menu entry, the icons, an install script for the archive, the udev rules and the kernel driver blacklists (rusty-air-sdr/packaging/linux).
# tools/package_deb.sh and tools/package_arch.sh make the .deb and Arch packages from this archive.
case "$target" in
    *linux*)
        mkdir -p "dist/$name/linux"
        cp rusty-air-sdr/packaging/linux/rustyairsdr.desktop rusty-air-sdr/packaging/linux/60-rustyairsdr-sdr.rules \
           rusty-air-sdr/packaging/linux/rustyairsdr-*-blacklist.conf rusty-air-sdr/packaging/linux/README.md "dist/$name/linux/"
        cp rusty-air-sdr/assets/logo.svg "dist/$name/linux/rustyairsdr.svg"
        cp rusty-air-sdr/assets/logo-256.png "dist/$name/linux/rustyairsdr.png"
        cp rusty-air-sdr/packaging/linux/install.sh "dist/$name/linux/install.sh"
        chmod 755 "dist/$name/linux/install.sh"
        # the icon in the layout of the hicolor icon theme: a PNG in each size and the SVG, so that every desktop finds one
        for f in rusty-air-sdr/assets/icons/rustyairsdr-*.png; do
            n=${f##*-}; n=${n%.png}
            mkdir -p "dist/$name/linux/icons/hicolor/${n}x${n}/apps"
            cp "$f" "dist/$name/linux/icons/hicolor/${n}x${n}/apps/rustyairsdr.png"
        done
        mkdir -p "dist/$name/linux/icons/hicolor/scalable/apps"
        cp rusty-air-sdr/assets/logo.svg "dist/$name/linux/icons/hicolor/scalable/apps/rustyairsdr.svg"
        ;;
esac
cd dist
if [ "$archive" = zip ]; then
    7z a -tzip "$name.zip" "$name" >/dev/null; out="$name.zip"
else
    tar czf "$name.tar.gz" "$name"; out="$name.tar.gz"
fi
rm -rf "$name"
if command -v sha256sum >/dev/null; then sha256sum "$out" > "$out.sha256"; else shasum -a 256 "$out" > "$out.sha256"; fi
ls -l
