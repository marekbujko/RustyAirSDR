# rusty-air-sdr-sdr

Radio drivers that are not in `rusty-air-sdr-source`: USB radios over `nusb`, network radios over TCP, UDP and WebSocket, and sound-card IQ over `cpal`. The engine opens a radio with `rusty_air_sdr_sdr::open(driver, args, rate)`. The app lists the radios with `list_devices()` and the driver keys with `drivers()`.

Platform package `sdr`: see [docs/PLATFORM_PLAN.md](../../docs/PLATFORM_PLAN.md).

## Drivers

| Key | Radio | Notes |
|---|---|---|
| `hackrf` | HackRF One, Jawbreaker, rad1o | RX and TX (`open_sink`). With no gain set, a software AGC sets the LNA and VGA. |
| `hackrf` + `use=vendor` | HackRF | Great Scott Gadgets' libhackrf, loaded at run time when installed (`rusty_air_sdr_vendor::native::hackrf`). Receive only; the amp is set off at open unless `amp=on`. |
| `rtlsdr` | RTL-SDR dongles | Our own USB driver (as `SourceKind::RtlUsb`), or with `use=vendor` the installed librtlsdr (osmocom or RTL-SDR Blog build, `rusty_air_sdr_vendor::native::rtlsdr`). `index=`, `gain=`, `ppm=`, `bias=on`. The app's RTL-SDR source shows the choice as its Driver list. |
| `airspy` | Airspy R2 and Mini | Real 12-bit samples to IQ (fs/4 shift, the half-band filter of libairspy). The requests and their order at open are those of libairspy. Gain modes: linearity, sensitivity, or by stage: a change of one stage sends only that stage. Antenna power is set at open to what the user chose (off unless `bias=on`), because the radio keeps it after another program. |
| `airspy` + `use=vendor` | Airspy R2 and Mini | Airspy's libairspy, loaded at run time when installed (the libhydrasdr wrapper of `rusty-air-sdr-hydrasdr`: the same API). Gain stages and antenna power as with the own driver. |
| `hydrasdr` | HydraSDR RFOne | The Airspy driver with the RFOne's requests (64-bit frequency, antenna power, three inputs `port=ant\|cable1\|cable2`, filter bandwidth), in the order of libhydrasdr. Antenna power goes only to the `ant` input. 12-bit real rates only. |
| `hydrasdr` + `use=vendor` | HydraSDR RFOne | The vendor's libhydrasdr, loaded at run time when installed (crate `rusty-air-sdr-hydrasdr`): the Driver list of the Source section, so that the user can fall back on it. |
| `airspyhf` | Airspy HF+ Dual, Discovery | Tunes in whole kHz; a software mixer does the rest (at zero-IF rates also the 5 kHz that keep the DC spike off the centre). At zero-IF rates the IQ balancer of libairspyhf, ported to Rust (`airspyhf/iqbalancer.rs`), removes the DC and the mirror image. The attenuator uses the steps that the radio lists (9 of 6 dB when it lists none). Applies the calibration in the radio's flash, which is only read. The preamp is off unless `preamp=on`. |
| `airspyhf` + `use=vendor` | Airspy HF+ Dual, Discovery | Airspy's libairspyhf, loaded at run time when installed (`rusty_air_sdr_vendor::native::airspyhf`): its own IQ correction and fine tuning. The attenuator steps come from the library when it can tell them. The preamp is set off at open unless `preamp=on`. |
| `rx888` | RX888 MkII | FX3 firmware upload (the user gives `firmware=SDDC_FX3.img`), HF and VHF inputs, real 16-bit DDC. |
| `bladerf` | bladeRF 1 (x40, x115), bladeRF 2.0 micro (xA4, xA9) | Through Nuand's libbladeRF, loaded at run time when installed (crate `rusty-air-sdr-bladerf`); FPGA image loaded when the radio has none (`fpga=` or `~/RustyAirSDR/Data/bladeRF`); `port=0\|1` (RX1/RX2), `gainmode=`, `xb200=on`, `bias=on`. Receive only. Not tested on a real bladeRF. |
| `mirics` | SDRplay RSP1 (and clones, USB id 1df7:2500) and MSi2500 + MSi001 TV sticks | Bulk USB, 14/12/10/8-bit formats. On Windows the radio needs the WinUSB driver (Zadig). Not the RSP1A, RSP1B, RSP2, RSPduo or RSPdx: those need SDRplay's API (use them through `sdrpp`). |
| `usrp` | Ettus USRP: B200, B210, B200mini, B205mini on USB (listed when found); USRP2, N2xx, X3xx, N3xx, E3xx by `addr=` | Through UHD, which the user installs (crate `rusty-air-sdr-uhd`, loaded at run time, not shipped); run `uhd_images_downloader` once. Receive only. `channel=` (B210: 0 = RF A, 1 = RF B), `antenna=RX2` or `TX/RX`, `bw=`, `wire=sc8`, `clock=external` or `gpsdo`, `time=`; other keys go to UHD as device arguments. With no gain set, the B2xx AGC. A channel with several gain elements shows one slider each. Without UHD the radio is not listed and opening it says what to install. |
| `limesdr` | LimeSDR-USB, LimeSDR Mini, LimeSDR Mini 2.0 | Through the LimeSuite library, loaded at run time (the user installs LimeSuite, or LimeSuiteNG's `limesuiteng-legacyapi`; the Mini 2.0 needs LimeSuite 23.11 or LimeSuiteNG). Code in the crate `rusty-air-sdr-lime`. Receive only. Gain 0-73 dB or LNA / TIA / PGA one by one; input by frequency or `port=LNAL/LNAH/LNAW`; HF below the LO through the NCO; `extref=` on the LimeSDR-USB. Without the library it is not listed, and opening it says what to install. |
| `funcube` | FUNcube Dongle Pro+ and Pro | Samples from the dongle's sound card (`cpal`, 192 / 96 kHz), commands over HID. Driver list (`use=`): our HID path over `nusb` (Windows: WinUSB on its Interface 2) or the system's HID driver (`hidapi`). Only safe commands are sent (no boot loader, flash or I2C). |
| `spyserver` | SpyServer | IQ in 8, 16 or float format. Sequence gaps are counted. |
| `kiwisdr` | KiwiSDR | 12 kHz IQ over WebSocket. |
| `openwebrx` | OpenWebRX | Audio (IMA ADPCM) to IQ. |
| `sdrpp` | SDR++ server | Uncompressed baseband. |
| `tci` | TCI (ExpertSDR, SunSDR) | IQ over WebSocket. |
| `hermeslite2`, `hpsdr` | Hermes-Lite 2, Red Pitaya (HPSDR protocol 1) | One receiver. |
| `iqstream` | Raw or framed IQ over TCP or UDP (multicast also) | cu8, cs8, cs16, cf32, little or big endian. |
| `bluefile` | An X-Midas BLUE file (type 1000 and 2000) | Source (`path=`, `loop=on`, `freq=`) and sink (`path=`, `kind=` B, I, L, F or D, `big=on`). Not a radio: the engine paces it. |
| `audio` | A sound card | Stereo IQ, or a real IF / AF output made IQ (USB, LSB). Optional feature `audio` (default on). |
| `perseus` | Microtelecom Perseus | Through libperseus-sdr, loaded at run time. `atten=` (dB, 10 dB steps), `dither=`, `presel=`, `preamp=on` (user only). |
| `rsa` | Tektronix RSA306B, RSA500A, RSA600A | Through Tektronix's RSA API, loaded at run time. Gain sets the reference level; the preamp stays off unless `preamp=on`. |
| `signalhound-bb`, `signalhound-sp`, `signalhound-sm` | Signal Hound BB60C/D, SP145, SM200/435 | Through Signal Hound's bb/sp/sm API, loaded at run time. Receive only. `clock=external` for a 10 MHz reference. |
| `g33ddc` | WiNRADiO G33DDC (Excalibur Pro) | Windows only, through G33DDCAPI.dll. DDC1 only; gain sets the attenuator in 3 dB steps, `preamp=on` (user only). |
| `soapy` | Any radio with a SoapySDR 0.8 module (LimeSDR, USRP, bladeRF, PlutoSDR ...) | The crate `rusty-air-sdr-soapy` loads SoapySDR at run time (not shipped). The arguments are SoapySDR's own (`driver=lime,serial=...`, `driver=remote,remote=tcp://host`) with `rate=`, `gain=`, `freq=`, `ppm=`, `antenna=`, `bias=on`, `amp=on`, `channel=`, `bw=` among them. Receive only. A gain element that is an amplifier (HackRF `AMP`) starts off and is switched only by the user. Radios with a driver of their own here are listed a second time, "... via SoapySDR", as the other driver to choose. Listing does not search the network (SoapyRemote is not asked). |

The arguments are `key=value` pairs, split by `,` or `;` (see `args.rs` and the module documentation of each driver). Examples:

- `serial=925f,rate=10M,bias=on`
- `host=kiwi.example.org,port=8073`
- `mode=real,if=12000,freq=14.074M`

Other parts:

- `gain`: gain helpers (port of `gain.cpp`, `optimise.cpp`). This includes the LNA/VGA split, signal measurement, ADC status, auto gain, gain sweep, the signal optimiser and the software AGC.
- `claims`: which receiver holds which radio (port of `device_claims.cpp`).
- `feed`: a bounded queue with drop counting, and the reader thread.
- `realiq`: real to IQ converters (fs/4 half-band, with the taps in `hb_kernel`; a decimating DDC).
- `guard`: the list of USB requests that the Airspy, Airspy HF+ and HydraSDR drivers may send. All others (flash, firmware, clock chip, tuner registers) are refused and not sent.

## C++ folders replaced

- `core/src/source`: `hackrf_usb.cpp`, `source_airspy.cpp`, `source_airspyhf.cpp`, `rx888_usb.h`, `source_rx888.cpp`, `native_realddc.h`, `mirics_usb.cpp`, `mirics_regs.cpp`, `source_spyserver.cpp`, `kiwisdr_proto.h`, `source_kiwisdr.cpp`, `openwebrx_proto.h`, `source_openwebrx.cpp`, `source_sdrpp.cpp`, `source_tci.cpp`, `source_hermeslite2.cpp`, `source_iqstream.cpp`, `source_audio.cpp`, `audio_if.cpp`, `gain.cpp`, `optimise.cpp`, `bluefile.cpp`, `source_usrp.cpp` (receive side, in `rusty-air-sdr-uhd`), `source_limesdr.cpp`, `lime_board.h` (in `rusty-air-sdr-lime`).
- `core/src/engine/device_claims.cpp`.

## Tests

`cargo test -p rusty-air-sdr-sdr`. Nothing downloads, and no radio is needed:

- Each USB driver runs against a fake device: a recorded control log and a channel that gives the sample blocks. The tests check the request order and values, the sample conversion, retune, the unplug report and the stop on drop.
- Each network protocol runs against a fake server on loopback: SpyServer, KiwiSDR, OpenWebRX, SDR++, TCI, HPSDR (UDP), and IQ stream (TCP and UDP). Some of these tests also check reconnects.
- BLUE files: a write and read back of each sample type in both byte orders, known headers, keywords, damaged headers and records.
- Pure parts: rate choice, gain tables, register maths, firmware image checks, BCD and ADPCM, the converters (tone in, tone out at the right offset).

All drivers are untested on real radios.

## Not ported

- HPSDR protocol 2 (`source_hpsdr2.cpp`) and more than one receiver on the Hermes-Lite 2.
- Airspy: the packed 12-bit transfer mode and the 10 Msps rate of the Mini.
- HydraSDR (own driver): the newer firmware's non-12-bit and direct-IQ rates, and the host decimated rates below 2.5 Msps (both in `libhydrasdr`).
- SDR++ server: changing the rate and gain through its menu (UI_ACTION).
- KiwiSDR waterfall stream. OpenWebRX waterfall.
- `autogain*.cpp` per-mode targets, `margin.cpp`, `agc.cpp`, `gain_cal.cpp`, `gain_meter.cpp`, `gain_opt.cpp`.
- Mirics isochronous transfers (only bulk on alternate setting 3 is used).
- RX888 Windows driver hints.
- Combined sources: `synth_group.cpp` (several radios joined into one wide span) and `diversity_source.cpp` (two radios aligned and combined). They need the wide-span stitcher of the engine; they fit better in the `wide` package.
- `synth_media.cpp` (pictures and sound for the test signal generator): not a radio.
- `core/src/esp32` (ESP32 Wi-Fi / nRF24 sensor link).
- Vendor-SDK radios (see the plan, section 4); until then, those with a SoapySDR module work through `soapy`.
- SoapySDR: transmitting, the driver's own settings (`getSettingInfo`), clock and time sources, the 8-bit wire format of the PlutoSDR, and the per-antenna list entries of `source_soapy.cpp`.

## Third-party facts

These were used as facts, not as code (two parts are code: the Airspy HF+ IQ balancer is a port of libairspyhf's `iqbalancer.c`, BSD-3-Clause, Youssef Touil and Leif Asbrink, its notice is in `src/airspyhf/iqbalancer.rs`; the half-band taps are the table of libairspy's `filters.h`, MIT, Youssef Touil, its notice is in `src/hb_kernel.rs`):

- The vendor requests and gain tables of the Airspy and Airspy HF+ come from libairspy and libairspyhf (BSD-3-Clause, Airspy).
- The HydraSDR RFOne requests follow rfone_host (libhydrasdr, MIT, Benjamin Vernoux).
- The KiwiSDR protocol follows kiwiclient (MIT).
- The OpenWebRX protocol follows OpenWebRX.
- The RX888 protocol follows SDDC_Driver / ExtIO_sddc (MIT).
- The Mirics register layout follows libmirisdr (GPL-2.0-or-later).

The RX888 firmware image is not shipped.
