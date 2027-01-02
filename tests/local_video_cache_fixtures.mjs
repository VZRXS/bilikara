// Synthetic media for native cache tests only. Never open the user's media.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';

export const cases = [
  { name: 'single.mp4', codecs: ['aac'], pages: [1] },
  { name: 'dual.mkv', codecs: ['aac', 'mp3'], pages: [1, 2] },
  { name: 'three.mkv', codecs: ['aac', 'mp3', 'flac'], pages: [1, 2, 3] },
  { name: 'holes.mkv', codecs: ['aac', 'pcm_s16le', 'aac'], pages: [1, 3] },
  { name: 'third.mkv', codecs: ['pcm_s16le', 'pcm_s16le', 'aac'], pages: [3] },
  { name: 'damaged-copy.mp4', codecs: ['aac', 'flac', 'aac'], pages: [3], damageCopies: true },
  { name: 'sound-late.mp4', codecs: ['aac'], pages: [1], soundDelay: '0.675' },
  { name: 'picture-late.mp4', codecs: ['aac'], pages: [1], pictureDelay: '0.750' },
  { name: 'surround.mkv', codecs: ['aac'], pages: [1], channels: 6 },
  { name: 'lossless.mkv', codecs: ['flac'], pages: [1] },
];

export function generate(root, sample, seconds = 12) {
  const { name, codecs, soundDelay, pictureDelay, channels, soundSeconds = seconds } = sample;
  const args = ['-nostdin', '-hide_banner', '-loglevel', 'error', '-n',
    ...(pictureDelay ? ['-itsoffset', pictureDelay] : []),
    '-f', 'lavfi', '-i', 'testsrc2=size=320x180:rate=25:duration=' + seconds];
  for (let n = 0; n < codecs.length; ++n) {
    const offset = Array.isArray(soundDelay) ? soundDelay[n] : soundDelay;
    if (offset) args.push('-itsoffset', offset);
    args.push('-f', 'lavfi', '-i', 'sine=frequency=' + (390 + 110 * n) + ':sample_rate=48000:duration=' + soundSeconds);
  }
  args.push('-map', '0:v', '-threads:v', '1', '-pix_fmt', sample.pixelFormat || 'yuv420p',
    '-g', '25', '-vsync', 'passthrough');
  if (sample.hvc1) {
    args.push('-c:v', 'libx265', '-preset', 'ultrafast', '-x265-params', 'pools=none:log-level=error',
      '-tag:v', 'hvc1', '-movflags', '+faststart', '-vf', 'transpose=clock');
  } else {
    args.push('-c:v', 'libx264', '-bf', '0', '-preset', 'veryfast');
    if (sample.longFrame) args.push('-vf', 'setpts=PTS+5/TB*gte(N\\,24)');
  }
  for (const [n, codec] of codecs.entries()) {
    args.push('-map', (n + 1) + ':a', '-c:a:' + n, codec, '-threads:a:' + n, '1',
      '-metadata:s:a:' + n, 'title=Voice ' + (n + 1));
    // A gap of 0.7 s. Not with aselect: it lets every frame pass in FFmpeg 8.0.
    if (sample.gapPage === n + 1) args.push('-filter:a:' + n,
      `atrim=end=${(soundSeconds - 0.7).toFixed(3)},asetpts='PTS+gte(T,0.5)*0.7/TB'`);
  }
  if (channels) args.push('-ac:a', String(channels));
  if (sample.damageCopies) args.push('-strict', '-2'); // FLAC in MP4
  const output = path.join(root, sample.damageCopies ? 'intact-copy.mp4' : name);
  const result = spawnSync('ffmpeg', [...args, output], {
    timeout: 60000, encoding: 'utf8', windowsHide: true,
  });
  assert.ifError(result.error);
  assert.equal(result.status, 0, result.stderr);
  if (sample.damageCopies) damageCopies(output, path.join(root, name));
}

// Keep the 12-second control, its sample tables and the third tone intact.
// No probe or media tool is available to the Host during playback.
function damageCopies(control, output) {
  const data = readFileSync(control);
  const probe = spawnSync('ffprobe', [
    '-v', 'error', '-select_streams', 'a',
    '-show_entries', 'packet=stream_index,pos,size', '-of', 'json', control,
  ], { encoding: 'utf8', windowsHide: true, timeout: 30000 });
  assert.ifError(probe.error);
  assert.equal(probe.status, 0, probe.stderr);
  const { packets } = JSON.parse(probe.stdout);
  for (const index of [1, 2]) {
    const audio = packets.filter(packet => packet.stream_index === index);
    assert.ok(audio.length > 10);
    // Two adjacent AAC faults must still reject the track. A single,
    // isolated bad access unit is eligible for silence repair.
    const mid = Math.floor(audio.length / 2);
    for (const packet of audio.slice(mid, mid + (index === 1 ? 2 : 1))) {
      const start = Number(packet.pos), end = start + Number(packet.size);
      assert.ok(start > 0 && end <= data.length && end - start > 32);
      if (index === 1) data.fill(0, start, end);
      else data[end - 1] ^= 1; // FLAC frame CRC
    }
  }
  writeFileSync(output, data, { flag: 'wx' });
}

export function generateAll(root) {
  for (const sample of cases) generate(root, sample);
  writeFileSync(path.join(root, 'broken.mp4'), 'not a container');
}

export const phoneVideo = { name: 'portrait.mov', codecs: ['aac'], hvc1: true };
export const gapVideo = {
  name: 'reject-gap.mkv', codecs: ['flac', 'flac', 'flac', 'flac'], gapPage: 2,
  pictureDelay: '0.4', soundDelay: ['0.4', null, '0.4', '601'],
};

export function generateSplitCases(root) {
  generate(root, phoneVideo, 4);
  // The earliest sound has a gap detected during the split. The last one is
  // too late. Removing both restores the common start of the retained files.
  generate(root, gapVideo, 2);
  generate(root, { name: 'chroma.mkv', codecs: ['aac'], pixelFormat: 'yuv444p' }, 2);
  generate(root, { name: 'long-frame.mp4', codecs: ['aac'], longFrame: true }, 2);
  // The song goes on after its picture.
  generate(root, { name: 'sound-long.mkv', codecs: ['aac'], soundSeconds: 5 }, 2);
  // All audio streams pass codec selection. Only the split can reject an
  // unusable start and that decision must preserve the original page number.
  for (const [name, soundDelay] of [
    ['reject-two.mkv', [null, '601', null]],
    ['reject-first-two.mkv', ['601', '602', null]],
    ['reject-all.mkv', ['601', '602', '603']],
  ]) generate(root, { name, codecs: ['aac', 'aac', 'aac'], soundDelay }, 2);
}

// Decoder availability in a particular browser is independent of pass-through
// and cast eligibility. These samples also drive the Rust group tests.
export function generateLocalOnly(root) {
  generateSplitCases(root);
  for (const [codec, encoder] of [
    ['hevc', ['-c:v', 'libx265', '-preset', 'ultrafast', '-x265-params', 'pools=none:log-level=error:bframes=0']],
    ['av1', ['-c:v', 'libaom-av1', '-cpu-used', '8', '-row-mt', '0', '-lag-in-frames', '0']],
  ]) {
    const result = spawnSync('ffmpeg', [
      '-nostdin', '-hide_banner', '-loglevel', 'error', '-n',
      '-f', 'lavfi', '-i', 'testsrc2=size=160x90:rate=24:duration=2',
      '-f', 'lavfi', '-i', 'sine=frequency=523:sample_rate=48000:duration=2',
      '-map', '0:v', '-map', '1:a', '-threads:v', '1', '-pix_fmt', 'yuv420p', ...encoder, '-c:a', 'aac',
      path.join(root, codec + '.mkv'),
    ], { encoding: 'utf8', timeout: 60000, windowsHide: true });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stderr);
  }
}
