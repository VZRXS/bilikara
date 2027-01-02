// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Development only. Generate fresh, deterministic test signals outside the
// cache. The companion and Runtime never invoke ffmpeg or ffprobe.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const [directory, mode] = process.argv.slice(2);
assert.ok(directory && path.isAbsolute(directory) && (!mode || mode === '--bench'),
  'usage: node media-libav/fixture_local_video.mjs ABSOLUTE_NEW_DIRECTORY [--bench]');
mkdirSync(directory);
const write = (name, bytes) => writeFileSync(path.join(directory, name), bytes, { flag: 'wx' });
const read = name => readFileSync(path.join(directory, name));
const flvMuxer = process.env.BILIKARA_TEST_FLV_MUXER;
if (flvMuxer) assert.ok(path.isAbsolute(flvMuxer));
const run = (program, args) => {
  const output = path.join(directory, args.at(-1));
  assert.ok(!existsSync(output), `duplicate fixture: ${output}`);
  execFileSync(program, ['-hide_banner', '-loglevel', 'error', '-nostdin', '-n', ...args],
    { cwd: directory, stdio: ['ignore', 'ignore', 'inherit'], windowsHide: true });
  assert.ok(existsSync(output), `missing fixture: ${output}`);
};
function ff(...args) {
  const output = args.at(-1);
  if (!flvMuxer || !output.endsWith('.flv')) return run('ffmpeg', args);
  // Older distro CLIs have our fixture encoders but lack enhanced FLV.
  // Use the pinned test-only muxer for the final container, copying packets.
  const intermediate = output + '.mkv';
  run('ffmpeg', [...args.slice(0, -1), intermediate]);
  run(flvMuxer, ['-copyts', '-i', intermediate, '-map', '0', '-c', 'copy', '-strict', '-2', output]);
  unlinkSync(path.join(directory, intermediate));
}
const sound = (hz, duration = 2.4, rate = 48000) =>
  ['-f', 'lavfi', '-i', `sine=frequency=${hz}:sample_rate=${rate}:duration=${duration}`];

// Leave out 0.7 s and still end on time. Not with aselect: it lets every frame pass in FFmpeg 8.0.
const hole = end => `atrim=end=${(end - 0.7).toFixed(3)},asetpts='PTS+gte(T,0.5)*0.7/TB'`;

function packetPositions(file, stream) {
  return JSON.parse(execFileSync('ffprobe', ['-v', 'error', '-select_streams',
    stream, '-show_entries', 'packet=pos,size', '-of', 'json', file],
  { cwd: directory, encoding: 'utf8', windowsHide: true })).packets;
}

const audioPackets = (file, number) => packetPositions(file, `a:${number}`);

function damage(data, packet, mode) {
  const start = Number(packet.pos), end = start + Number(packet.size);
  assert.ok(start > 0 && end <= data.length && end - start > 32);
  if (mode === 'crc') data[end - 1] ^= 1;
  else if (mode === 'header') data.fill(0xff, start, start + 3);
  else if (mode === 'prefix') data.fill(0xff, start, Math.floor((start + end) / 2));
  else if (mode === 'except-last') data.fill(0xff, start, end - 1);
  else data.fill(mode === 'erased' ? 0xff : 0,
    mode === 'half' ? Math.floor((start + end) / 2) : start, end);
}

// Replicate an in-band-only hev1 sample entry. Replace the out-of-band
// arrays with a sibling free box, preserving sample extents and indexes.
function inbandHevc(bits) {
  const encoded = `repeated-${bits}.mp4`;
  ff('-f', 'lavfi', '-i', 'testsrc2=size=384x216:rate=30:duration=2.4', ...sound(703),
    '-pix_fmt', bits === 10 ? 'yuv420p10le' : 'yuv420p', '-c:v', 'libx265', '-preset', 'fast',
    '-x265-params', 'pools=1:frame-threads=1:log-level=error:bframes=3:repeat-headers=1:aud=1',
    '-tag:v', 'hev1', '-g', '30', '-c:a', 'aac', encoded);
  const data = read(encoded);
  const hvcc = data.lastIndexOf('hvcC') + 4;
  const tag = data.lastIndexOf('hev1', hvcc);
  assert.ok(tag > 4 && hvcc > tag && data[hvcc] === 1 && (data[hvcc + 21] & 3) === 3);
  const size = data.readUInt32BE(hvcc - 8);
  if (size > 31) {
    assert.ok(size >= 39);
    data.writeUInt32BE(31, hvcc - 8);
    data[hvcc + 22] = 0;
    data.fill(0, hvcc + 23, hvcc - 8 + size);
    data.writeUInt32BE(size - 31, hvcc + 23);
    data.write('free', hvcc + 27);
  }
  assert.equal(data[hvcc + 22], 0);
  write(`inband-${bits}.mp4`, data);
  if (bits !== 8) return;
  const sets = new Map([[32, []], [33, []], [34, []]]);
  const slices = [];
  let sei;
  for (const packet of packetPositions(encoded, 'v:0')) {
    let pos = Number(packet.pos);
    const end = pos + Number(packet.size);
    while (pos < end) {
      const bytes = data.readUInt32BE(pos);
      assert.ok(bytes >= 3 && pos + 4 + bytes <= end);
      const kind = data[pos + 4] >> 1;
      sets.get(kind)?.push(pos + 4);
      if (kind <= 31) slices.push(pos + 4);
      if (kind === 39 && !sei) sei = pos;
      pos += 4 + bytes;
    }
  }
  const first = slices[0];
  assert.ok(slices.length === 72 && (data[first + 2] & 128) && sei < first);
  const nonKey = Buffer.from(data);
  nonKey[first] = 2; // TRAIL_R in a sync sample
  write('inband-not-irap.mp4', nonKey);
  const continuation = Buffer.from(data);
  continuation[first + 2] &= 127;
  write('inband-continuation.mp4', continuation);
  const key = slices.find((start, i) => i && (data[start] >> 1) >= 16);
  assert.ok(key);
  for (const [name, start] of [['key', key], ['ordinary', slices[1]], ['tail', slices.at(-1)]]) {
    const empty = Buffer.from(data);
    empty[start] = 38 << 1; // Keep the AUD and all other non-picture NALs.
    const end = start + empty.readUInt32BE(start - 4);
    empty.fill(0xff, start + 2, end - 1);
    empty[end - 1] = 0x80;
    write(`inband-no-slice-${name}.mp4`, empty);
  }

  // Use the first prefix SEI's space for extra parameter sets and filler.
  // Sample sizes and all chunk offsets remain those of the original.
  function extra(name, bytes) {
    const out = Buffer.from(data);
    const end = sei + 4 + data.readUInt32BE(sei);
    const pad = sei + bytes.length;
    assert.ok(end <= first - 4 && pad + 7 <= end);
    bytes.copy(out, sei);
    out.writeUInt32BE(end - pad - 4, pad);
    out[pad + 4] = 38 << 1;
    out[pad + 5] = 1;
    out.fill(0xff, pad + 6, end - 1);
    out[end - 1] = 0x80;
    write(`inband-${name}.mp4`, out);
  }
  const copies = [];
  const absent = Buffer.from(data);
  for (const [kind, starts] of sets) {
    assert.ok(starts.length >= 2);
    const missing = Buffer.from(data);
    missing[starts[0]] = 38 << 1; // filler NAL, unchanged sample size
    write(`inband-no-${kind}.mp4`, missing);
    const start = starts[0], end = start + data.readUInt32BE(start - 4);
    const original = data.subarray(start - 4, end);
    copies.push(original);
    const conflict = Buffer.from(original);
    conflict[7] ^= 1;
    extra(`conflict-${kind}`, conflict);
    const bad = Buffer.from(data);
    bad.fill(0, start + 2, end);
    write(`inband-invalid-${kind}.mp4`, bad);
    for (const start of starts) absent[start] = 38 << 1;
  }
  extra('duplicate', Buffer.concat(copies));
  // Change just the first ue(v) in the small x265 PPS from 0 to 1.
  const pps = copies[2];
  assert.ok((pps[6] & 128) && !pps.subarray(6).includes(Buffer.from([0, 0, 3])));
  const payload = [...pps.subarray(6)].map(b => b.toString(2).padStart(8, '0')).join('');
  const bits1 = '010' + payload.slice(1).replace(/0+$/, '');
  const next = Buffer.concat([pps.subarray(0, 6), Buffer.from(
    (bits1 + '0000000').match(/.{8}/g).map(b => Number.parseInt(b, 2)))]);
  next.writeUInt32BE(next.length - 4);
  extra('second-pps', next);
  write('inband-absent.mp4', absent);
  const changed = Buffer.from(data);
  changed[sets.get(34)[1] + 3] ^= 1;
  write('inband-changed.mp4', changed);
  const badEntry = Buffer.from(data);
  badEntry.write('hvc1', tag);
  write('inband-wrong-tag.mp4', badEntry);
}

// Encode without in-band parameter sets. Some Matroska writers clear
// array_completeness even when copying an hvc1 input. Exercise both variants
// independently of the installed fixture writer, without changing any NAL.
function hevcPictures() {
  for (const bits of [8, 10]) {
    inbandHevc(bits);
    const name = `complete-${bits}`;
    const hlg = bits === 10 ? ':colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc' : '';
    ff('-f', 'lavfi', '-i', 'testsrc2=size=384x216:rate=30:duration=2.4', ...sound(703),
      '-pix_fmt', bits === 10 ? 'yuv420p10le' : 'yuv420p', '-c:v', 'libx265', '-preset', 'fast',
      '-x265-params', `pools=1:frame-threads=1:log-level=error:bframes=3:repeat-headers=0${hlg}`,
      '-tag:v', 'hvc1', '-g', '30', '-c:a', 'aac', `${name}.mp4`);
    const mp4 = read(`${name}.mp4`);
    const hvcc = mp4.lastIndexOf('hvcC') + 4;
    assert.ok(hvcc > 4 && mp4[hvcc] === 1);
    const flags = [];
    const arrays = new Map();
    let pos = hvcc + 23;
    for (let i = 0; i < mp4[hvcc + 22]; i++) {
      const begin = pos;
      const kind = mp4[pos] & 63;
      if (kind >= 32 && kind <= 34) {
        assert.ok(mp4[pos] & 0x80);
        flags.push(pos - hvcc);
      }
      const count = mp4.readUInt16BE(pos + 1);
      pos += 3;
      for (let j = 0; j < count; j++) pos += 2 + mp4.readUInt16BE(pos);
      arrays.set(kind, mp4.subarray(begin, pos));
    }
    assert.equal(flags.length, 3);
    assert.equal(pos - hvcc + 8, mp4.readUInt32BE(hvcc - 8));
    // Reorder whole arrays, keeping even the SEI bytes and mdat offsets.
    assert.ok(arrays.has(39) && arrays.get(32).length);
    const sei = arrays.get(39);
    arrays.delete(39);
    write(`sei-first-${bits}.mp4`, Buffer.concat([
      mp4.subarray(0, hvcc + 23), sei, ...arrays.values(), mp4.subarray(pos),
    ]));
    ff('-i', `${name}.mp4`, '-c', 'copy', '-tag:v', 'hvc1', `${name}.mov`);
    ff('-i', `${name}.mp4`, '-c', 'copy', '-write_crc32', '0', `writer-${bits}.mkv`);
    const mkv = read(`writer-${bits}.mkv`);
    const index = mkv.indexOf(mp4.subarray(hvcc, hvcc + 23));
    assert.ok(index >= 0);
    for (const offset of flags) mkv[index + offset] |= 0x80;
    assert.deepEqual(mkv.subarray(index, index + pos - hvcc), mp4.subarray(hvcc, pos));
    write(`${name}.mkv`, mkv);
    if (bits === 8) {
      mkv[index + flags[0]] &= 0x7f;
      write('mixed-arrays.mkv', mkv);
      // A reserved bit outside array_completeness. movenc regenerates it,
      // so dropping the final decoder configuration check admits this file.
      mp4[hvcc + 13] ^= 0x80;
      write('changed-config.mp4', mp4);
    }
  }

  // A camera-style QuickTime layout. Repurpose a synthetic timecode data
  // entry as opaque timed metadata, and mark a second audio entry unknown.
  // No actual camera recordings, identifiers or location metadata.
  ff('-display_rotation', '90', '-i', 'complete-10.mp4', ...sound(809),
    '-map', '0:v', '-map', '0:a', '-map', '1:a', '-c', 'copy', '-tag:v', 'hvc1',
    '-c:a:1', 'pcm_s16le', '-movflags', '+write_colr', '-timecode', '00:00:00:00', 'timed.mov');
  const mov = read('timed.mov');
  const data = mov.lastIndexOf('stsd');
  const handler = mov.indexOf('hdlr', mov.lastIndexOf('mdia', data));
  const pcm = mov.lastIndexOf('stsd', data - 1);
  for (const [offset, from, to] of [
    [handler + 12, 'tmcd', 'meta'], [data + 16, 'tmcd', 'mebx'], [pcm + 16, 'sowt', 'xunk'],
  ]) {
    assert.equal(mov.toString('ascii', offset, offset + 4), from);
    mov.write(to, offset, 'ascii');
  }
  write('camera-hlg.mov', mov);
}

if (mode === '--bench') {
  // Include AVC filler NAL units to hit the byte targets with the same
  // dimensions, frame rate and audio. This measures copy I/O, not decoding.
  for (const [seconds, rate, name] of [[60, '8M', '60s'], [300, '7904k', '300MB'], [300, '26570k', '1GB']]) {
    ff('-f', 'lavfi', '-i', `testsrc2=size=640x360:rate=25:duration=${seconds}`, ...sound(880, seconds),
      '-c:v', 'libx264', '-threads:v', '3', '-preset', 'veryfast', '-g', '50', '-bf', '3',
      '-b:v', rate, '-minrate', rate, '-maxrate', rate, '-bufsize', rate,
      '-x264-params', 'nal-hrd=cbr:force-cfr=1', '-c:a', 'aac', '-b:a', '96k', `${name}.mkv`);
  }
  const tones = [373, 557, 719, 67, 967, 1193].map(hz => `0.5*sin(2*PI*${hz}*t)`).join('|');
  ff('-i', '300MB.mkv', '-itsoffset', '0.4', '-f', 'lavfi', '-i',
    `aevalsrc=${tones}:s=48000:d=300:c=5.1`, '-map', '0:v:0', '-map', '1:a:0',
    '-c:v', 'copy', '-c:a', 'ac3', '-b:a', '448k', 'surround-300s.mkv');
} else {
  hevcPictures();
  // The moov index exceeds the silent audio's mdat. Faststart has to
  // seek beyond the end of the file before moving the first packet.
  for (const container of ['mp4', 'mkv']) {
    ff('-f', 'lavfi', '-i', 'color=black:size=96x64:rate=25:duration=2',
      '-f', 'lavfi', '-i', 'anullsrc=channel_layout=stereo:sample_rate=48000:duration=2',
      '-c:v', 'libx264', '-threads:v', '1', '-bf', '2', '-c:a', 'aac', `tiny.${container}`);
    ff('-f', 'lavfi', '-i', 'testsrc2=size=192x112:rate=25:duration=2', ...sound(642),
      '-vf', "setpts='PTS+if(gte(N,25),200,0)'", '-fps_mode', 'vfr',
      '-c:v', 'libx264', '-threads:v', '1', '-bf', '0', '-c:a', 'aac', `long-mid.${container}`);
  }
  for (const [format, container] of [['yuv422p', 'mp4'], ['yuv444p', 'mkv']]) {
    ff('-f', 'lavfi', '-i', 'testsrc2=size=192x112:rate=25:duration=2', ...sound(483),
      '-c:v', 'libx264', '-threads:v', '1', '-pix_fmt', format, '-c:a', 'aac', `${format}.${container}`);
  }
  const matrix = [];
  const audio = ['aac', 'flac', 'mp3', 'ac3', 'eac3', 'opus'];
  const encoders = { mp3: 'libmp3lame', opus: 'libopus', dts: 'dca' };
  for (const [video, codec, depth] of [
    ['avc', 'h264', 8], ['avc10', 'h264', 10], ['hevc', 'hevc', 8],
    ['hevc10', 'hevc', 10], ['av1', 'av1', 8],
  ]) {
    const encoder = {
      h264: ['libx264', '-preset', 'fast', '-bf', '3'],
      hevc: ['libx265', '-preset', 'fast', '-x265-params', 'pools=1:frame-threads=1:log-level=error:bframes=3'],
      av1: ['libaom-av1', '-cpu-used', '8', '-crf', '38'],
    }[codec];
    const picture = `${video}.mp4`;
    ff('-f', 'lavfi', '-i', 'testsrc2=size=384x216:rate=25:duration=2.4',
      '-pix_fmt', depth === 8 ? 'yuv420p' : 'yuv420p10le', '-c:v', ...encoder,
      '-threads:v', '2', '-g', '25', picture);

    function mux(container, codecs, suffix = '') {
      const name = `${video}${suffix}.${container}`;
      ff('-i', picture, '-itsoffset', '0.400', ...sound(731),
        '-map', '0:v', ...codecs.flatMap(() => ['-map', '1:a']),
        '-c:v', 'copy', ...codecs.flatMap((c, i) => [
          `-c:a:${i}`, encoders[c] ?? c,
          `-ac:a:${i}`, ['ac3', 'eac3'].includes(c) ? '6' : '2',
        ]), '-strict', '-2', name);
      matrix.push({ name, codec, depth, audio: codecs });
    }
    mux('mkv', [...audio, 'dts', 'truehd']);
    mux('mp4', [...audio, 'dts'], '-all');
    // This writer cannot finalize TrueHD with the other tracks in one
    // movie. Keep a separate sample with no usable audio for each picture.
    ff('-i', picture, ...sound(731), '-c:v', 'copy', '-c:a', 'truehd',
      '-strict', '-2', `${video}-truehd.mp4`);
    // Enhanced FLV has single-track audio support in the fixture writer.
    for (const c of audio) mux('flv', [c], '-' + c);
    if (codec !== 'av1') mux('mov', ['aac', 'mp3', 'ac3', 'eac3', 'dts']);
  }

  for (const direction of ['late', 'early', 'global']) {
    for (const codec of ['flac', 'aac', 'ac3']) {
      const videoStart = { late: 0, early: 0.4, global: 1 }[direction];
      const audioStart = { late: 0.4, early: 0, global: 1 }[direction];
      ff('-itsoffset', String(videoStart), '-i', 'avc.mp4',
        '-itsoffset', String(audioStart), ...sound(911),
        '-map', '0:v', '-map', '1:a', '-c:v', 'copy', '-c:a', codec, '-ac', '2',
        '-strict', '-2', '-write_crc32', '0', `${direction}-${codec}.mkv`);
    }
  }
  // The MP4 media edit includes encoder priming and part of the source.
  for (const us of [5000, 22667, 43333]) {
    ff('-i', 'avc.mp4', '-itsoffset', String(-us / 1e6), ...sound(863),
      '-c:v', 'copy', '-c:a', 'aac', '-ac', '2', '-avoid_negative_ts', 'disabled',
      '-movflags', '+faststart', `edit-${us}.mp4`);
  }
  // Generate a 400 ms empty edit followed by an audio edit. Trim the start
  // of the second edit, including some audible samples. Keep mdat intact.
  ff('-i', 'avc.mp4', '-itsoffset', '0.421333', ...sound(838, 1.75),
    '-c:v', 'copy', '-c:a', 'aac', '-ac', '2', '-use_editlist', '1',
    '-movie_timescale', '1000', 'late-edit-base.mp4');
  const base = read('late-edit-base.mp4');
  const edit = base.lastIndexOf('elst');
  const track = base.lastIndexOf('tkhd', edit);
  assert.ok(track > 0 && edit > track && base[track + 4] === 0 && base[edit + 4] === 0);
  assert.equal(base.readUInt32BE(edit + 8), 2);
  assert.equal(base.readUInt32BE(edit + 12), 400);
  assert.equal(base.readInt32BE(edit + 16), -1);
  assert.equal(base.readUInt32BE(edit + 28), 0);
  for (const samples of [1024, 1264, 2112, 3104]) {
    const changed = Buffer.from(base);
    const length = base.readUInt32BE(edit + 24) - Math.round(samples / 48);
    changed.writeUInt32BE(length, edit + 24);
    changed.writeUInt32BE(samples, edit + 28);
    changed.writeUInt32BE(400 + length, track + 24);
    write(`late-edit-${samples}.mp4`, changed);
  }
  // Keep lengths and timestamps intact. Flipping a bit inside a FLAC
  // frame must fail the decoder CRC check during delayed-track conversion.
  const damaged = read('late-flac.mkv');
  const { pos, size } = audioPackets('late-flac.mkv', 0)[5];
  const inside = Number(pos) + Math.floor(Number(size) / 2);
  assert.ok(size > 100 && inside > 0 && inside < damaged.length);
  damaged[inside] ^= 1;
  write('damaged.mkv', damaged);
  // These streams are eligible for copy. Damage only their payloads after
  // the probe window, leaving the MP4 sample tables and third audio intact.
  ff('-i', 'avc.mp4', ...sound(733), ...sound(897),
    '-map', '0:v', '-map', '1:a', '-map', '1:a', '-map', '2:a',
    '-c:v', 'copy', '-c:a', 'aac', '-c:a:1', 'flac', '-strict', '-2', 'intact-copy.mp4');
  const aac = audioPackets('intact-copy.mp4', 0);
  const flac = audioPackets('intact-copy.mp4', 1);
  const middle = Math.floor(aac.length / 2);
  assert.ok(aac.length > 100 && aac.length < 150 && flac.length > 10);
  const corrupt = read('intact-copy.mp4');
  damage(corrupt, aac[middle], 'zero');
  damage(corrupt, aac[middle + 1], 'zero');
  damage(corrupt, flac[Math.floor(flac.length / 2)], 'crc');
  write('damaged-copy.mp4', corrupt);
  // A short final access unit and a single full missing block. Packet 0
  // contains the priming delay, packet 1 is the first audible block.
  for (const [name, indices, mode] of [
    ['middle', [middle], 'half'], ['tail', [-1], 'zero'],
    ['preroll', [0], 'zero'], ['first', [1], 'zero'],
    ['second', [2], 'zero'], ['third', [3], 'zero'],
    ['erased', [middle], 'erased'], ['erased-tail', [-1], 'erased'],
    ['erased-start', [0], 'erased'], ['erased-pair', [middle, middle + 1], 'erased'],
    ['header', [middle], 'header'], ['prefix', [middle], 'prefix'],
    ['except-last', [middle], 'except-last'], ['prefix-pair', [middle, middle + 1], 'prefix'],
    ['frequent', [10, 90], 'zero'],
  ]) {
    const data = read('intact-copy.mp4');
    for (const index of indices) damage(data, aac.at(index), mode);
    write(`aac-fault-${name}.mp4`, data);
  }
  // Two missing units among 210 audible ones are below the 1% cap.
  // Vary the gap independently of that cap.
  ff('-i', 'avc.mp4', ...sound(733, 4.48), '-c:v', 'copy', '-c:a', 'aac', 'long-audio.mp4');
  const longer = audioPackets('long-audio.mp4', 0);
  assert.equal(longer.length, 211);
  for (const [name, second] of [['close', 75], ['spaced', 122]]) {
    const data = read('long-audio.mp4');
    for (const index of [35, second]) damage(data, longer[index], 'zero');
    write(`aac-fault-${name}.mp4`, data);
  }
  const late = read('late-aac.mkv');
  const block = audioPackets('late-aac.mkv', 0)[middle];
  // Matroska pos points to the block header (track 2, timecode, flags).
  const header = Number(block.pos);
  assert.equal(late[header], 0x82);
  assert.equal(late[header + 3] & 6, 0); // no lacing
  damage(late, { ...block, pos: header + 4 }, 'zero');
  write('aac-fault-late.mkv', late);
  late.writeInt16BE(late.readInt16BE(header + 1) + 5, header + 1);
  write('aac-fault-drift.mkv', late);
  for (const ms of [10, 11, 400]) {
    ff('-itsoffset', '1', '-i', 'avc.mp4', '-itsoffset', String(1 + ms / 1000), ...sound(911),
      '-c:v', 'copy', '-c:a', 'flac', `global-late-${ms}.mkv`);
  }
  for (const ms of [3960, 3970, 5000, 12000]) {
    ff('-itsoffset', String(ms / 1000), '-i', 'avc.mp4', ...sound(836, Math.max(8, ms / 1000 + 3)),
      '-c:v', 'copy', '-c:a', 'flac', `hold-${ms}.mkv`);
  }
  for (const [rate, channels] of [[44100, 1], [16000, 1], [48000, 6]]) {
    for (const ext of ['mkv', 'mp4', 'mov', 'flv']) {
      ff('-i', 'avc.mp4', '-itsoffset', '0.4', ...sound(863, 2.4, rate),
        '-c:v', 'copy', '-c:a', 'aac', '-ac', String(channels), `late-aac-${rate}-${channels}.${ext}`);
    }
  }
  // The MP4 sample entry's 16.16 rate field cannot express 96 or 192 kHz.
  // Check that the FLAC STREAMINFO still carries the full rate and depth.
  for (const rate of [44100, 96000, 192000]) {
    ff('-i', 'avc.mp4', ...sound(836, 2.4, rate), '-c:v', 'copy',
      '-c:a', 'flac', '-ac', '2', '-sample_fmt', 's32', '-bits_per_raw_sample', '24',
      `flac-24-${rate}.mkv`);
  }
  // 300 ms each of FL, FR, FC, LFE, BL, BR. Then 600 ms of in-phase
  // full-scale input. A low-frequency test tone exercises the LFE path
  // even in encoders which low-pass that channel.
  const solo = [800, 800, 800, 80, 800, 800].map((hz, i) =>
    `sin(2*PI*${hz}*t)*(0.7*between(n,${i * 14400},${(i + 1) * 14400 - 1})+0.999*gte(n,86400))`).join('|');
  for (const codec of ['aac', 'flac', 'ac3', 'eac3', 'opus']) {
    for (const [direction, video, audio] of [['early', 0.4, 0], ['late', 0, 0.4], ['global', 1, 1]]) {
      ff('-itsoffset', String(video), '-i', 'avc.mp4', '-itsoffset', String(audio),
        '-f', 'lavfi', '-i', `aevalsrc='${solo}':s=48000:d=2.4:c=5.1`,
        '-c:v', 'copy', '-c:a', encoders[codec] ?? codec,
        ...(codec === 'flac' ? ['-sample_fmt', 's32', '-bits_per_raw_sample', '24'] : ['-b:a', '448k']),
        `surround-${direction}-${codec}.mkv`);
    }
  }
  // Only the selected tracks participate in the program origin.
  ff('-itsoffset', '0.4', '-i', 'avc.mp4', ...sound(560),
    '-itsoffset', '0.8', ...sound(670), '-map', '0:v', '-map', '1:a', '-map', '2:a',
    '-c:v', 'copy', '-c:a', 'flac', 'staggered.mkv');
  ff('-itsoffset', '0.010', '-i', 'avc.mp4', ...sound(560),
    '-itsoffset', '0.400', ...sound(670), '-map', '0:v', '-map', '1:a', '-map', '2:a',
    '-c:v', 'copy', '-c:a:0', 'flac', '-c:a:1', 'aac', 'late-rounded.mkv');
  write('line.srt', '1\n00:00:00,000 --> 00:00:01,000\nCaption\n');
  ff('-f', 'lavfi', '-i', 'color=blue:size=80x64', '-frames:v', '1', '-c:v', 'mjpeg', 'cover.jpg');
  ff('-i', 'avc.mp4', ...sound(601), ...sound(733), '-i', 'line.srt',
    '-map', '0:v', '-map', '1:a', '-map', '2:a', '-map', '3:s', '-c:v', 'copy',
    '-c:a:0', 'flac', '-c:a:1', 'aac', '-c:s', 'srt',
    '-metadata:s:a:0', 'title=伴奏 🎤', '-metadata:s:a:0', 'language=zho',
    '-metadata:s:a:1', 'title=歌声', '-metadata:s:a:1', 'language=jpn',
    '-disposition:a:0', '0', '-disposition:a:1', 'default',
    '-attach', 'cover.jpg', '-metadata:s:t:0', 'mimetype=image/jpeg', '双轨 日本語 🎤.mkv');
  ff('-display_rotation', '90', '-i', 'avc.mp4', ...sound(571), '-i', 'cover.jpg',
    '-map', '0:v', '-map', '1:a', '-map', '2:v', '-c:v', 'copy', '-c:a', 'aac',
    '-disposition:v:1', 'attached_pic', '-metadata', 'title=discard-this-tag', 'rotated.mp4');
  ff('-i', 'rotated.mp4', '-map', '0:a', '-map', '0:v:1', '-c', 'copy',
    '-disposition:v:0', 'attached_pic', 'cover-only.m4a');
  ff('-i', 'avc.mp4', '-i', 'hevc10.mp4', ...sound(731), '-map', '0:v', '-map', '1:v', '-map', '2:a',
    '-disposition:v:0', '0', '-disposition:v:1', 'default', '-c:v', 'copy', '-c:a', 'flac', 'two-video.mkv');
  ff('-i', 'av1.mp4', ...sound(731), '-c:v', 'copy', '-c:a', 'libopus', '-f', 'webm', 'webm.mkv');
  ff('-i', 'avc.mp4', ...sound(731), '-c:v', 'copy', '-c:a', 'aac',
    '-metadata:s:a:0', 'handler_name=专用音轨 🎤', '-metadata:s:a:0', 'language=jpn', 'handler.mp4');
  ff('-i', 'avc.mp4', ...sound(701), '-af', hole(2.4),
    '-c:v', 'copy', '-c:a', 'flac', 'hole.mkv');
  // The earliest stream fails only after writing. Dropping it must also
  // remove the 400 ms hold / silence from the two remaining tracks.
  ff('-itsoffset', '0.4', '-i', 'avc.mp4', '-itsoffset', '0.4', ...sound(701),
    ...sound(806), '-itsoffset', '600.401', ...sound(903, 0.3),
    '-map', '0:v', '-map', '1:a', '-map', '2:a', '-map', '1:a', '-map', '3:a', '-map', '2:a',
    '-filter:a:1', hole(2.8),
    '-c:v', 'copy', '-c:a', 'flac', '-c:a:4', 'dca', '-strict', '-2', 'partial-gap.mkv');
  for (const ms of [600000, 600001]) {
    // Matroska carries AAC CodecDelay. At 32 kHz the 1024-sample preroll
    // is exactly 32 ms, so the audible start lands on the requested tick.
    ff('-i', 'avc.mp4', '-itsoffset', String(ms / 1000), ...sound(781, 0.3, 32000),
      '-c:v', 'copy', '-c:a', 'aac', `prefix-${ms}.mkv`);
  }
  // Cut without encoding, 6.5 seconds after the only key picture. Both tracks
  // keep what lies between and skip it with an edit.
  ff('-f', 'lavfi', '-i', 'testsrc2=size=96x64:rate=25:duration=10', ...sound(440, 10),
    '-c:v', 'libx264', '-threads:v', '1', '-preset', 'ultrafast', '-g', '500', '-sc_threshold', '0',
    '-c:a', 'aac', 'uncut.mp4');
  ff('-ss', '6.5', '-i', 'uncut.mp4', '-c', 'copy', 'cut.mp4');
  ff('-i', 'cut.mp4', '-c', 'copy', 'cut.mkv');
  ff('-itsoffset', '600.001', '-i', 'avc.mp4', ...sound(914),
    '-c:v', 'copy', '-c:a', 'flac', 'excessive-picture.mkv');
  ff('-i', 'avc.mp4', '-c:v', 'copy', '-output_ts_offset', '1', '-movflags', '+faststart',
    'nonzero-picture.mp4');
  ff('-f', 'lavfi', '-i', 'color=blue:size=8208x64:rate=25:duration=1.2', ...sound(732, 1),
    '-c:v', 'libx264', '-threads:v', '1', '-preset', 'ultrafast', '-c:a', 'aac', 'cover-budget-wide.mp4');
  // The first picture and the midpoint are both red. The only blue frame
  // is the preceding key picture, 375 frames before the midpoint.
  ff('-f', 'lavfi', '-i', 'color=red:size=96x64:rate=25:duration=60', ...sound(732, 1),
    '-vf', "drawbox=color=blue:t=fill:enable='eq(n,375)'",
    '-c:v', 'libx264', '-threads:v', '1', '-preset', 'veryfast', '-g', '1600', '-bf', '3',
    '-sc_threshold', '0', '-force_key_frames', '15', '-c:a', 'aac', 'cover-budget-long-gop.mp4');
  ff('-f', 'lavfi', '-i', 'testsrc2=size=384x216:rate=30:duration=2.4', ...sound(625, 2.4, 44100),
    '-vf', "select='if(lt(t,1),1,not(mod(n,3)))'", '-fps_mode', 'vfr',
    '-c:v', 'libx264', '-threads:v', '2', '-bf', '3', '-g', '30', '-c:a', 'libmp3lame', 'vfr.mkv');
  // The video midpoint is green. The container midpoint and attached image
  // are blue. A keyframe-only or whole-container implementation fails here.
  ff('-f', 'lavfi', '-i', 'color=blue:size=640x360:rate=25:duration=2',
    ...sound(673, 3.5), '-vf', "drawbox=c=lime:t=fill:enable='between(t,0.96,1.04)'",
    '-g', '100', '-sc_threshold', '0', '-c:v', 'libx264', '-threads:v', '2',
    '-c:a', 'flac', '-metadata', 'title=discard-this-tag', 'middle.mkv');
  // A black midpoint is still the requested frame. A search for a brighter
  // picture on either side would instead produce a red cover.
  ff('-f', 'lavfi', '-i', 'color=red:size=384x216:rate=25:duration=2', ...sound(441, 2),
    '-vf', "drawbox=c=black:t=fill:enable='between(t,0.96,1.04)'",
    '-g', '100', '-sc_threshold', '0', '-c:v', 'libx264', '-threads:v', '2',
    '-c:a', 'aac', '-metadata', 'title=MEDIA_TAG_5089', 'black-middle.mp4');
  ff('-i', 'avc.mp4', ...sound(892), '-c:v', 'mpeg4', '-c:a', 'aac', 'unsupported.mp4');
  ff('-i', 'avc.mp4', ...sound(421), '-map', '0:v', '-map', '1:a', '-map', '1:a',
    '-c:v', 'copy', '-c:a:0', 'dca', '-c:a:1', 'flac', '-strict', '-2', 'partial.mkv');
  ff('-i', 'avc.mp4', ...sound(443), '-map', '0:v', '-map', '1:a',
    '-c:v', 'copy', '-c:a', 'truehd', '-strict', '-2', 'no-audio.mkv');
  ff('-i', 'avc.mp4', '-c:v', 'copy', '-movflags', '+faststart', 'fast.mp4');
  const real = read('双轨 日本語 🎤.mkv');
  write('slice.bin', Buffer.concat([Buffer.alloc(913, 0x42), real, Buffer.alloc(2048, 0xaa)]));
  write('wrong.mov', real);
  write('junk.mp4', Buffer.alloc(4096, 0xe3));
  for (const name of ['fast.mp4', 'late-flac.mkv', 'avc-aac.flv']) {
    const bytes = read(name);
    write('truncated-' + name, bytes.subarray(0, Math.floor(bytes.length * 0.72)));
  }
  write('matrix.json', JSON.stringify(matrix));
  console.log(`Generated ${matrix.length} matrix inputs and independent timing, metadata and error cases.`);
}
