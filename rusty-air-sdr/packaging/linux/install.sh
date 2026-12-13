#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

# Puts RustyAirSDR from this release archive into the app menu, with its icon (no .deb or Arch package needed).
# Run it from the unpacked archive:
#   linux/install.sh              for this user: programs in ~/.local/bin, menu entry and icons in ~/.local/share
#   sudo linux/install.sh         for everyone: programs in /usr/local/bin, menu entry and icons in /usr/local/share,
#                                 and the udev rules and the kernel driver blacklists (see linux/README.md)
#   linux/install.sh --uninstall  (or sudo linux/install.sh --uninstall) takes it all away again
set -eu
here=$(cd "$(dirname "$0")" && pwd)   # the linux/ folder
top=$(dirname "$here")                # the unpacked archive

if [ "$(id -u)" = 0 ]; then
    bin=/usr/local/bin; share=/usr/local/share; system=1
else
    bin=${HOME:?}/.local/bin; share=${XDG_DATA_HOME:-$HOME/.local/share}; system=0
fi
programs="rustyairsdr rustyairsdr-cli rustyairsdr-server"

refresh() {
    # menus and icon themes notice the new files at once (each tool is optional)
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database -q "$share/applications" 2>/dev/null || true
    fi
    if [ -f "$share/icons/hicolor/index.theme" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t -f "$share/icons/hicolor" 2>/dev/null || true
    fi
    touch "$share/icons/hicolor" 2>/dev/null || true
}

if [ "${1:-}" = --uninstall ]; then
    for b in $programs; do rm -f "$bin/$b"; done
    rm -f "$share/applications/rustyairsdr.desktop"
    rm -f "$share"/icons/hicolor/*/apps/rustyairsdr.png "$share"/icons/hicolor/*/apps/rustyairsdr.svg
    if [ $system = 1 ]; then
        rm -f /etc/udev/rules.d/60-rustyairsdr-sdr.rules /etc/modprobe.d/rustyairsdr-*-blacklist.conf
    fi
    refresh
    echo "RustyAirSDR removed from $bin and $share"
    exit 0
fi
[ $# = 0 ] || { echo "usage: $0 [--uninstall]"; exit 2; }
[ -f "$top/rustyairsdr" ] || { echo "no rustyairsdr program in $top: run this script from the unpacked release archive"; exit 1; }

mkdir -p "$bin" "$share/applications"
for b in $programs; do
    if [ -f "$top/$b" ]; then
        cp "$top/$b" "$bin/$b.new" && chmod 755 "$bin/$b.new" && mv -f "$bin/$b.new" "$bin/$b"
    fi
done
# the menu entry starts the program by its full path: ~/.local/bin is not on the PATH of every desktop
sed "s|^Exec=rustyairsdr|Exec=$bin/rustyairsdr|" "$here/rustyairsdr.desktop" > "$share/applications/rustyairsdr.desktop"
chmod 644 "$share/applications/rustyairsdr.desktop"
if [ -d "$here/icons/hicolor" ]; then
    for d in "$here"/icons/hicolor/*/apps; do
        rel=${d#"$here/icons/"}
        mkdir -p "$share/icons/$rel"
        for f in "$d"/rustyairsdr.*; do cp "$f" "$share/icons/$rel/" && chmod 644 "$share/icons/$rel/$(basename "$f")"; done
    done
fi
if [ $system = 1 ]; then
    install -m 644 "$here/60-rustyairsdr-sdr.rules" /etc/udev/rules.d/
    for f in "$here"/rustyairsdr-*-blacklist.conf; do install -m 644 "$f" /etc/modprobe.d/; done
    if command -v udevadm >/dev/null 2>&1; then
        udevadm control --reload-rules 2>/dev/null || true
        udevadm trigger --subsystem-match=usb 2>/dev/null || true
    fi
fi
refresh
echo "RustyAirSDR installed: $bin/rustyairsdr, in the app menu as RustyAirSDR"
if [ $system = 0 ]; then
    echo "To open the radios without root, install the udev rules once: sudo $here/install.sh (or see $here/README.md)"
fi
