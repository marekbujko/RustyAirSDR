// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The cases of the HF bench: the recordings and the modes' test signals.

/// How the signal sits under the receiver.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Audio of a USB receiver: the dial is under the audio.
    Usb,
    /// The same, received in LSB (the spectrum mirrored, below the dial).
    Lsb,
    /// Audio of an AM receiver: modulated onto a carrier again.
    Am,
    /// A keyed tone of a CW receiver: tuned on the carrier.
    Cw,
    /// A mode's own test signal (complex, centred), tuned on it.
    Gen,
}

pub struct Case {
    /// The recording (a file in --audio) or the mode's id.
    pub src: &'static str,
    pub kind: Kind,
    /// Names that count as right (a candidate's name).
    pub ok: &'static [&'static str],
    /// The mode the user would tune it in, for the width of "Tuned channel".
    pub rx: &'static str,
    /// The highest audio frequency kept, Hz.
    pub audio_max: f64,
    /// The RF of the dial, MHz.
    pub mhz: f64,
}

pub const fn c(
    src: &'static str,
    kind: Kind,
    ok: &'static [&'static str],
    rx: &'static str,
    audio_max: f64,
    mhz: f64,
) -> Case {
    Case {
        src,
        kind,
        ok,
        rx,
        audio_max,
        mhz,
    }
}

pub use Kind::*;

pub const OLIVIA: &[&str] = &["Olivia", "Contestia"];
pub const PSK: &[&str] = &["PSK31", "PSK63", "PSK125"];
pub const SSB: &[&str] = &[
    "SSB voice",
    "Upper sideband (USB)",
    "Lower sideband (LSB)",
    "USB",
    "LSB",
];
pub const AM: &[&str] = &["AM broadcast", "AM", "AM voice"];
pub const DRM: &[&str] = &["DRM", "HamDRM"];

pub const CASES: &[Case] = &[
    // recordings: the audio of a receiver, as the wiki and WSJT-X keep them
    c("Cw_morse", Usb, &["CW"], "usb", 3000.0, 7.0255),
    c("CW_massive", Usb, &["CW"], "usb", 3000.0, 7.0105),
    c("OverlappingCWmorse", Usb, &["CW"], "usb", 3000.0, 14.0305),
    c("RTTY_170Hz_100Bd", Usb, &["RTTY"], "usb", 3000.0, 14.0835),
    c("RTTY_450Hz_50Bd", Usb, &["RTTY"], "usb", 3000.0, 7.8),
    c("RTTY_850Hz_50Bd", Usb, &["RTTY"], "usb", 3000.0, 10.1),
    c("RTTY_85Hz_45.45Bd", Usb, &["RTTY"], "usb", 3000.0, 14.085),
    c("BPSK31a", Usb, PSK, "usb", 3000.0, 14.070),
    c("Multiple_BPSK-31", Usb, PSK, "usb", 3000.0, 7.070),
    c("BPSK63", Usb, PSK, "usb", 3000.0, 14.071),
    c("Olivia_16-500", Usb, OLIVIA, "usb", 3000.0, 14.0725),
    c("Olivia_32-1000", Usb, OLIVIA, "usb", 3000.0, 7.0725),
    c("Olivia_8-250", Usb, OLIVIA, "usb", 3000.0, 3.583),
    c("Contestia_16-500", Usb, OLIVIA, "usb", 3000.0, 14.0725),
    c("Contestia_8-250", Usb, OLIVIA, "usb", 3000.0, 7.0725),
    c("FT8audio", Usb, &["FT8"], "usb", 3200.0, 14.074),
    c("FT8_on_20m", Usb, &["FT8"], "usb", 3200.0, 14.074),
    c(
        "wsjtx_FT8_210703_133430",
        Usb,
        &["FT8"],
        "usb",
        3200.0,
        14.074,
    ),
    c("FT4_on_10m", Usb, &["FT4"], "usb", 3200.0, 28.180),
    c(
        "FT4_2020-02-16T16_22_52Z_14080.62_usb",
        Usb,
        &["FT4"],
        "usb",
        3200.0,
        14.080,
    ),
    c(
        "wsjtx_FT4_000000_000002",
        Usb,
        &["FT4"],
        "usb",
        3200.0,
        14.080,
    ),
    c("WSPR_audio", Usb, &["WSPR"], "usb", 3200.0, 14.0956),
    c("JT65A", Usb, &["JT65"], "usb", 3200.0, 14.076),
    c("MFSK_16", Usb, &["MFSK"], "usb", 3000.0, 14.0725),
    c(
        "DominoEX_11Bd",
        Usb,
        &["DominoEX", "THOR"],
        "usb",
        3000.0,
        14.0725,
    ),
    c("THOR11", Usb, &["THOR", "DominoEX"], "usb", 3000.0, 14.0725),
    c("FeldHell", Usb, &["Hellschreiber"], "usb", 3000.0, 14.0725),
    c("USB_Sound", Usb, SSB, "usb", 3000.0, 14.250),
    c("USB_Sound", Lsb, SSB, "lsb", 3000.0, 7.180),
    c("EAM_Sound", Usb, SSB, "usb", 3000.0, 8.992),
    c("AM_Sound", Am, AM, "am", 4500.0, 6.070),
    c(
        "Websdr_recording_2015-10-11T01-26-53Z_7335.1kHz",
        Am,
        AM,
        "am",
        4500.0,
        7.3351,
    ),
    c(
        "Digital_Radio_Mondiale_USB",
        Usb,
        DRM,
        "usb",
        12000.0,
        9.990,
    ),
    c("DRM_Sound", Usb, DRM, "usb", 12000.0, 11.990),
    // the modes' own test signals
    c("cw", Cw, &["CW"], "cw", 0.0, 7.025),
    c("ft8", Gen, &["FT8"], "ft8", 0.0, 14.074),
    c("ft4", Gen, &["FT4"], "ft4", 0.0, 14.080),
    c("wspr", Gen, &["WSPR"], "wspr", 0.0, 14.0956),
    c("jt65", Gen, &["JT65"], "jt65", 0.0, 14.076),
    c("psk31", Gen, PSK, "psk31", 0.0, 14.070),
    c("rtty", Gen, &["RTTY"], "rtty", 0.0, 14.085),
    c("olivia", Gen, OLIVIA, "olivia", 0.0, 14.0725),
    c("contestia", Gen, OLIVIA, "contestia", 0.0, 14.1095),
    c("mfsk", Gen, &["MFSK"], "mfsk", 0.0, 14.0785),
    c(
        "dominoex",
        Gen,
        &["DominoEX", "THOR"],
        "dominoex",
        0.0,
        14.0715,
    ),
    c("thor", Gen, &["THOR", "DominoEX"], "thor", 0.0, 14.077),
    c(
        "hellschreiber",
        Gen,
        &["Hellschreiber"],
        "hellschreiber",
        0.0,
        14.063,
    ),
    c("hamdrm", Gen, DRM, "hamdrm", 0.0, 14.233),
    c("usb", Gen, SSB, "usb", 0.0, 14.200),
    c("lsb", Gen, SSB, "lsb", 0.0, 7.100),
    c("drm", Gen, DRM, "drm", 0.0, 9.990),
    c("am", Gen, AM, "am", 0.0, 6.070),
];
