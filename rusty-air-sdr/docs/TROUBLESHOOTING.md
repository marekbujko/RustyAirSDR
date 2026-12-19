# Troubleshooting

This page is for RustyAirSDR, the Rust port in `rusty-air-sdr`. Report a problem
that is not here at <https://github.com/ruslanjan/RustyAirSDR/issues>.
"Copy diagnostics" in the Source section of the left panel copies the data
that a report needs.

## The radio is not found

- Make sure that no other program uses the radio. Only one program can open
  an RTL-SDR.
- Windows: the RTL-SDR needs the WinUSB driver (Zadig). Linux: the user needs
  access to the USB device (the udev rules of `rtl-sdr`), and the kernel DVB
  driver must not hold the dongle.
- Select the radio in Source > Radio, then push "Refresh".

## bladeRF

- The bladeRF runs through Nuand's libbladeRF, which RustyAirSDR loads when
  it is installed: Nuand's Windows installer, the `libbladerf2` / `bladerf`
  package on Linux (with its udev rules), `brew install libbladerf` on
  macOS. Without it the radio is listed as "(needs libbladeRF)".
  `RUSTY_AIR_SDR_BLADERF_LIB=<file>` points at a library elsewhere.
- A bladeRF forgets its FPGA at power-off. When libbladeRF does not load it
  by itself, put Nuand's image (`hostedxA4.rbf`, `hostedxA9.rbf`,
  `hostedx40.rbf` or `hostedx115.rbf` from https://www.nuand.com/fpga_images/)
  in `~/RustyAirSDR/Data/bladeRF`, or give `fpga=<file>` in the radio's
  arguments.
- Receive only. Arguments: `port=1` for the bladeRF 2.0's RX2, `gainmode=agc`
  (or `slow`, `fast`, `hybrid`) for the radio's own AGC, `xb200=on` for a
  bladeRF 1 with the XB-200 transverter, `bias=on` for the bladeRF 2.0's
  antenna power. Not yet tested on a real bladeRF: please report what
  happens.

## A lab receiver is not found (Perseus, Tektronix RSA, Signal Hound, G33DDC)

These radios work through their makers' libraries, which the app loads when it
starts. Install the maker's software first: libperseus-sdr for the Perseus,
Tektronix's RSA API, Signal Hound's Spike or SDK (bb_api, sp_api, sm_api),
WiNRADiO's G33DDC software (Windows only). If the library is in another place,
point the app at it with `RUSTY_AIR_SDR_PERSEUS_LIB`, `RUSTY_AIR_SDR_RSA_LIB`
(or `RUSTY_AIR_SDR_RSA_DIR`), `RUSTY_AIR_SDR_BB_API_LIB`,
`RUSTY_AIR_SDR_SP_API_LIB`, `RUSTY_AIR_SDR_SM_API_LIB` (or
`RUSTY_AIR_SDR_SIGNALHOUND_DIR`). `RUSTY_AIR_SDR_NO_VENDOR_LIBS=1` turns them
all off. These drivers only receive, and a preamp is only switched on by you.

## There is no sound

- Tick "Hear this channel" in the Listen section.
- Look at the Mute button and the volume in the top bar.
- A red message at the right of the status bar tells you when the audio
  device did not open. Select another device in Radio > Audio output.

## The spectrum shows a spike at the centre

Set "DC spike" in Gain > Corrections to "Remove". If the signal that you want
is at the centre, tune the radio some kilohertz beside it and click the
signal in the spectrum.

## A mirror image of each signal

Tick "IQ correction" in Gain > Corrections.

## The mode says "searching"

- Make sure that the frequency in the top bar is that of the signal. Type a
  frequency: double-click the readout, type the MHz, push Enter.
- Look at the ADC level. If it is red, decrease the gain. If it is near zero,
  increase the gain or select "Radio AGC".
- Use the Identify button above the spectrum and click the signal.

## MP3 is not in the list of audio formats

MP3 recording needs the LAME library (`libmp3lame`). RustyAirSDR does not
include it. Install it, then start RustyAirSDR again:

- Linux: `sudo apt install libmp3lame0` (or the package of your system).
- macOS: `brew install lame`.
- Windows: put `libmp3lame.dll` (64-bit) in the codecs folder,
  `%LOCALAPPDATA%\RustyAirSDR\codecs`, or next to the program. The codecs
  folder of OnAir SDR (`%LOCALAPPDATA%\OnAir\codecs`) also works.
- Android: import `libmp3lame.so` with the codec import.

## The computer is slow

- View > Power and system > Low power draws the screen less often.
- Use a lower sample rate (Tuner > RATE) and a smaller FFT size (Settings > Spectrum and waterfall).
- Close the receivers that you do not use (the row at the bottom).
