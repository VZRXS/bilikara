// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

//! One legal transport stream for each reader of the common one (ITU-T H.222.0, 2.4.3).
//!
//! A reader starts at some key picture and may be moved to a newer one. Only the counters and
//! the discontinuity marks differ between readers: PCR, PTS, DTS and payload are never touched.
use std::collections::HashMap;

pub(super) const PACKET: usize = 188;
const NULL_PID: u16 = 0x1fff;
const HAS_ADAPTATION: u8 = 0x20;
const HAS_PAYLOAD: u8 = 0x10;
const DISCONTINUITY: u8 = 0x80;
const PCR_FLAG: u8 = 0x10;

type Packet = [u8; PACKET];

/// Numbers the packets of one reader and marks the places where it was moved.
///
/// The counters go on over a jump, so no stream loses a packet in the eyes of a decoder, also
/// of one that ignores the marks. What does change is the time base, and the standard asks for
/// a mark in the first packet with a PCR of the new one. The other elementary streams are
/// marked where their first new PES packet starts, which lets a decoder reset each of them.
/// Tables stay unmarked: they are whole and the same as before, and a mark there would let a
/// decoder expect a new version.
#[derive(Default)]
pub(super) struct Numbering {
    /// At most one entry for each of the 8191 PIDs, in practice a handful.
    tracks: HashMap<u16, Track>,
}

/// What this reader has got on one PID.
struct Track {
    counter: u8,
    has_clock: bool,
    /// Moved, and the mark has not been sent yet.
    moved: bool,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            // The first payload counts as 0, also after packets with adaptation field only.
            counter: 15,
            has_clock: false,
            moved: false,
        }
    }
}

impl Numbering {
    /// The next packets come from another place of the common stream. Call it between whole
    /// PES packets only.
    pub(super) fn jump(&mut self) {
        for track in self.tracks.values_mut() {
            track.moved = true;
        }
    }

    /// Append `packets`, which `valid` has accepted, to `out` as this reader has to see them.
    pub(super) fn forward(&mut self, packets: &[u8], out: &mut Vec<u8>) {
        out.reserve(packets.len());
        for source in packets.as_chunks::<PACKET>().0 {
            let pid = u16::from_be_bytes([source[1] & 0x1f, source[2]]);
            if pid == NULL_PID {
                // Its counter is undefined.
                out.extend_from_slice(source);
                continue;
            }
            let track = self.tracks.entry(pid).or_default();
            let clock = has_pcr(source);
            // On the PID of the clock the mark waits for the PCR: once set there, it would have
            // to stay in every packet up to that one, also in those without room.
            let marked = track.moved && (clock || (!track.has_clock && starts_pes(source)));
            if marked {
                track.moved = false;
                // A payload packet without flags has no room, so the mark goes ahead of it.
                // Before a PCR it goes ahead as well: "the next PCR" is then the new one also
                // for a decoder that does not count the packet with the mark itself.
                if clock || !has_flags(source) {
                    out.extend_from_slice(&mark(pid, track.counter));
                }
            }
            track.has_clock |= clock;
            // Equal neighbours are no duplicates: parts of several multiplexers can meet in the
            // same table with the same number, and none of them sends a packet twice.
            if source[3] & HAS_PAYLOAD != 0 {
                track.counter = (track.counter + 1) & 15;
            }
            let mut packet = *source;
            packet[3] = (packet[3] & 0xf0) | track.counter;
            if marked && has_flags(source) {
                packet[5] |= DISCONTINUITY;
            }
            out.extend_from_slice(&packet);
        }
    }
}

/// A packet with nothing but the mark. Without payload it repeats the last counter, and its
/// adaptation field has to fill it.
fn mark(pid: u16, counter: u8) -> Packet {
    let [high, low] = pid.to_be_bytes();
    let mut packet = [0xff; PACKET];
    packet[..6].copy_from_slice(&[
        0x47,
        high,
        low,
        HAS_ADAPTATION | counter,
        183,
        DISCONTINUITY,
    ]);
    packet
}

/// An adaptation field of length 0 is a single stuffing byte without flags.
fn has_flags(packet: &Packet) -> bool {
    packet[3] & HAS_ADAPTATION != 0 && packet[4] != 0
}

fn has_pcr(packet: &Packet) -> bool {
    // One byte of flags and six of PCR.
    has_flags(packet) && packet[4] >= 7 && packet[5] & PCR_FLAG != 0
}

/// A section can not begin like this: its pointer and table id are followed by a set bit.
fn starts_pes(packet: &Packet) -> bool {
    let start = if packet[3] & HAS_ADAPTATION != 0 {
        5 + usize::from(packet[4])
    } else {
        4
    };
    packet[1] & 0x40 != 0
        && packet[3] & HAS_PAYLOAD != 0
        && packet
            .get(start..)
            .is_some_and(|payload| payload.starts_with(&[0, 0, 1]))
}

/// A reader pins a complete PES delivery unit before writing any of it. Finite
/// PES lengths can close a unit immediately; zero-length video PES are closed
/// by T3's next flushed packet watermark (or EOF), never an arbitrary chunk.
pub(super) struct PesBoundary {
    remaining: Box<[u32; 8192]>,
    active: usize,
    seen: bool,
}

impl Default for PesBoundary {
    fn default() -> Self {
        Self {
            remaining: Box::new([0; 8192]),
            active: 0,
            seen: false,
        }
    }
}

impl PesBoundary {
    pub(super) fn observe(&mut self, bytes: &[u8]) -> bool {
        for p in bytes.chunks_exact(PACKET) {
            if p[3] & 0x10 == 0 {
                continue;
            }
            let offset = if p[3] & 0x20 != 0 {
                5 + usize::from(p[4])
            } else {
                4
            };
            let payload = &p[offset..];
            let pid = (usize::from(p[1] & 31) << 8) | usize::from(p[2]);
            if p[1] & 0x40 != 0 && payload.starts_with(&[0, 0, 1]) {
                if self.remaining[pid] != 0 {
                    self.active -= 1;
                }
                self.seen = true;
                self.active += 1;
                let length = payload.get(4..6).map(|b| u16::from_be_bytes([b[0], b[1]]));
                self.remaining[pid] = match length {
                    Some(length) if length != 0 => u32::from(length) + 6,
                    _ => u32::MAX,
                };
            }
            let remaining = &mut self.remaining[pid];
            if *remaining != 0 && *remaining != u32::MAX {
                *remaining = remaining.saturating_sub(payload.len() as u32);
                if *remaining == 0 {
                    self.active -= 1;
                }
            }
        }
        self.seen && self.active == 0
    }

    pub(super) fn reset(&mut self) {
        self.remaining.fill(0);
        self.active = 0;
        self.seen = false;
    }
}

pub(super) fn valid(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len().is_multiple_of(PACKET)
        && bytes.chunks_exact(PACKET).all(|p| {
            p[0] == 0x47
                && p[1] & 0x80 == 0
                && p[3] & 0xc0 == 0
                && match (p[3] >> 4) & 3 {
                    1 => true,
                    2 => p[4] == 183,
                    3 => p[4] <= 182,
                    _ => false,
                }
        })
}

#[cfg(test)]
#[path = "continuity_tests.rs"]
mod tests;
