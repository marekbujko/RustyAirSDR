<p align="center"><img src="rusty-air-sdr/assets/logo-256.png" width="112" alt="The logo of RustyAirSDR"></p>

<h1 align="center">RustyAirSDR</h1>

<p align="center"><b>A software-defined radio receiver in Rust. A separate fork of OnAir SDR.</b><br>
Stable and fast. It runs on desktop computers and on simple single-board computers.</p>

<p align="center">
  <a href="https://github.com/ruslanjan/RustyAirSDR/releases/latest"><b>Download</b></a> &nbsp;·&nbsp;
  <a href="https://github.com/ruslanjan/RustyAirSDR/issues"><b>Report a bug</b></a> &nbsp;·&nbsp;
  <a href="https://discord.gg/yHdza54BAj"><b>Discord</b></a> &nbsp;·&nbsp;
  <a href="rusty-air-sdr/README.md"><b>Build</b></a> &nbsp;·&nbsp;
  <a href="rusty-air-sdr/PORT_STATUS.md"><b>Port status</b></a> &nbsp;·&nbsp;
  <a href="LICENSE"><b>Licence (GPL-3.0-or-later)</b></a>
</p>

<p align="center">
  <a href="https://github.com/ruslanjan/RustyAirSDR/releases/latest"><img src="https://img.shields.io/github/v/release/ruslanjan/RustyAirSDR?label=download" alt="Latest release"></a>
  <a href="https://github.com/ruslanjan/RustyAirSDR/releases"><img src="https://img.shields.io/github/downloads/ruslanjan/RustyAirSDR/total?label=downloads" alt="Downloads"></a>
  <a href="https://github.com/ruslanjan/RustyAirSDR/stargazers"><img src="https://img.shields.io/github/stars/ruslanjan/RustyAirSDR?style=flat&label=stars" alt="Stars"></a>
  <a href="https://github.com/ruslanjan/RustyAirSDR/issues?q=is%3Aissue+is%3Aclosed"><img src="https://img.shields.io/github/issues-closed/ruslanjan/RustyAirSDR?label=issues%20closed" alt="Closed issues"></a>
  <a href="https://github.com/ruslanjan/RustyAirSDR/pulls?q=is%3Apr+is%3Aclosed"><img src="https://img.shields.io/github/issues-pr-closed/ruslanjan/RustyAirSDR?label=pull%20requests%20closed" alt="Closed pull requests"></a>
  <a href="https://github.com/ruslanjan/RustyAirSDR/actions/workflows/rust.yml"><img src="https://github.com/ruslanjan/RustyAirSDR/actions/workflows/rust.yml/badge.svg?branch=main" alt="CI"></a>
  <br>
  <img src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS%20%7C%20Android-lightgrey" alt="Platforms: Windows, Linux, macOS, Android">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-orange" alt="Licence: GPL-3.0-or-later"></a>
  <a href="https://discord.gg/yHdza54BAj"><img src="https://img.shields.io/badge/chat-Discord-5865F2?logo=discord&logoColor=white" alt="Chat on Discord"></a>
</p>

<p align="center"><img src="rusty-air-sdr/docs/screenshot-dmr.png" width="860" alt="RustyAirSDR on Windows: the DMR test signal with the spectrum, the waterfall and the call list"></p>

## What it is

RustyAirSDR turns a low-cost software-defined radio (RTL-SDR, HackRF, Airspy and others) into a receiver for many signals:
broadcast radio and TV, aircraft, ships, satellites, two-way radio, pagers, sensors and more.
It shows the spectrum, the waterfall and the decoded data, and it plays the audio.

RustyAirSDR is a fork of [OnAir SDR](https://github.com/adswill/OnAir-SDR) by Kristijonas Adomaitis and the OnAir contributors.
The receiver is written again in Rust. The code is in [`rusty-air-sdr/`](rusty-air-sdr/).

## Why this fork

- **Stability.** OnAir SDR has crashes and bugs. This fork fixes them. A receiver must not stop the program when it gets bad input.
- **Speed.** The program must run easily on simple single-board computers (for example a Raspberry Pi). The CPU load must stay low.
- **Mobile support.** The user interface must work well on small screens and touch screens. There is a phone layout and an Android app
  ([rusty-air-sdr/docs/ANDROID.md](rusty-air-sdr/docs/ANDROID.md)).

Stability and speed have priority over new features.

## Relation to OnAir SDR (upstream)

- This is a **separate fork**. It will not merge back into upstream.
- We **mirror** the features, fixes and changes of upstream. Sometimes the implementation is different, when a different design is more stable or faster.
- We **credit** the work of the original author and contributors. The attribution that the licence requires stays in the About screen (see [Licence](#licence)).
- We do **not** use the upstream servers. The features that send data to, or get data from, the OnAir servers (crash reports, update checks, live map, web share, relay, rooms, plug-in store, download mirror) are not in this fork.
  The list is in [rusty-air-sdr/docs/NOT_PORTED_SERVER_FEATURES.md](rusty-air-sdr/docs/NOT_PORTED_SERVER_FEATURES.md).
- Bug reports and releases of this fork are on this repository, not on the upstream project.
  Do not send bug reports for RustyAirSDR to the upstream project.

The C++ source of upstream stays in this repository, in [`legacy/`](legacy/README.md) (`legacy/core/`, `legacy/app/`, `legacy/server/` and others). It is the reference for the Rust port. It is not built and it is not the product of this fork.

## Side by side with OnAir SDR

RustyAirSDR and OnAir SDR can be installed and run on the same computer. RustyAirSDR uses its own names and folders:

| | RustyAirSDR | OnAir SDR |
|---|---|---|
| Programs | `rustyairsdr`, `rustyairsdr-cli`, `rustyairsdr-server` | `onair`, `onair-cli`, `onair-server` |
| Data (decode history, memories, presets) and recordings | `RustyAirSDR\Data` and `RustyAirSDR\Recordings` in the user folder (`~/RustyAirSDR/...`); older versions' data in `%APPDATA%\RustyAirSDR\data` / `~/.local/share/rustyairsdr` moves there once | folders named `OnAir` / `onair` |
| Settings | Windows `%APPDATA%\RustyAirSDR`, Linux `~/.local/share/rustyairsdr`, macOS `~/Library/Application Support/RustyAirSDR` | folders named `OnAir` / `onair` |
| Logs | Windows `%LOCALAPPDATA%\RustyAirSDR\logs`, Linux `~/.local/state/rustyairsdr/logs`, macOS `~/Library/Logs/RustyAirSDR` | folders named `OnAir` |
| Environment variables | `RUSTYAIRSDR_DATA_DIR`, `RUSTYAIRSDR_CODEC_DIR` | `DECT2_DATA_DIR`, `ONAIR_CODEC_DIR` |
| Remote API, MCP, Wireshark ports | 8785, 8786, 47390 | 8765, 8766, 47290 |

RustyAirSDR never writes to the folders of OnAir SDR. It only reads the codecs folder of OnAir SDR, so voice codecs that are already installed work.
Preset and backup files (`.onairpreset`, `.onairbackup`) keep their format and names, so you can move them between the two programs.
Voice codec plug-ins are named `rusty-air-sdr-codec-<id>`; plug-ins named `onair-codec-<id>` (with the `onair_speech_*` functions) still load.
WebAssembly plug-ins import the module `rusty_air_sdr` and export `rusty_air_sdr_*` functions; plug-ins made for OnAir SDR (module `onair`, `onair_*` exports) still load.
The code uses the RustyAirSDR names everywhere: the folder `rusty-air-sdr/`, the crates `rusty-air-sdr-*` (`rust/rusty_air_sdr_*`) and the environment variables `RUSTYAIRSDR_*`.

## Status

The Rust port is experimental. It has most of the modes of the C++ app, but most of them are proven only with the test signals of the program itself: a mode in the list is not a claim that it is equal to the C++ mode.
All modes, by group, are in [MODES.md](MODES.md). How far each mode is proven in the Rust port (synthetic test, test vectors, real signal) and what is known to be missing is in [rusty-air-sdr/PORT_STATUS.md](rusty-air-sdr/PORT_STATUS.md); what is not checked on real signals yet is in [REAL_WORLD_CHECKLIST.md](REAL_WORLD_CHECKLIST.md).
The design decisions of the first slice are in [rusty-air-sdr/PLAN.md](rusty-air-sdr/PLAN.md).

Sources: the built-in test signal of each mode, IQ files (`.cu8 .cs8 .cs16 .cu16 .cf32`, two-channel WAV, SigMF), and radios:
RTL-SDR on USB (own driver, no librtlsdr), HackRF, Airspy R2 / Mini and HF+, SDRplay RSP1 and MSi2500 sticks, RX888 MkII, bladeRF 1 / 2.0 (through Nuand's libbladeRF),
Ettus USRP (B200/B210 and network models, through UHD when it is installed), Hermes-Lite 2, a sound card, and network sources (rtl_tcp, SpyServer, SDR++ server, KiwiSDR, OpenWebRX, TCI, raw IQ over TCP or UDP).
RTL-SDR on USB (own driver, no librtlsdr), HackRF, Airspy R2 / Mini and HF+, SDRplay RSP1 and MSi2500 sticks, RX888 MkII, bladeRF 1 / 2.0 (through Nuand's libbladeRF), LimeSDR (through LimeSuite),
Hermes-Lite 2, a sound card, and network sources (rtl_tcp, SpyServer, SDR++ server, KiwiSDR, OpenWebRX, TCI, raw IQ over TCP or UDP).
Any other radio with a SoapySDR module (LimeSDR, USRP, bladeRF, PlutoSDR ...) works through SoapySDR 0.8 when it is installed; SoapySDR is loaded at run time and not shipped.
The list with the options of each driver is in [crates/rusty-air-sdr-sdr](rusty-air-sdr/crates/rusty-air-sdr-sdr/README.md).
The RF amplifier of a radio is only ever switched by you: it is off at each start and the app never turns it on.
Lab receivers work through their makers' libraries, loaded when the app starts: Perseus, Tektronix RSA, Signal Hound BB/SP/SM and WiNRADiO G33DDC. Without the library the radio is simply not listed.

## What is new

- **Calls tab.** Calls of DMR, P25, TETRA and the other voice modes in one list, with talkgroup and talker.
  Pick the call that plays, hold a slot or a talkgroup, or let it follow automatically. **Record each call** saves every
  call to its own WAV or MP3 with a JSON file beside it, also calls that run at the same time on other slots.
- **TETRA:** talkgroups and talkers of clear calls, short data (status and text messages) and LIP location reports, which
  are drawn on the map, one track per radio. Lost voice frames are concealed with a smooth fade.
- **Hex view.** The selected decode shows its raw bytes (offset, hex, text) with Copy hex. The decode and History exports
  can add the raw bytes. ADS-B, AIS, ACARS, APRS, TETRA, DMR, POCSAG, VDL2 and HFDL give them.
- **Whole span and Wide search on all cores.** When each carrier of the span gets a receiver of its own, the receivers run
  on a pool of DSP threads, so a busy band no longer drops blocks on one saturated core.
- **Better sensitivity** of DMR, TETRA, ACARS, APRS and PSK31 (see [Performance](#performance)), and spectrum-mirrored
  recordings are detected for DMR, TETRA, VDL2 and ERMES.
- **Packages** for Debian / Ubuntu (`.deb`) and Arch Linux, and release files named by platform (see [Download](#download)).
- **Check for updates** in the menu bar asks this repository's releases page for a newer version.

## Performance

Each receiver was measured against noise: its own test signal goes in with white Gaussian noise added, and the curve
is the part of the clean decodes that still come through. **These numbers are synthetic**: there is no fading, no
frequency error, no interference and no real radio, so an antenna needs more signal than they say. They are for
comparing receivers with each other and with theory. SNR is in the channel width of the mode.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="rusty-air-sdr/docs/perf/readme-curves-dark.png">
  <img src="rusty-air-sdr/docs/perf/readme-curves-light.png" width="760" alt="Decoded fraction against SNR for TETRA, POCSAG, DMR, APRS and ACARS: TETRA reaches 50 % at about 0.3 dB, POCSAG at 1.4 dB, DMR and APRS at about 4.3 dB, ACARS at 5.9 dB">
</picture>

| Mode | Channel width | 50 % decoded, dB | 90 % decoded, dB |
|---|---:|---:|---:|
| FT8 (one station) | 2.5 kHz | -21.0 | |
| WSPR | 2.8 kHz | -21.1 | -17.6 |
| TETRA | 25 kHz | 0.3 | 1.2 |
| POCSAG | 12.5 kHz | 1.4 | 3.5 |
| DAB / DAB+ | 1536 kHz | 1.8 | 5.2 |
| Radiosonde | 20 kHz | 2.6 | 6.0 |
| M17 | 12.5 kHz | 3.6 | 6.2 |
| AIS | 25 kHz | 4.3 | 5.6 |
| DMR | 12.5 kHz | 4.3 | 6.0 |
| APRS | 12.5 kHz | 4.4 | 5.4 |
| NXDN | 12.5 kHz | 5.2 | 7.4 |
| ACARS | 8 kHz | 5.9 | 7.0 |
| P25 phase 1 | 12.5 kHz | 6.1 | 8.1 |
| ADS-B | 2 MHz | 10.5 | 13.7 |

- All 251 measured modes, the curves and how to read them: [docs/PERFORMANCE.md](rusty-air-sdr/docs/PERFORMANCE.md)
  (data in [docs/perf/](rusty-air-sdr/docs/perf/)).
- The same measurement on off-air I/Q recordings from the [Signal Identification Wiki](https://www.sigidwiki.com)
  (33 recordings; where the two can be compared, most are within about 1 dB of the synthetic result, while FLEX and Link 11 need clearly more):
  [docs/PERFORMANCE_RECORDINGS.md](rusty-air-sdr/docs/PERFORMANCE_RECORDINGS.md).
- The chart is drawn by `rusty-air-sdr/tools/perf_curves/readme_chart.py` from `docs/perf/curves.json`.

## Voice codecs

Digital voice (DMR, P25, NXDN, D-STAR, Yaesu Fusion, TETRA, TETRAPOL and others) plays through speech codec plug-ins.
**RustyAirSDR does not include, download or ship any speech codec**, and this repository holds no codec source.
You build or install the plug-ins yourself, and the app loads them from its codecs folder; plug-ins already installed for
OnAir SDR also work. Pure Rust plug-ins with the same interface are being written in a separate repository and load the
same way. How to build them, the folders that are searched and the legal note are in
[docs/CODECS.md](rusty-air-sdr/docs/CODECS.md). Encrypted calls are never decoded.

## Download

**[Download the latest release](https://github.com/ruslanjan/RustyAirSDR/releases/latest)**. On that page, open "Assets" and get the file for your system:

| System | File (`<version>` is the release, for example `v0.2.2`) |
|---|---|
| Windows 10 or 11, 64-bit | `rustyairsdr-<version>-windows-x64.zip` |
| Linux, 64-bit PC | `rustyairsdr-<version>-linux-x64.tar.gz` |
| Linux, 64-bit ARM (Raspberry Pi 4 or 5 with a 64-bit system) | `rustyairsdr-<version>-linux-arm64.tar.gz` |
| Linux, 32-bit ARM (Raspberry Pi 2 or 3, or a 32-bit system) | `rustyairsdr-<version>-linux-armv7.tar.gz` |
| Debian, Ubuntu, Linux Mint, Raspberry Pi OS (package) | `rustyairsdr_<version>_amd64.deb` (PC), `_arm64.deb` (64-bit ARM), `_armhf.deb` (32-bit ARM) |
| Arch Linux, Manjaro, EndeavourOS (package) | `rustyairsdr-bin-<version>-1-x86_64.pkg.tar.zst` (`-aarch64`, `-armv7h` for Arch Linux ARM), or `PKGBUILD` |
| macOS, Apple silicon | `rustyairsdr-<version>-macos-arm64.tar.gz` |
| Android phone or tablet, 64-bit ARM, Android 8.0 or later | `rustyairsdr-<version>-android-arm64.apk` |

- **Windows:** unpack the zip and run `rustyairsdr.exe`.
- **Linux and macOS:** unpack the file and run `./rustyairsdr`. The Linux files are not for one distribution: they run on
  each system with glibc 2.39 or later (for example Ubuntu 24.04, Debian 13, Fedora 40, Arch) that has the ALSA, xkbcommon
  and OpenGL libraries. On an older system, build from source.
- **Debian / Ubuntu `.deb`:** `sudo apt install ./rustyairsdr_<version>_amd64.deb` (the `<version>` has no `v`). It puts
  RustyAirSDR in the app menu, lets you open the USB radios without root (udev rules) and keeps the kernel's DVB-T driver off
  RTL-SDR dongles. Plug the radio in again after the installation. It needs Ubuntu 24.04, Debian 13 or later.
- **Arch Linux:** `sudo pacman -U rustyairsdr-bin-<version>-1-x86_64.pkg.tar.zst`, or download the `PKGBUILD` of the release
  and run `makepkg -si` next to it. Same menu entry, udev rules and blacklist as the `.deb`.
- **Linux `-lite` files:** the small build for single-board computers, with fewer modes
  ([BUILD_FEATURES.md](rusty-air-sdr/docs/BUILD_FEATURES.md)).
- **Android:** open the `.apk` on the phone and permit the installation ([ANDROID.md](rusty-air-sdr/docs/ANDROID.md)).
- Each file has a `.sha256` file with its checksum.

All releases are on the [releases page](https://github.com/ruslanjan/RustyAirSDR/releases).
If there is no file for your system, build from source (below).

## Build from source

You need Rust 1.95 or later. On Linux you also need the ALSA, xkbcommon and GL development packages:

```sh
sudo apt install libasound2-dev libxkbcommon-dev libgl-dev    # Debian, Ubuntu, Raspberry Pi OS
```

Then:

```sh
cd rusty-air-sdr
cargo run --release -p rusty-air-sdr-app                              # the window (binary `rustyairsdr`)
cargo run --release -p rusty-air-sdr-cli -- --list-modes              # the command line
cargo run --release -p rusty-air-sdr-cli -- --mode fm --rtl-usb 0 --center 100e6 --duration 30
```

On Windows, install the WinUSB driver for the radio once with [Zadig](https://zadig.akeo.ie).
More commands and the rules for a new mode are in [rusty-air-sdr/README.md](rusty-air-sdr/README.md).

### Single-board computers

- Always build with `--release`. A debug build is too slow for real-time signals.
- Use `rustyairsdr-cli` or `rustyairsdr-server` when you do not need a window. `rustyairsdr-server` is controlled from a web browser on the same network (`--lan` with a token).
- Use a low sample rate when the mode permits it (for example 1.024 MS/s or 2.048 MS/s on an RTL-SDR).

## Report a bug

Open an issue on **[github.com/ruslanjan/RustyAirSDR/issues](https://github.com/ruslanjan/RustyAirSDR/issues)**.
In the program, push **Copy diagnostics** and paste the text into the issue. Also tell us:

- what you did, what you expected, and what occurred,
- your operating system and your computer (for example "Raspberry Pi 4, 4 GB"),
- your radio, the frequency and the mode.

The program does not send crash reports. Logs are on your computer only (on Windows: `%LOCALAPPDATA%\RustyAirSDR\logs`).

## Contribute

Pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md). For this fork:

- A code file has a maximum of 512 lines. Split a larger file into modules (`python3 rusty-air-sdr/tools/check_line_limit.py` checks this).
- Run `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace --release` in `rusty-air-sdr/`.
- Run `tools/gate/run.sh` from the repository root (quick checks, no build).
- Sign your commits (`git commit -s`, Developer Certificate of Origin).
- When you port an upstream change, give the upstream commit in the commit message.

## Licence

RustyAirSDR is free software under the **GNU General Public License v3.0 or later** ([LICENSE](LICENSE)),
with an additional attribution term under GPL section 7(b) ([ADDITIONAL-TERMS.md](ADDITIONAL-TERMS.md)).
The About screen of the program shows, as the licence requires:

> Based on OnAir by Kristijonas Adomaitis - https://on-air.dev
>
> OnAir contributors: https://github.com/adswill/OnAir/blob/main/CONTRIBUTORS.md

Source files keep their copyright and licence notices. Third-party code keeps its own licence: see [THIRD_PARTY.md](THIRD_PARTY.md) and [REUSE.toml](REUSE.toml).
What to keep when you copy the code is in [NOTICE.md](NOTICE.md).

The name "OnAir" and the OnAir logo belong to Kristijonas Adomaitis and are not covered by the GPL ([TRADEMARKS.md](TRADEMARKS.md)).
RustyAirSDR is not the official OnAir project, and the upstream project does not endorse it.

## Credits

RustyAirSDR exists because of the work of **Kristijonas Adomaitis** and the **OnAir contributors**, who made OnAir SDR.
Thank you to all of them. The people are listed in [CONTRIBUTORS.md](CONTRIBUTORS.md).
The authors of the third-party code and data are listed in [THIRD_PARTY.md](THIRD_PARTY.md).
