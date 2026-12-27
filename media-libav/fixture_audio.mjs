// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Test fixtures only: the accepted PCM WAV format, never product audio policy.
import assert from 'node:assert/strict';
import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export function pcmWave(rate, bits, frames, sample) {
  const width = bits / 8, bytes = frames * 2 * width;
  assert.ok([16, 24].includes(bits) && Number.isSafeInteger(bytes) && bytes <= 2 * 1024 * 1024);
  const result = Buffer.alloc(44 + bytes);
  result.write('RIFF'); result.writeUInt32LE(36 + bytes, 4); result.write('WAVEfmt ', 8);
  result.writeUInt32LE(16, 16); result.writeUInt16LE(1, 20); result.writeUInt16LE(2, 22);
  result.writeUInt32LE(rate, 24); result.writeUInt32LE(rate * 2 * width, 28);
  result.writeUInt16LE(2 * width, 32); result.writeUInt16LE(bits, 34); result.write('data', 36); result.writeUInt32LE(bytes, 40);
  for (let n = 0; n < frames; n++) for (let channel = 0; channel < 2; channel++) result.writeIntLE(sample(n, channel), 44 + (n * 2 + channel) * width, width);
  return result;
}

// Independent, lossless test encoder: native FLAC with verbatim subframes.
// No CLI, codec library, subprocess or product policy is used to make fixtures.
function crc(bytes, width, polynomial) {
  let value = 0;
  for (const byte of bytes) {
    value ^= byte << (width - 8);
    for (let bit = 0; bit < 8; bit++) value = ((value << 1) ^ ((value & (1 << (width - 1))) ? polynomial : 0)) & ((1 << width) - 1);
  }
  return value;
}

export function earPulse(time) {
  // Separated, band-limited pulse bursts avoid an ambiguous periodic lag peak.
  return [0.25, 0.81, 1.43].reduce((sum, center, i) => {
    const x = time - center;
    return sum + 0.35 * Math.exp(-x * x / 0.0002) * Math.sin(2 * Math.PI * (731 + i * 619) * x);
  }, 0);
}

export function earFlac(rate, bits, channels, frames = rate * 2) {
  assert.ok([44100, 48000, 96000].includes(rate) && [16, 24].includes(bits) && [2, 6].includes(channels));
  assert.ok(Number.isSafeInteger(frames) && frames >= rate && frames <= rate * 4);
  const block = 4096;
  const info = Buffer.alloc(42);
  info.write('fLaC'); info[4] = 0x80; info.writeUIntBE(34, 5, 3);
  info.writeUInt16BE(Math.min(block, frames % block || block), 8); info.writeUInt16BE(block, 10);
  info.writeBigUInt64BE((BigInt(rate) << 44n) | (BigInt(channels - 1) << 41n) | (BigInt(bits - 1) << 36n) | BigInt(frames), 18);
  const chunks = [info];
  for (let start = 0, number = 0; start < frames; start += block, number++) {
    const count = Math.min(block, frames - start);
    // All fixtures have <128 blocks: the FLAC UTF-8 frame number is one byte.
    assert.ok(number < 128);
    const header = Buffer.from([0xff, 0xf8, 0x70 | ({ 44100: 9, 48000: 10, 96000: 11 }[rate]), ((channels - 1) << 4) | (bits === 16 ? 8 : 12), number, (count - 1) >> 8, (count - 1) & 255, 0]);
    header[7] = crc(header.subarray(0, 7), 8, 0x07);
    const parts = [header];
    for (let channel = 0; channel < channels; channel++) {
      const samples = Buffer.alloc(1 + count * bits / 8); samples[0] = 2;
      for (let n = 0; n < count; n++) {
        // FLAC 5.1 order: FL, FR, FC, LFE, BL, BR. Silence LFE; the
        // downmix changes gain, while the timing reference stays independent.
        const value = channels === 6 && channel === 3 ? 0 : earPulse((start + n) / rate);
        samples.writeIntBE(Math.round(value * (2 ** (bits - 1) - 1)), 1 + n * bits / 8, bits / 8);
      }
      parts.push(samples);
    }
    const frame = Buffer.concat(parts), checksum = Buffer.alloc(2);
    checksum.writeUInt16BE(crc(frame, 16, 0x8005)); chunks.push(frame, checksum);
  }
  return Buffer.concat(chunks);
}

export function writeEarFixtures(out) {
  assert.ok(path.isAbsolute(out)); mkdirSync(out, { recursive: true });
  for (const [name, rate, bits, channels] of [
    ['flac-24-96', 96000, 24, 2], ['flac-16-44', 44100, 16, 2], ['flac-51', 48000, 24, 6],
  ]) writeFileSync(path.join(out, `${name}.flac`), earFlac(rate, bits, channels));
  writeFileSync(path.join(out, 'partial-tail.flac'), earFlac(96000, 24, 2, 192074));
  const corrupt = earFlac(48000, 16, 2); corrupt[1000] ^= 0x40;
  writeFileSync(path.join(out, 'corrupt.flac'), corrupt);
  writeFileSync(path.join(out, 'truncated.flac'), corrupt.subarray(0, 70));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  assert.equal(process.argv.length, 3, 'usage: node media-libav/fixture_audio.mjs ABSOLUTE_OUTPUT');
  writeEarFixtures(process.argv[2]);
}
