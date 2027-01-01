// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

pub mod server;
mod wire;

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

// Comparable across processes in the same Linux time namespace.
pub fn now_us() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: t is writable and lives through this call, which retains no pointer.
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) },
        0
    );
    t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000
}

// Mix the word index, then select bytes in a specified order. No dependence
// on request boundaries, alignment, machine byte order or a stored fixture.
pub fn fill(mut offset: u64, seed: u64, mut out: &mut [u8]) {
    while !out.is_empty() {
        let mut x = (offset / 8)
            .wrapping_add(seed.wrapping_mul(0x94d049bb133111eb))
            .wrapping_mul(0x9e3779b97f4a7c15);
        x = (x ^ (x >> 29)).wrapping_mul(0xd6e8feb86659fd93);
        let bytes = (x ^ (x >> 32)).to_le_bytes();
        let at = (offset % 8) as usize;
        let n = (8 - at).min(out.len());
        out[..n].copy_from_slice(&bytes[at..at + n]);
        offset += n as u64;
        out = &mut out[n..];
    }
}

pub fn verify(path: &Path, size: u64, seed: u64) -> io::Result<()> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() != size {
        return Err(io::Error::other("file length mismatch"));
    }
    let mut buf = vec![0; 256 * 1024];
    let mut expected = vec![0; buf.len()];
    let mut at = 0;
    while at < size {
        let n = (size - at).min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n])?;
        fill(at, seed, &mut expected[..n]);
        if buf[..n] != expected[..n] {
            let bad = (0..n).find(|&i| buf[i] != expected[i]).unwrap();
            return Err(io::Error::other(format!(
                "wrong byte at {}",
                at + bad as u64
            )));
        }
        at += n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn unaligned_ranges_match_full_file() {
        let mut all = [0; 201];
        super::fill(0, 117, &mut all);
        for start in 0..160 {
            let mut part = [0; 41];
            super::fill(start as u64, 117, &mut part);
            assert_eq!(part, all[start..start + 41]);
        }
    }
}
