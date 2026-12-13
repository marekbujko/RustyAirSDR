#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

# Makes a .deb (Debian, Ubuntu, Raspberry Pi OS) from a Linux release archive of tools/package_release.sh, without
# building again: the programs, the menu entry, the icon, the udev rules and the kernel driver blacklists of the archive.
# (.github/workflows/release.yml runs it from the repository root.)
#   rusty-air-sdr/tools/package_deb.sh <tag> <archive.tar.gz> [<out-dir>]
# The package is <out-dir>/rustyairsdr_<version>_<arch>.deb (out-dir: dist), with a .sha256 file. <version> is the tag
# without its "v", and a "-" becomes "~" (v0.3.0-rc1 -> 0.3.0~rc1, which Debian sorts before 0.3.0).
set -euo pipefail
[ $# -ge 2 ] || { echo "usage: $0 <tag> <archive.tar.gz> [<out-dir>]"; exit 2; }
tag=$1; archive=$2; out=${3:-dist}
here="$(cd "$(dirname "$0")/.." && pwd)"   # rusty-air-sdr/
pkg=rustyairsdr

version=${tag#[vV]}
version=${version//-/\~}
# a Debian version starts with a digit
[[ $version =~ ^[0-9] ]] || version="0.0.0~${version//[^A-Za-z0-9.+~]/}"

case "$archive" in
    *-linux-x64.tar.gz) arch=amd64 ;;
    *-linux-arm64.tar.gz) arch=arm64 ;;
    *-linux-armv7.tar.gz) arch=armhf ;;
    *) echo "$archive: not a Linux release archive"; exit 2 ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar xzf "$archive" -C "$work"
src=$(find "$work" -mindepth 1 -maxdepth 1 -type d | head -1)
[ -f "$src/linux/rustyairsdr.desktop" ] || { echo "$archive has no linux/ folder (made before the .deb packages?)"; exit 1; }
root="$work/root"

install -d "$root/usr/bin"
for b in rustyairsdr rustyairsdr-cli rustyairsdr-server; do
    [ -f "$src/$b" ] && install -m 755 "$src/$b" "$root/usr/bin/$b"
done
[ -f "$root/usr/bin/rustyairsdr" ] || { echo "$archive has no rustyairsdr program"; exit 1; }
install -D -m 644 "$src/linux/rustyairsdr.desktop" "$root/usr/share/applications/rustyairsdr.desktop"
# the icon in every size of the hicolor theme (archives made before the sizes have the SVG and the 256 x 256 PNG only),
# and in /usr/share/pixmaps, where menus look when the icon theme's cache does not know the icon yet
if [ -d "$src/linux/icons/hicolor" ]; then
    install -d "$root/usr/share/icons"
    cp -r "$src/linux/icons/hicolor" "$root/usr/share/icons/"
    chmod -R u=rwX,go=rX "$root/usr/share/icons"
else
    install -D -m 644 "$src/linux/rustyairsdr.svg" "$root/usr/share/icons/hicolor/scalable/apps/rustyairsdr.svg"
    install -D -m 644 "$src/linux/rustyairsdr.png" "$root/usr/share/icons/hicolor/256x256/apps/rustyairsdr.png"
fi
install -D -m 644 "$root/usr/share/icons/hicolor/256x256/apps/rustyairsdr.png" "$root/usr/share/pixmaps/rustyairsdr.png"
install -D -m 644 "$src/linux/60-rustyairsdr-sdr.rules" "$root/usr/lib/udev/rules.d/60-rustyairsdr-sdr.rules"
for f in "$src"/linux/rustyairsdr-*-blacklist.conf; do
    install -D -m 644 "$f" "$root/usr/lib/modprobe.d/$(basename "$f")"
done
doc="$root/usr/share/doc/$pkg"
install -d "$doc"
for f in README.md ADDITIONAL-TERMS.md NOTICE.md THIRD_PARTY.md THIRD_PARTY-rust.md TRADEMARKS.md CONTRIBUTORS.md; do
    [ -f "$src/$f" ] && install -m 644 "$src/$f" "$doc/$f"
done
[ -d "$src/LICENSES" ] && cp -r "$src/LICENSES" "$doc/" && chmod -R u=rwX,go=rX "$doc/LICENSES"
# Debian's copyright file: the licence, and where the full texts are
{
    echo "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/"
    echo "Upstream-Name: RustyAirSDR"
    echo "Source: https://github.com/ruslanjan/RustyAirSDR"
    echo
    echo "Files: *"
    echo "Copyright: 2026 Kristijonas Adomaitis and OnAir contributors"
    echo "License: GPL-3.0-or-later"
    echo " Based on OnAir by Kristijonas Adomaitis - https://on-air.dev"
    echo " ."
    echo " With an additional attribution term under section 7(b) of the GPL: see"
    echo " /usr/share/doc/$pkg/ADDITIONAL-TERMS.md. Third-party code keeps its own licence:"
    echo " see THIRD_PARTY.md and THIRD_PARTY-rust.md in this folder."
    echo " ."
    echo " On Debian systems the full text of the GPL version 3 is in"
    echo " /usr/share/common-licenses/GPL-3."
} > "$doc/copyright"
[ -f "$src/LICENSE" ] && install -m 644 "$src/LICENSE" "$doc/LICENSE"

install -d "$root/DEBIAN"
install -m 755 "$here/packaging/linux/deb/postinst" "$root/DEBIAN/postinst"
install -m 755 "$here/packaging/linux/deb/postrm" "$root/DEBIAN/postrm"
size=$(du -sk --exclude=DEBIAN "$root" | cut -f1)
# The programs need glibc 2.39 (they are built on Ubuntu 24.04), ALSA, xkbcommon and OpenGL. The window system
# libraries (Wayland, X11, EGL) are loaded when the window opens, so they are recommended, not required: the
# command-line receiver and the server run without them.
cat > "$root/DEBIAN/control" <<CTRL
Package: $pkg
Version: $version
Architecture: $arch
Maintainer: RustyAirSDR <https://github.com/ruslanjan/RustyAirSDR/issues>
Installed-Size: $size
Depends: libc6 (>= 2.39), libgcc-s1, libasound2t64 | libasound2, libxkbcommon0, libgl1
Recommends: libegl1, libwayland-client0, libwayland-egl1, libwayland-cursor0, libx11-6, libxcursor1, libxi6, libxrandr2, libxkbcommon-x11-0
Suggests: libmp3lame0
Section: hamradio
Priority: optional
Homepage: https://github.com/ruslanjan/RustyAirSDR
Description: Software-defined radio receiver and decoder
 RustyAirSDR receives and decodes radio signals with an SDR (RTL-SDR, HackRF,
 Airspy, SDRplay, RX888 and others): voice (DMR, TETRA, P25, NXDN, dPMR),
 aviation (ADS-B, ACARS, VDL2), maritime (AIS), pagers, APRS, weather
 satellites and many more modes. Based on OnAir by Kristijonas Adomaitis -
 https://on-air.dev
 .
 The package has the graphical app (rustyairsdr), the command-line receiver
 (rustyairsdr-cli) and the server (rustyairsdr-server), and installs udev
 rules so that the radios open without root, and a blacklist that keeps the
 kernel's DVB-T driver off RTL-SDR dongles.
CTRL

mkdir -p "$out"
deb="${pkg}_${version}_${arch}.deb"
dpkg-deb --root-owner-group -Zxz --build "$root" "$out/$deb" >/dev/null
(cd "$out" && sha256sum "$deb" > "$deb.sha256")
dpkg-deb --info "$out/$deb" | sed -n '1,12p'
ls -l "$out/$deb"
