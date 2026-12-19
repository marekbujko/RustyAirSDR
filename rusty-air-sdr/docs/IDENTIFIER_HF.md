# The signal identifier on HF

How the identifier names narrow HF signals (CW, RTTY, PSK31, the MFSK modes,
FT8 / FT4, SSB voice, AM, DRM), how that is measured, and what it still gets
wrong.

## What it does with a narrow channel

"Tuned channel" and a click on the spectrum name one channel: the main
receiver's (for USB the 2.7 kHz above the dial, for LSB below it, for CW the
narrow filter on the carrier) or the clicked signal. On a radio's wide span
(192 kS/s to 10 MS/s) a 50 Hz FT8 signal or a CW carrier is a few FFT bins,
and the old path named the strongest thing in a much wider region (a 197 kHz
"OFDM, HamDRM" for a CW signal in LSB).

Now (`sigid/zoom.rs`):

1. The channel is brought to baseband and resampled to a narrow rate (four
   times its width, at least 24 kS/s), so the regions are found in bins of a
   few Hz.
2. The strongest signal that reaches into the channel is the one named.
3. The two tones of RTTY with a wide shift (450 / 850 Hz) are separate
   regions in fine bins: a partner whose level goes up when the first one's
   goes down, flipping many times a second, with a steady sum, is joined to
   it (`tones::fsk_partner`). Two FT8 stations in consecutive slots flip only
   once and are not joined.
4. Speech and AM fall apart into harmonics and a carrier in fine bins. In
   bins of 40 Hz they are one region again; in a voice channel (1.8 kHz or
   wider, below 30 MHz) all of the channel over the noise is tried too. Such
   a region counts as one signal when its pieces come and go together (their
   levels over 100 ms correlate and do vary), or for AM a carrier in the
   middle with sound on both sides.

Then the signal's tones are measured (`sigid/tones.rs`): frames as long as
one symbol hold nearly all of their energy in one bin; the frames' peaks lie
on the tone grid. One place keyed on and off is CW, two places far apart are
FSK, three or more on a grid are MFSK (spacing, symbol rate, number of
tones). `sigid/hf_rules.rs` scores those against the table: the tone spacing
of the row (Olivia 31.25 / 62.5 Hz, MFSK16 15.625 Hz, FT8 6.25 Hz, FT4
20.833 Hz, ...), its number of tones, a keyed carrier for CW, the usual RTTY
shifts, and the dial frequencies of the FT8 / FT4 / JT65 / WSPR / PSK31
windows. A voice is told from digital signals by its level in 20 ms blocks,
which comes and goes with the syllables.

"All signals" on an HF span (below 30 MHz) finds regions in bins of
fs / 16384 (at least 5 Hz) and names each narrow one as a click would.

## Measuring it

```
cargo run --profile ci -p rusty-air-sdr-wide --example hf_bench -- \
    --audio DIR [--fs 192000] [--only NAME] [--verbose]
```

Each recording (receiver audio, raw f32 mono 48 kHz:
`ffmpeg -i X.mp3 -ac 1 -ar 48000 -f f32le X.f32`) and each mode's own test
signal is put into a span among 24 other HF signals (CW, speech, RTTY,
carriers) at 25, 10 and 0 dB SNR in 2.5 kHz, at a different place and dial
each time, and identified the three ways the panel does: Tuned channel (in
the mode the user would pick: USB, LSB, CW, AM), a click on its strongest
bin, and All signals. 52 cases x 3 levels = 156 runs. The slot modes' test
signals are taken from the start of their slot, so runs repeat.

Recordings: the Signal Identification Wiki
(`https://www.sigidwiki.com/wiki/Special:FilePath/<file>`): AM_Sound.mp3,
BPSK31a.mp3, BPSK63.mp3, CW_massive.mp3, Contestia_16-500.mp3,
Contestia_8-250.mp3, Cw_morse.mp3, DRM_Sound.mp3,
Digital_Radio_Mondiale_USB.mp3, DominoEX_11Bd.mp3, EAM_Sound.mp3,
FT4_2020-02-16T16_22_52Z_14080.62_usb.wav, FT4_on_10m.ogg, FT8_on_20m.ogg,
FT8audio.mp3, FeldHell.mp3, JT65A.mp3, MFSK_16.mp3, Multiple_BPSK-31.mp3,
Olivia_16-500.mp3, Olivia_32-1000.mp3, Olivia_8-250.mp3,
OverlappingCWmorse.mp3, RTTY_170Hz_100Bd.mp3, RTTY_450Hz_50Bd.mp3,
RTTY_850Hz_50Bd.mp3, RTTY_85Hz_45.45Bd.mp3, THOR11.mp3, USB_Sound.mp3,
WSPR_audio.mp3, Websdr_recording_2015-10-11T01-26-53Z_7335.1kHz.mp3; and the
WSJT-X samples FT8/210703_133430.wav and FT4/000000_000002.wav
(`https://raw.githubusercontent.com/saitohirga/WSJT-X/master/samples/`).

## Results

Top-1 right, of 156 runs (tuned / click / all):

| | 192 kS/s | 2.048 MS/s |
|---|---|---|
| before (main at 2026-12-17) | 17 / 17 / 7 | 22 / 23 / 10 |
| now | 69 / 66 / 66 | 76 / 74 / 63 |

The survey of every mode's test signal (`cargo test --release -p
rusty-air-sdr-wide --lib sigid -- --ignored survey --nocapture`): main top1
130, top3 146 of 407; now 138 and 156. One mode dropped: ARDOP (4FSK, now
read as 4 tones and third, behind Olivia / Contestia).

Per signal at 192 kS/s, tuned / click / all, before -> now:

| signal | runs | before | now |
|---|---|---|---|
| RTTY | 15 | 0 / 1 / 1 | 15 / 15 / 15 |
| Olivia / Contestia | 21 | 8 / 6 / 1 | 19 / 17 / 16 |
| PSK31 / 63 | 12 | 5 / 5 / 2 | 6 / 6 / 7 |
| DominoEX | 6 | 0 / 0 / 0 | 6 / 6 / 6 |
| THOR | 6 | 0 / 0 / 0 | 3 / 3 / 3 |
| CW | 12 | 0 / 0 / 0 | 5 / 5 / 5 |
| FT8 | 12 | 0 / 0 / 0 | 3 / 3 / 3 |
| FT4 | 12 | 0 / 0 / 0 | 3 / 3 / 3 |
| AM broadcast | 9 | 0 / 0 / 0 | 4 / 2 / 2 |
| DRM | 12 | 4 / 5 / 3 | 3 / 4 / 4 |
| SSB voice | 15 | 0 / 0 / 0 | 2 / 2 / 2 |
| MFSK16, Hellschreiber, JT65, WSPR | 24 | 0 | 0 |

## What is still wrong

- SSB voice in USB is mostly named from one strong harmonic (CW, THOR). The
  same recording in LSB is right at 25 and 10 dB.
- A passband full of FT8 stations (the real 20 m recordings) is named from
  one of them only part of the time; a lone FT8 signal is right.
- MFSK16 is measured right (16 tones 15.6 Hz apart) but THOR / DominoEX 16
  have the same grid; it comes third.
- AM at 10 dB and below is a carrier only: its sidebands are under the noise.
- WSPR and JT65 send for 110 s / 47 s at a few baud: the 2 s capture holds
  too few symbols to see their grid.
- The "usb" and "lsb" test signals of the bench are steady tones, not voice;
  they cannot be named as voice and count as misses (6 runs).
