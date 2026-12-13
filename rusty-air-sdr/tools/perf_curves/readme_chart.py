#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Draw the decode curves of a few modes for the README from docs/perf/curves.json.

Writes docs/perf/readme-curves-light.png and docs/perf/readme-curves-dark.png.
Needs matplotlib. Run from rusty-air-sdr/: python3 tools/perf_curves/readme_chart.py
"""
import json
import pathlib

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402

DOCS = pathlib.Path(__file__).resolve().parents[2] / "docs" / "perf"
# (mode id, label), in a fixed colour order.
MODES = [("tetra", "TETRA"), ("pocsag", "POCSAG"), ("dmr", "DMR"), ("aprs", "APRS"), ("acars", "ACARS")]
THEMES = {
    "light": dict(surface="#ffffff", text="#191919", muted="#666666", grid="#e6e6e6",
                  series=["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac"]),
    "dark": dict(surface="#191919", text="#efefef", muted="#9c9c9c", grid="#333333",
                 series=["#338ced", "#e76624", "#00a888", "#d28e05", "#e24d8b"]),
}
X_MIN, X_MAX = -4.0, 12.0


def curves():
    rows = json.loads((DOCS / "curves.json").read_text())
    out = {}
    for mode, _ in MODES:
        pts = sorted((r["snr_db"], r["fraction"]) for r in rows if r["mode"] == mode)
        out[mode] = [(x, y) for x, y in pts if X_MIN <= x <= X_MAX]
    return out


def draw(name, theme, data):
    plt.rcParams.update({"font.family": "DejaVu Sans", "font.size": 10})
    fig, ax = plt.subplots(figsize=(8, 3.8), dpi=150)
    fig.patch.set_facecolor(theme["surface"])
    ax.set_facecolor(theme["surface"])
    for (mode, label), color in zip(MODES, theme["series"]):
        pts = data[mode]
        xs, ys = [p[0] for p in pts], [p[1] * 100 for p in pts]
        ax.plot(xs, ys, color=color, linewidth=2, label=label, solid_capstyle="round")
        ax.plot(xs, ys, "o", color=color, markersize=4, markeredgecolor=theme["surface"], markeredgewidth=1)
    ax.set_xlim(X_MIN, X_MAX)
    ax.set_ylim(-2, 102)
    ax.set_xlabel("SNR in the mode's channel width, dB", color=theme["muted"])
    ax.set_ylabel("Decoded, %", color=theme["muted"])
    ax.grid(True, color=theme["grid"], linewidth=0.8)
    ax.set_axisbelow(True)
    for side in ("top", "right"):
        ax.spines[side].set_visible(False)
    for side in ("left", "bottom"):
        ax.spines[side].set_color(theme["grid"])
    ax.tick_params(colors=theme["muted"])
    leg = ax.legend(loc="lower right", frameon=False, ncol=1)
    for t in leg.get_texts():
        t.set_color(theme["text"])
    ax.set_title("Synthetic test signals with white noise (not off-air)", color=theme["muted"],
                 fontsize=9, loc="left")
    fig.tight_layout()
    fig.savefig(DOCS / f"readme-curves-{name}.png", facecolor=theme["surface"])
    plt.close(fig)


def main():
    data = curves()
    for name, theme in THEMES.items():
        draw(name, theme, data)


if __name__ == "__main__":
    main()
