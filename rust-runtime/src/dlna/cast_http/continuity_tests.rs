// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

use super::*;

const VIDEO: u16 = 0x100;
const AUDIO: u16 = 0x101;
const TABLE: u16 = 0x1000;
const PES: &[u8] = &[0, 0, 1, 0xe0, 0, 0, 0x80, 0x80, 5, 0x21, 0, 7, 0xd8, 0x61];
/// Flags of an adaptation field that carries nothing else.
const PLAIN: &[u8] = &[0];

/// A packet with payload that begins with `head`. The incoming counter depends on `seed` only,
/// so it jumps about.
fn packet(pid: u16, start: bool, adaptation: Option<&[u8]>, head: &[u8], seed: u8) -> Packet {
    let mut packet = [seed; PACKET];
    packet[0] = 0x47;
    packet[1] = (pid >> 8) as u8 | if start { 0x40 } else { 0 };
    packet[2] = pid as u8;
    packet[3] = 0x10 | (seed.wrapping_mul(7) & 15);
    let mut at = 4;
    if let Some(field) = adaptation {
        packet[3] |= 0x20;
        packet[4] = field.len() as u8;
        packet[5..5 + field.len()].copy_from_slice(field);
        at = 5 + field.len();
    }
    packet[at..at + head.len()].copy_from_slice(head);
    packet
}

/// A packet with adaptation field only.
fn bare(pid: u16, field: &[u8], counter: u8) -> Packet {
    let mut packet = [0xff; PACKET];
    packet[..5].copy_from_slice(&[0x47, (pid >> 8) as u8, pid as u8, 0x20 | counter, 183]);
    packet[5..5 + field.len()].copy_from_slice(field);
    packet
}

fn pcr(value: u8) -> [u8; 7] {
    [0x10, 0, 0, value, 0, 0x7e, 0]
}

/// The first packets of a key picture, as our multiplexer orders them.
fn group(seed: u8) -> Vec<Packet> {
    vec![
        packet(0, true, None, &[0, 0, 0xb0, 13], 1),
        packet(TABLE, true, None, &[0, 2, 0xb0, 23], 1),
        packet(VIDEO, true, Some(&pcr(seed)), PES, seed),
        packet(VIDEO, false, None, &[], seed.wrapping_add(1)),
        packet(VIDEO, false, Some(PLAIN), &[], seed.wrapping_add(2)),
        packet(AUDIO, true, None, PES, seed),
        packet(AUDIO, false, Some(PLAIN), &[], seed.wrapping_add(1)),
        packet(NULL_PID, false, None, &[], seed),
    ]
}

fn forward(numbering: &mut Numbering, packets: &[Packet]) -> Vec<Packet> {
    let mut out = Vec::new();
    numbering.forward(packets.as_flattened(), &mut out);
    assert!(out.is_empty() || valid(&out));
    let (packets, rest) = out.as_chunks::<PACKET>();
    assert!(rest.is_empty());
    packets.to_vec()
}

fn pid(packet: &Packet) -> u16 {
    u16::from_be_bytes([packet[1] & 0x1f, packet[2]])
}

fn counter(packet: &Packet) -> u8 {
    packet[3] & 15
}

fn marked(packet: &Packet) -> bool {
    has_flags(packet) && packet[5] & 0x80 != 0
}

fn of(packets: &[Packet], wanted: u16) -> Vec<Packet> {
    let mine = packets.iter().filter(|packet| pid(packet) == wanted);
    mine.copied().collect()
}

/// The rules of 2.4.3.3 and 2.4.3.5 for counters and marks, as a decoder can check them.
fn assert_legal(packets: &[Packet], clock: u16) {
    let mut pids: Vec<_> = packets.iter().map(pid).collect();
    pids.sort_unstable();
    pids.dedup();
    for id in pids.into_iter().filter(|id| *id != NULL_PID) {
        let mine = of(packets, id);
        for pair in mine.windows(2) {
            let (before, now) = (&pair[0], &pair[1]);
            if now[3] & 0x10 == 0 {
                assert_eq!(counter(now), counter(before), "PID {id}: no payload");
            } else {
                assert_eq!(counter(now), (counter(before) + 1) & 15, "PID {id}: gap");
            }
            if id == clock && marked(before) && !has_pcr(before) {
                assert!(marked(now), "the mark ends before the clock comes");
            }
        }
        if id != clock {
            assert!(!mine.windows(3).any(|three| three.iter().all(marked)));
        }
    }
}

/// `packets` without added marks, in the form in which only the numbers can differ.
fn content(packets: &[Packet]) -> Vec<Packet> {
    let added = |packet: &Packet| packet[3] & 0x30 == 0x20 && packet[5..] == mark(0, 0)[5..];
    let mut kept: Vec<_> = packets.iter().filter(|p| !added(p)).copied().collect();
    for packet in &mut kept {
        if pid(packet) != NULL_PID {
            packet[3] &= 0xf0;
        }
        if marked(packet) {
            packet[5] &= 0x7f;
        }
    }
    kept
}

#[test]
fn every_pid_counts_on_whatever_the_incoming_numbers_are() {
    let mut numbering = Numbering::default();
    let mut source = vec![bare(VIDEO, &pcr(0), 9)];
    for seed in 0..40 {
        source.push(packet(VIDEO, false, None, &[], seed));
        source.push(packet(AUDIO, false, Some(PLAIN), &[], seed));
        source.push(bare(VIDEO, &pcr(seed), seed & 15));
        source.push(packet(NULL_PID, false, None, &[], seed));
    }
    let out = forward(&mut numbering, &source);
    assert_eq!(content(&out), content(&source));
    assert_legal(&out, VIDEO);
    let video = of(&out, VIDEO);
    assert_eq!(counter(&video[0]), 15);
    let sent: Vec<_> = video.iter().filter(|p| p[3] & 0x10 != 0).collect();
    assert_eq!(sent.len(), 40);
    for (index, packet) in sent.into_iter().enumerate() {
        assert_eq!(usize::from(counter(packet)), index % 16);
    }
    // Another reader starts for itself.
    let other = forward(&mut Numbering::default(), &source[41..]);
    assert_eq!(counter(&of(&other, AUDIO)[0]), 0);
    assert_legal(&other, VIDEO);
}

#[test]
fn a_jump_marks_the_clock_and_each_elementary_stream_once() {
    let mut numbering = Numbering::default();
    let first = forward(&mut numbering, &group(10));
    assert!(!first.iter().any(marked));
    assert_eq!(first.len(), 8);
    numbering.jump();
    let second = forward(&mut numbering, &group(90));
    let third = forward(&mut numbering, &group(130));
    assert_eq!(content(&second), content(&group(90)));
    assert_eq!(content(&third), content(&group(130)));
    assert!(!third.iter().any(marked));

    let video = of(&second, VIDEO);
    assert_eq!(video[0], mark(VIDEO, 2));
    assert!(has_pcr(&video[1]) && marked(&video[1]));
    assert_eq!(counter(&video[1]), 3);
    assert_eq!(video[2..].iter().filter(|p| marked(p)).count(), 0);
    let audio = of(&second, AUDIO);
    assert_eq!(audio[0], mark(AUDIO, 1));
    assert_eq!(audio.len(), 3);
    assert!(!marked(&audio[1]) && !marked(&audio[2]));
    assert_eq!(of(&second, 0).len(), 1);
    assert_eq!(of(&second, TABLE).len(), 1);
    assert_eq!(second[2], mark(VIDEO, 2), "the tables come first, unmarked");
    let all = [first, second, third].concat();
    assert_legal(&all, VIDEO);
}

#[test]
fn an_added_packet_holds_only_the_mark_and_stuffing() {
    let added = mark(0x1abc, 11);
    assert_eq!(added[..6], [0x47, 0x1a, 0xbc, 0x2b, 183, 0x80]);
    assert!(added[6..].iter().all(|byte| *byte == 0xff));
    assert!(valid(&added));
}

#[test]
fn a_mark_uses_the_room_there_is() {
    let mut numbering = Numbering::default();
    forward(&mut numbering, &[packet(AUDIO, true, None, PES, 1)]);
    // With flags the packet itself takes the mark.
    numbering.jump();
    let source = packet(AUDIO, true, Some(PLAIN), PES, 2);
    let out = forward(&mut numbering, &[source]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0][5], 0x80);
    assert_eq!(out[0][6..], source[6..]);
    // An adaptation field of one stuffing byte has none.
    numbering.jump();
    let source = packet(AUDIO, true, Some(&[]), PES, 3);
    let out = forward(&mut numbering, &[source]);
    assert_eq!(out[0], mark(AUDIO, 1));
    assert_eq!(out[1][4..], source[4..]);
    assert_eq!(counter(&out[1]), 2);
}

#[test]
fn the_mark_of_the_clock_waits_for_the_pcr() {
    let mut numbering = Numbering::default();
    let mut all = forward(&mut numbering, &group(1));
    numbering.jump();
    let late = [
        packet(VIDEO, true, Some(PLAIN), PES, 50),
        packet(VIDEO, false, None, &[], 51),
        packet(AUDIO, true, None, PES, 50),
        bare(VIDEO, &pcr(9), 4),
        packet(VIDEO, true, Some(&pcr(10)), PES, 52),
    ];
    let out = forward(&mut numbering, &late);
    assert_eq!(content(&out), content(&late));
    let video = of(&out, VIDEO);
    let marks: Vec<_> = video.iter().map(marked).collect();
    assert_eq!(marks, [false, false, true, true, false]);
    assert_eq!(video[2], mark(VIDEO, counter(&video[1])));
    assert!(has_pcr(&video[3]));
    all.extend(out);
    assert_legal(&all, VIDEO);
}

#[test]
fn equal_packets_where_two_parts_meet_count_on() {
    // Each part comes from a multiplexer of its own, which begins its numbers again. One part
    // ends with the tables that the next one begins with.
    let part = |seed| [group(seed), group(seed)[..2].to_vec()].concat();
    let source: Vec<_> = (0..20).flat_map(part).collect();
    let tables = of(&source, 0);
    assert!(tables.windows(2).all(|pair| pair[0] == pair[1]));
    let mut numbering = Numbering::default();
    let mut all = forward(&mut numbering, &source);
    assert_eq!(content(&all), content(&source));
    for id in [0, TABLE] {
        let numbers: Vec<_> = of(&all, id).iter().map(counter).collect();
        let expected: Vec<_> = (0..40).map(|index| index % 16).collect();
        assert_eq!(numbers, expected, "PID {id}");
    }
    // The same holds for a clock with its mark: only the first of two equal packets has it.
    let last = packet(VIDEO, true, Some(&pcr(1)), PES, 5);
    all.extend(forward(&mut numbering, &[last]));
    numbering.jump();
    let out = forward(&mut numbering, &[last, last]);
    let marks: Vec<_> = out.iter().map(marked).collect();
    assert_eq!(marks, [true, true, false]);
    all.extend(out);
    assert_legal(&all, VIDEO);
}

#[test]
fn jumps_without_new_packets_leave_one_mark_and_a_new_pid_needs_none() {
    let mut numbering = Numbering::default();
    numbering.jump();
    let mut all = forward(&mut numbering, &[packet(AUDIO, true, None, PES, 1)]);
    assert_eq!(all.len(), 1, "nothing was sent before that jump");
    numbering.jump();
    numbering.jump();
    let out = forward(&mut numbering, &group(20));
    assert_eq!(out.iter().filter(|p| marked(p)).count(), 1);
    assert_eq!(of(&out, AUDIO)[0], mark(AUDIO, 0));
    all.extend(out);
    // Both streams owe a mark, but only one comes before the next jump.
    numbering.jump();
    all.extend(forward(&mut numbering, &group(30)[..4]));
    numbering.jump();
    let out = forward(&mut numbering, &group(40));
    assert_eq!(of(&out, AUDIO).iter().filter(|p| marked(p)).count(), 1);
    all.extend(out);
    assert_legal(&all, VIDEO);
}

#[test]
fn the_size_of_the_chunks_changes_nothing() {
    let whole = [group(1), group(60), group(120)].concat();
    let mut one = Numbering::default();
    let mut many = Numbering::default();
    forward(&mut one, &group(200));
    forward(&mut many, &group(200));
    one.jump();
    many.jump();
    let mut out = Vec::new();
    for packet in &whole {
        many.forward(packet, &mut out);
    }
    assert_eq!(forward(&mut one, &whole).as_flattened(), out);
}

#[test]
fn any_accepted_packet_gives_whole_legal_packets() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut numbering = Numbering::default();
    let mut received = Vec::new();
    let mut sent = Vec::new();
    for round in 0..20_000 {
        let mut packet: Packet = std::array::from_fn(|_| random() as u8);
        packet[0] = 0x47;
        packet[1] &= 0x40;
        packet[2] &= 3;
        // No marks of its own: the runs of marks are checked below.
        packet[5] &= 0x7f;
        match random() % 3 {
            0 => packet[3] = 0x10 | (packet[3] & 15),
            1 => {
                packet[3] = 0x20 | (packet[3] & 15);
                packet[4] = 183;
            }
            _ => {
                packet[3] = 0x30 | (packet[3] & 15);
                packet[4] %= 183;
            }
        }
        if random() % 4 == 0 && packet[3] & 0x10 != 0 {
            let at = if packet[3] & 0x20 != 0 {
                5 + usize::from(packet[4])
            } else {
                4
            };
            let end = PACKET.min(at + 3);
            packet[at..end].copy_from_slice(&[0, 0, 1][..end - at]);
        }
        assert!(valid(&packet));
        if round % 50 == 49 {
            numbering.jump();
        }
        received.push(packet);
        sent.extend(forward(&mut numbering, &[packet]));
    }
    assert_eq!(content(&sent), content(&received));
    assert!(sent.len() > received.len());
    // Every PID carries clocks here, so each has to follow the rule for the clock.
    for id in 0..4 {
        assert_legal(&of(&sent, id), id);
    }
    // What `valid` refuses is never asked for, but must not end the reader's task either.
    let mut out = Vec::new();
    for _ in 0..2_000 {
        let bytes: Packet = std::array::from_fn(|_| random() as u8);
        numbering.forward(&bytes, &mut out);
        numbering.forward(&bytes[..100], &mut out);
        numbering.jump();
    }
    assert!(out.len().is_multiple_of(PACKET));
}
