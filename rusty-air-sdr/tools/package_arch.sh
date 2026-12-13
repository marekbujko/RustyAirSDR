#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

# Makes the Arch Linux packages (rustyairsdr-bin-<version>-1-<arch>.pkg.tar.zst) from the Linux release archives of
# tools/package_release.sh, with makepkg and rusty-air-sdr/packaging/arch/PKGBUILD: the programs are not built again.
# Run it on Arch Linux (the release workflow runs it in an archlinux container, from the repository root):
#   rusty-air-sdr/tools/package_arch.sh <tag> <folder with the .tar.gz archives> [<out-dir>]
# Each of x86_64, aarch64 (Arch Linux ARM) and armv7h whose archive is in the folder gets a package. <out-dir> (dist)
# also gets the PKGBUILD with the version and checksums filled in, so that it can be published with the release.
# makepkg does not run as root: as root, the script makes the user "builder" and runs makepkg as that user.
set -euo pipefail
[ $# -ge 2 ] || { echo "usage: $0 <tag> <archive-folder> [<out-dir>]"; exit 2; }
tag=$1; in=$(cd "$2" && pwd); out=${3:-dist}
mkdir -p "$out"; out=$(cd "$out" && pwd)
here="$(cd "$(dirname "$0")/.." && pwd)"   # rusty-air-sdr/

# pkgver: the tag without its "v"; makepkg allows no "-" (v0.3.0-rc1 -> 0.3.0rc1, which pacman sorts before 0.3.0)
pkgver=${tag#[vV]}
pkgver=${pkgver//-/}
pkgver=${pkgver//[^A-Za-z0-9._+]/}
[[ $pkgver =~ ^[0-9] ]] || pkgver="0.0.0.${pkgver}"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
declare -A triple=([x86_64]=x86_64-unknown-linux-gnu [aarch64]=aarch64-unknown-linux-gnu [armv7h]=armv7-unknown-linux-gnueabihf)
declare -A sums=()
carchs=()
for a in x86_64 aarch64 armv7h; do
    f="rustyairsdr-${tag}-${triple[$a]}.tar.gz"
    if [ -f "$in/$f" ]; then
        cp "$in/$f" "$work/"
        sums[$a]=$(sha256sum "$in/$f" | cut -d' ' -f1)
        carchs+=("$a")
    else
        echo "::warning::no $f: no Arch package for $a"
        sums[$a]=SKIP
    fi
done
[ ${#carchs[@]} -gt 0 ] || { echo "no Linux release archive of $tag in $in"; exit 1; }

sed -e "s/@PKGVER@/$pkgver/" -e "s/@TAG@/$tag/" \
    -e "s/@SHA_X86_64@/${sums[x86_64]}/" -e "s/@SHA_AARCH64@/${sums[aarch64]}/" -e "s/@SHA_ARMV7H@/${sums[armv7h]}/" \
    "$here/packaging/arch/PKGBUILD" > "$work/PKGBUILD"

as_builder=()
if [ "$(id -u)" = 0 ]; then
    id builder >/dev/null 2>&1 || useradd -m builder
    mkdir -p "$work/out"
    chown -R builder "$work"
    as_builder=(runuser -u builder --)
fi
for a in "${carchs[@]}"; do
    # makepkg takes the computer's architecture from makepkg.conf: a copy with CARCH set packs the archive of another one
    # (there is nothing to compile, and strip is off in the PKGBUILD)
    sed -e "s/^CARCH=.*/CARCH=\"$a\"/" -e "s/^CHOST=.*/CHOST=\"$a-unknown-linux-gnu\"/" /etc/makepkg.conf > "$work/makepkg-$a.conf"
    (cd "$work" && "${as_builder[@]}" env PKGDEST="$work/out" makepkg --config "$work/makepkg-$a.conf" -f -C -d --noconfirm --noprogressbar)
done
for p in "$work"/out/*.pkg.tar.*; do
    n=$(basename "$p")
    cp "$p" "$out/$n"
    (cd "$out" && sha256sum "$n" > "$n.sha256")
done
cp "$work/PKGBUILD" "$out/PKGBUILD"
ls -l "$out"
