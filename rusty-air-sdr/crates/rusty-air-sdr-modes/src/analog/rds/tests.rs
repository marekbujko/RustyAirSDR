// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the RDS data layer.

use super::ec::BURSTS;
use super::*;

#[test]
fn checkword_and_offsets() {
    for off in OFFSETS {
        assert_eq!(syndrome(encode_block(0x1234, off)), off);
    }
    // a one-bit error never gives a valid syndrome of the same position
    let b = encode_block(0xC201, OFFSET_A);
    for i in 0..26 {
        assert_ne!(syndrome(b ^ (1 << i)), OFFSET_A);
    }
}

#[test]
fn encoder_to_decoder() {
    let mut enc = RdsEncoder::new(0xC201, 10, "ONAIR RS", "RustyAirSDR test signal");
    let mut dec = RdsDecoder::default();
    let mut bits = Vec::new();
    // start in the middle of a block
    for _ in 0..80 {
        enc.next_group(&mut bits);
    }
    let mut prev = false;
    let mut ev = Vec::new();
    for &d in &bits[13..] {
        dec.push_bit(d ^ prev);
        prev = d;
        ev.extend(dec.drain_events());
    }
    assert!(
        ev.contains(&RdsEvent::Ps {
            pi: Some(0xC201),
            ps: "ONAIR RS".into()
        }),
        "{ev:?}"
    );
    assert!(
        ev.contains(&RdsEvent::Rt {
            pi: Some(0xC201),
            rt: "RustyAirSDR test signal".into()
        }),
        "{ev:?}"
    );
    assert_eq!(ev.len(), 2, "{ev:?}");
    assert_eq!(dec.pty, 10);
}

/// The data bits of `n` groups of the test encoder (differential decoding done).
fn data_bits(enc: &mut RdsEncoder, n: usize) -> Vec<bool> {
    let mut ch = Vec::new();
    for _ in 0..n {
        enc.next_group(&mut ch);
    }
    let mut prev = false;
    ch.iter()
        .map(|&d| {
            let b = d ^ prev;
            prev = d;
            b
        })
        .collect()
}

#[test]
fn burst_syndromes_are_unique_and_not_offsets() {
    for (i, &(s, _)) in BURSTS.iter().enumerate() {
        assert_ne!(s, 0);
        for &(t, _) in &BURSTS[i + 1..] {
            assert_ne!(s, t);
        }
    }
}

#[test]
fn one_and_two_bit_bursts_are_corrected() {
    let offs = [OFFSET_A, OFFSET_B, OFFSET_C, OFFSET_D];
    for (pos, off) in offs.into_iter().enumerate() {
        let b = encode_block(0xA5C3, off);
        for &(_, pat) in &BURSTS {
            let bad = b ^ pat;
            assert_eq!(
                ec::correct(bad, syndrome(bad), pos),
                Some(b),
                "pos {pos} pat {pat:x}"
            );
        }
    }
    // C' in position 2
    let b = encode_block(0x1234, OFFSET_C2);
    assert_eq!(ec::correct(b ^ 0x300, syndrome(b ^ 0x300), 2), Some(b));
}

/// One wrong channel symbol in every group (two wrong data bits, each time
/// at another place): without the correction no group would pass.
#[test]
fn damaged_groups_decode_after_a_repeat() {
    let mut enc = RdsEncoder::new(0xC201, 10, "ONAIR RS", "Error correction");
    let mut bits = data_bits(&mut enc, 200);
    // the first 20 groups stay clean (acquisition), then blocks B or D of each group
    for g in 20..200 {
        let block = if g % 2 == 0 { 1 } else { 3 };
        let at = g * 104 + block * 26 + (g * 7) % 25;
        bits[at] ^= true;
        bits[at + 1] ^= true;
    }
    let mut dec = RdsDecoder::default();
    let mut ev = Vec::new();
    for &b in &bits[..20 * 104] {
        dec.push_bit(b);
    }
    let clean_groups = dec.groups;
    dec.ps.clear();
    dec.rt.clear();
    for &b in &bits[20 * 104..] {
        dec.push_bit(b);
        ev.extend(dec.drain_events());
    }
    assert!(dec.synced());
    assert_eq!(dec.blocks_bad, 0);
    assert_eq!(dec.blocks_corrected, 180);
    // most damaged groups are used: each one came before (clean or corrected)
    assert!(
        dec.groups - clean_groups > 150,
        "{}",
        dec.groups - clean_groups
    );
    assert_eq!(dec.ps, "ONAIR RS");
    assert_eq!(dec.rt, "Error correction");
    assert_eq!(dec.pi, Some(0xC201));
}

/// A corrected group that never came before is not used.
#[test]
fn a_single_corrected_group_is_not_used() {
    let mut enc = RdsEncoder::new(0x1234, 3, "STATION1", "Text one");
    let bits = data_bits(&mut enc, 40);
    let mut dec = RdsDecoder::default();
    for &b in &bits {
        dec.push_bit(b);
    }
    let groups = dec.groups;
    // a group of another station, with a one-bit error in block D
    let mut other = RdsEncoder::new(0x1234, 3, "CHANGED!", "Text one");
    let mut ob = data_bits(&mut other, 1);
    ob[3 * 26 + 5] ^= true;
    // the first data bit depends on the last channel bit of the stream before: skip block A
    for &b in &ob[26..] {
        dec.push_bit(b);
    }
    assert_eq!(dec.blocks_corrected, 1);
    assert_eq!(dec.groups, groups);
    assert_eq!(dec.ps, "STATION1");
}

/// The data bits of one group of blocks A, B, C (or C' in version B) and D.
fn group_bits(blocks: [u16; 4], out: &mut Vec<bool>) {
    let c_off = if (blocks[1] >> 11) & 1 == 1 {
        OFFSET_C2
    } else {
        OFFSET_C
    };
    for (info, off) in blocks
        .into_iter()
        .zip([OFFSET_A, OFFSET_B, c_off, OFFSET_D])
    {
        let w = encode_block(info, off);
        out.extend((0..26).rev().map(|i| (w >> i) & 1 == 1));
    }
}

/// Group 0A: segment `seg` of the name `ps`.
fn ps_group(pi: u16, ps: &[u8; 8], seg: usize, out: &mut Vec<bool>) {
    let d = u16::from_be_bytes([ps[seg * 2], ps[seg * 2 + 1]]);
    group_bits([pi, seg as u16, 0xE0CD, d], out);
}

/// Group 2A: segment `seg` of the radiotext `rt` (padded with spaces) with flag `ab`.
fn rt_group(pi: u16, rt: &[u8], ab: bool, seg: usize, out: &mut Vec<bool>) {
    let mut t = [b' '; 64];
    t[..rt.len()].copy_from_slice(rt);
    t[rt.len()] = 0x0D;
    let s = &t[seg * 4..seg * 4 + 4];
    let b = (2 << 12) | ((ab as u16) << 4) | seg as u16;
    group_bits(
        [
            pi,
            b,
            u16::from_be_bytes([s[0], s[1]]),
            u16::from_be_bytes([s[2], s[3]]),
        ],
        out,
    );
}

fn run(dec: &mut RdsDecoder, bits: &[bool]) -> Vec<RdsEvent> {
    let mut ev = Vec::new();
    for &b in bits {
        dec.push_bit(b);
        ev.extend(dec.drain_events());
    }
    ev
}

/// Review finding: segments of another station's name (another PI) must
/// not complete the name collected for the old one.
#[test]
fn a_new_station_never_mixes_names() {
    let mut dec = RdsDecoder::default();
    let mut bits = Vec::new();
    // two rounds of AAAABBBB under 1111 (the first group may go to the sync)
    for seg in [0, 1, 2, 3, 0, 1, 2, 3, 0, 1] {
        ps_group(0x1111, b"AAAABBBB", seg, &mut bits);
    }
    let ev = run(&mut dec, &bits);
    assert!(
        ev.contains(&RdsEvent::Ps {
            pi: Some(0x1111),
            ps: "AAAABBBB".into()
        }),
        "{ev:?}"
    );
    // segments 0 and 1 of 1111 are pending; now 2 and 3 of another station
    bits.clear();
    ps_group(0x2222, b"CCCCDDDD", 2, &mut bits);
    ps_group(0x2222, b"CCCCDDDD", 3, &mut bits);
    let ev = run(&mut dec, &bits);
    assert!(ev.is_empty(), "a name from two stations: {ev:?}");
    assert_eq!(dec.pi, Some(0x2222));
    assert!(dec.ps.is_empty(), "the old name stays shown: {:?}", dec.ps);
    // the whole new name comes out once all of it is received
    bits.clear();
    for seg in [0, 1, 2, 3] {
        ps_group(0x2222, b"CCCCDDDD", seg, &mut bits);
    }
    let ev = run(&mut dec, &bits);
    assert_eq!(
        ev,
        vec![RdsEvent::Ps {
            pi: Some(0x2222),
            ps: "CCCCDDDD".into()
        }]
    );
}

/// The same A/B flag on both stations: the radiotext is started over too.
#[test]
fn a_new_station_never_mixes_radiotext() {
    let old = b"OLD STATION TEXT 12345678";
    let new = b"new station words abcdefgh";
    let mut dec = RdsDecoder::default();
    let mut bits = Vec::new();
    for seg in 0..7 {
        rt_group(0x1111, old, false, seg, &mut bits);
    }
    for seg in 0..3 {
        rt_group(0x1111, old, false, seg, &mut bits);
    }
    let ev = run(&mut dec, &bits);
    assert!(
        ev.contains(&RdsEvent::Rt {
            pi: Some(0x1111),
            rt: String::from_utf8(old.to_vec()).unwrap()
        }),
        "{ev:?}"
    );
    // segments 0..2 of the old text are pending; the rest from the new station
    bits.clear();
    for seg in 3..7 {
        rt_group(0x2222, new, false, seg, &mut bits);
    }
    let ev = run(&mut dec, &bits);
    assert!(ev.is_empty(), "a text from two stations: {ev:?}");
    assert!(dec.rt.is_empty());
    bits.clear();
    for seg in 0..7 {
        rt_group(0x2222, new, false, seg, &mut bits);
    }
    let ev = run(&mut dec, &bits);
    assert_eq!(
        ev,
        vec![RdsEvent::Rt {
            pi: Some(0x2222),
            rt: String::from_utf8(new.to_vec()).unwrap()
        }]
    );
}

/// One group with a wrong PI (noise that passed the checkword) changes
/// nothing: the name being collected survives it.
#[test]
fn one_stray_pi_keeps_the_station() {
    let mut dec = RdsDecoder::default();
    let mut bits = Vec::new();
    for seg in [0, 1, 2, 3, 0, 1] {
        ps_group(0x1111, b"AAAABBBB", seg, &mut bits);
    }
    ps_group(0x7777, b"XXXXXXXX", 2, &mut bits);
    for seg in [2, 3] {
        ps_group(0x1111, b"AAAAEEEE", seg, &mut bits);
    }
    let ev = run(&mut dec, &bits);
    assert_eq!(dec.pi, Some(0x1111));
    assert_eq!(
        ev.last(),
        Some(&RdsEvent::Ps {
            pi: Some(0x1111),
            ps: "AAAAEEEE".into()
        }),
        "{ev:?}"
    );
}
