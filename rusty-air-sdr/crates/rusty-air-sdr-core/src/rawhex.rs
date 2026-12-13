// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Kristijonas Adomaitis and OnAir contributors

//! The raw bytes of a decode (the frame or message as received, after the
//! error check) and their hex text.
//!
//! A receiver puts them in [`Decode::raw`](crate::Decode::raw) with
//! [`Decode::with_raw`](crate::Decode::with_raw). Many receivers already
//! give them as a hex field (`hex`, `raw_hex`, `payload_hex` ...);
//! [`raw_of`] reads those too, so the hex view and the exports work for
//! them without a change in the receiver.

use std::borrow::Cow;

/// The field keys that hold raw bytes as hex text, best first. A field of
/// one of these keys that is not hex (`raw = true`, a text) is skipped.
pub const RAW_KEYS: [&str; 7] = [
    "raw_hex",
    "frame_hex",
    "payload_hex",
    "data_hex",
    "hex",
    "raw",
    "payload",
];

/// Bytes as compact upper-case hex ("8D4840D6").
pub fn to_hex(b: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789ABCDEF";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(D[usize::from(x >> 4)] as char);
        s.push(D[usize::from(x & 15)] as char);
    }
    s
}

/// Bits (one per byte, 0 or 1) packed into bytes, the first bit as the top
/// bit of the first byte; a last byte that is not full is padded with zeros.
pub fn pack_bits(bits: &[u8]) -> Vec<u8> {
    bits.chunks(8)
        .map(|c| {
            c.iter()
                .enumerate()
                .fold(0u8, |a, (i, &b)| a | (b & 1) << (7 - i))
        })
        .collect()
}

/// Hex text as bytes. Spaces, `:`, `-` and `_` between digits and a leading
/// `0x` are allowed. None: not hex, an odd digit count, or empty.
pub fn parse_hex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    let mut out = Vec::with_capacity(s.len() / 2);
    let mut hi: Option<u8> = None;
    for c in s.chars() {
        if matches!(c, ' ' | ':' | '-' | '_') {
            if hi.is_some() && c != ' ' {
                // a separator in the middle of a byte ("A:B")
                return None;
            }
            continue;
        }
        let v = c.to_digit(16)? as u8;
        match hi.take() {
            Some(h) => out.push(h << 4 | v),
            None => hi = Some(v),
        }
    }
    (hi.is_none() && !out.is_empty()).then_some(out)
}

/// The raw bytes of a decode: `raw` when the receiver set it, otherwise the
/// first field of [`RAW_KEYS`] that holds hex text. None: the decode has none.
pub fn raw_of<'a>(raw: &'a [u8], fields: &[(String, String)]) -> Option<Cow<'a, [u8]>> {
    if !raw.is_empty() {
        return Some(Cow::Borrowed(raw));
    }
    RAW_KEYS.iter().find_map(|key| {
        fields
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(key))
            .find_map(|(_, v)| parse_hex(v))
            .map(Cow::Owned)
    })
}

/// A hex dump: offset, 16 bytes in hex and the bytes as text (`.` for a
/// byte that is not printable ASCII), one line per 16 bytes.
///
/// ```text
/// 0000  8D 48 40 D6 20 2C C3 71  C3 2C E0 57 60 98        |.H@. ,.q.,.W`.|
/// ```
pub fn dump(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(16) * 78);
    for (i, line) in b.chunks(16).enumerate() {
        s.push_str(&format!("{:04X} ", i * 16));
        for j in 0..16 {
            if j == 8 {
                s.push(' ');
            }
            match line.get(j) {
                Some(x) => s.push_str(&format!(" {x:02X}")),
                None => s.push_str("   "),
            }
        }
        s.push_str("  |");
        s.extend(line.iter().map(|&x| {
            if x.is_ascii_graphic() || x == b' ' {
                x as char
            } else {
                '.'
            }
        }));
        s.push_str("|\n");
    }
    s
}

/// `Decode::raw` in JSON: hex text, not an array of numbers.
pub(crate) mod serde_hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::to_hex(b))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        if s.is_empty() {
            return Ok(Vec::new());
        }
        super::parse_hex(&s).ok_or_else(|| D::Error::custom("raw: not hex"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(k: &str, v: &str) -> (String, String) {
        (k.to_owned(), v.to_owned())
    }

    #[test]
    fn hex_round_trip() {
        let b = [0x8d, 0x48, 0x00, 0xff];
        assert_eq!(to_hex(&b), "8D4800FF");
        assert_eq!(parse_hex("8d4800ff").unwrap(), b);
        assert_eq!(parse_hex("8D 48 00 FF").unwrap(), b);
        assert_eq!(parse_hex("0x8d:48:00:ff").unwrap(), b);
        assert_eq!(parse_hex("8D4"), None);
        assert_eq!(parse_hex("true"), None);
        assert_eq!(parse_hex(""), None);
        assert_eq!(parse_hex("8:D48"), None);
    }

    #[test]
    fn bits_packed() {
        assert_eq!(pack_bits(&[1, 0, 0, 0, 1, 1, 0, 1, 1, 1]), vec![0x8d, 0xc0]);
        assert!(pack_bits(&[]).is_empty());
    }

    #[test]
    fn raw_from_fields() {
        let fields = vec![f("raw", "true"), f("hex", "8D4840D6")];
        assert_eq!(&*raw_of(&[], &fields).unwrap(), &[0x8d, 0x48, 0x40, 0xd6]);
        assert_eq!(&*raw_of(&[1, 2], &fields).unwrap(), &[1, 2]);
        assert!(raw_of(&[], &[f("text", "ABCD")]).is_none());
        assert!(raw_of(&[], &[f("raw", "ZCZC-WXR")]).is_none());
    }

    #[test]
    fn dump_lines() {
        let b: Vec<u8> = (0x41..0x41 + 18).collect();
        let d = dump(&b);
        let lines: Vec<&str> = d.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("0000  41 42 43 44 45 46 47 48  49 4A"));
        assert!(lines[0].ends_with("|ABCDEFGHIJKLMNOP|"));
        assert!(lines[1].starts_with("0010  51 52"));
        assert!(lines[1].ends_with("|QR|"));
        // the text column starts at the same place on a short last line
        assert_eq!(lines[0].find('|'), lines[1].find('|'));
        assert!(dump(&[0, 0x7f]).ends_with("|..|\n"));
    }
}
