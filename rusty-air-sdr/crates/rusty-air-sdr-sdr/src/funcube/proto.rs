// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The FUNcube Dongle HID commands. One 64-byte report goes out (the command
//! number, then its arguments, little endian); one comes back: the command
//! number, 1 for done (0 for refused), then the answer. The numbers are those
//! of the published command lists (`fcdhidcmd.h` of qthid for the Pro,
//! `fcdcmd.h` of gr-fcdproplus for the Pro+); no code is copied.
//!
//! Only the commands in [`ALLOWED`] are ever sent. The dongle also takes
//! commands that reset it into its boot loader, erase or write its flash, or
//! write its tuner over I2C: the driver has no way to send those.

/// Commands of the application firmware.
pub mod cmd {
    /// Answers "FCDAPP 20.03 Brd 1.0 No blk" (application) or "FCDBL" (boot loader).
    pub const QUERY: u8 = 1;
    pub const SET_FREQ_HZ: u8 = 101;
    pub const GET_FREQ_HZ: u8 = 102;
    pub const SET_LNA_GAIN: u8 = 110;
    pub const SET_MIXER_GAIN: u8 = 114;
    /// Pro+: the IF gain 0..59 dB. Pro: IF gain 1 (-3 / +6 dB).
    pub const SET_IF_GAIN: u8 = 117;
    /// Pro only: IF gain 2 (0, 3, 6, 9 dB).
    pub const SET_IF_GAIN2: u8 = 120;
    pub const SET_BIAS_TEE: u8 = 126;
    pub const GET_LNA_GAIN: u8 = 150;
    pub const GET_MIXER_GAIN: u8 = 154;
    pub const GET_IF_GAIN: u8 = 157;
    pub const GET_IF_GAIN2: u8 = 160;
    pub const GET_BIAS_TEE: u8 = 166;
}

/// Every command the driver may send. Not here, never sent: 8 and 24..28
/// (boot loader, flash), 200 and 201 (I2C), 255 (reset to the boot loader).
pub const ALLOWED: [u8; 13] = [
    cmd::QUERY,
    cmd::SET_FREQ_HZ,
    cmd::GET_FREQ_HZ,
    cmd::SET_LNA_GAIN,
    cmd::SET_MIXER_GAIN,
    cmd::SET_IF_GAIN,
    cmd::SET_IF_GAIN2,
    cmd::SET_BIAS_TEE,
    cmd::GET_LNA_GAIN,
    cmd::GET_MIXER_GAIN,
    cmd::GET_IF_GAIN,
    cmd::GET_IF_GAIN2,
    cmd::GET_BIAS_TEE,
];

pub const REPORT_LEN: usize = 64;

/// The way to the dongle's HID interface: one report out, its answer back.
pub trait HidLink: Send {
    /// Sends `report` and returns the dongle's answer (waits at most about 1 s).
    fn exchange(
        &mut self,
        report: &[u8; REPORT_LEN],
    ) -> std::result::Result<[u8; REPORT_LEN], String>;
}

/// The report of command `c` with `args`. None for a command not in [`ALLOWED`].
pub fn report(c: u8, args: &[u8]) -> Option<[u8; REPORT_LEN]> {
    if !ALLOWED.contains(&c) || args.len() >= REPORT_LEN {
        return None;
    }
    let mut r = [0u8; REPORT_LEN];
    r[0] = c;
    r[1..=args.len()].copy_from_slice(args);
    Some(r)
}

/// Sends command `c` and returns the answer after the two status bytes.
pub fn send(link: &mut dyn HidLink, c: u8, args: &[u8]) -> std::result::Result<Vec<u8>, String> {
    let r = report(c, args).ok_or_else(|| format!("command {c} is not one the driver sends"))?;
    let a = link.exchange(&r)?;
    if a[0] != c {
        return Err(format!(
            "the dongle answered command {} to command {c}",
            a[0]
        ));
    }
    if a[1] != 1 {
        return Err(format!("the dongle refused command {c}"));
    }
    Ok(a[2..].to_vec())
}

/// What the query answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Firmware {
    /// The application, with its text ("FCDAPP 20.03 Brd 1.0 No blk").
    App(String),
    /// The boot loader: the dongle has no working firmware now.
    BootLoader,
}

pub fn query(link: &mut dyn HidLink) -> std::result::Result<Firmware, String> {
    let a = send(link, cmd::QUERY, &[])?;
    let end = a.iter().position(|&b| b == 0).unwrap_or(a.len()).min(40);
    let text: String = a[..end]
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '?'
            }
        })
        .collect();
    if text.starts_with("FCDBL") {
        Ok(Firmware::BootLoader)
    } else if text.starts_with("FCDAPP") {
        Ok(Firmware::App(text))
    } else {
        Err(format!("the dongle answered the query with \"{text}\""))
    }
}

/// Tunes to `hz`; returns the frequency the dongle set.
pub fn set_freq(link: &mut dyn HidLink, hz: u32) -> std::result::Result<u32, String> {
    let a = send(link, cmd::SET_FREQ_HZ, &hz.to_le_bytes())?;
    let got = u32::from_le_bytes([a[0], a[1], a[2], a[3]]);
    Ok(if got == 0 { hz } else { got })
}

/// Sets a one-byte setting.
pub fn set_byte(link: &mut dyn HidLink, c: u8, v: u8) -> std::result::Result<(), String> {
    send(link, c, &[v]).map(|_| ())
}

/// Reads a one-byte setting.
pub fn get_byte(link: &mut dyn HidLink, c: u8) -> std::result::Result<u8, String> {
    send(link, c, &[]).map(|a| a[0])
}

/// FUNcube Dongle Pro LNA gain: the firmware's code and the gain in dB.
pub const PRO_LNA: [(u8, f32); 13] = [
    (0, -5.0),
    (1, -2.5),
    (4, 0.0),
    (5, 2.5),
    (6, 5.0),
    (7, 7.5),
    (8, 10.0),
    (9, 12.5),
    (10, 15.0),
    (11, 17.5),
    (12, 20.0),
    (13, 25.0),
    (14, 30.0),
];

/// The Pro LNA code nearest to `db`.
pub fn pro_lna_code(db: f32) -> u8 {
    let db = if db.is_finite() { db } else { 20.0 };
    PRO_LNA
        .iter()
        .min_by(|a, b| (a.1 - db).abs().total_cmp(&(b.1 - db).abs()))
        .map_or(12, |e| e.0)
}

/// The gain in dB of Pro LNA code `code` (None: not a code of the table).
pub fn pro_lna_db(code: u8) -> Option<f32> {
    PRO_LNA.iter().find(|e| e.0 == code).map(|e| e.1)
}
