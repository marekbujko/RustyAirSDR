#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

# Makes assets/logo-256.png (the window icon and the About window), assets/logo.ico (the icon of the
# Windows program) and assets/icons/rustyairsdr-<size>.png (the Linux menu icon in each size of the hicolor icon theme,
# drawn at that size, so that a desktop without an SVG loader still shows it) from assets/logo.svg. Run it after a change of the SVG:  rusty-air-sdr/tools/make_logo.sh
# Needs: node with playwright (a Chromium draws the SVG) and python3 with Pillow.
set -euo pipefail
A="$(cd "$(dirname "$0")/../assets" && pwd)"
node -e '
const { chromium } = require("playwright");
const fs = require("fs");
(async () => {
  const svg = fs.readFileSync(process.argv[1] + "/logo.svg", "utf8");
  const b = await chromium.launch();
  const p = await b.newPage({ viewport: { width: 256, height: 256 } });
  await p.setContent("<style>html,body{margin:0;background:transparent}svg{display:block;width:256px;height:256px}</style>" + svg.slice(svg.indexOf("<svg")));
  await p.screenshot({ path: process.argv[1] + "/logo-256.png", omitBackground: true });
  fs.mkdirSync(process.argv[1] + "/icons", { recursive: true });
  for (const n of [16, 22, 24, 32, 48, 64, 128, 256, 512]) {
    const q = await b.newPage({ viewport: { width: n, height: n } });
    await q.setContent(`<style>html,body{margin:0;background:transparent}svg{display:block;width:${n}px;height:${n}px}</style>` + svg.slice(svg.indexOf("<svg")));
    await q.screenshot({ path: `${process.argv[1]}/icons/rustyairsdr-${n}.png`, omitBackground: true });
    await q.close();
  }
  await b.close();
})();' "$A"
python3 - "$A" <<'PY'
import sys
from PIL import Image
a = sys.argv[1]
im = Image.open(a + "/logo-256.png").convert("RGBA")
im.save(a + "/logo.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
print(im.size)
PY
ls -l "$A" "$A/icons"
