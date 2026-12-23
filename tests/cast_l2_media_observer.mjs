// Self-describing fixture songs and an independent observer for what a cast
// receiver was actually sent. Every picture carries its song number and frame
// number as a row of black and white cells; every instant of audio carries
// its song, source time, key shift and track as three tones. So one decoded
// capture tells which source moment was shown and heard at each stream time,
// without trusting any position or state reported by the Host.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {existsSync, mkdirSync, renameSync, statSync} from 'node:fs';
import {open} from 'node:fs/promises';
import path from 'node:path';

const FFMPEG = process.env.BILIKARA_TEST_FIXTURE_FFMPEG || 'ffmpeg';
const FFPROBE = process.env.BILIKARA_TEST_FIXTURE_FFPROBE || 'ffprobe';

// ---- fixture songs ---------------------------------------------------------

/** Cells of the picture row: white, black, 4 song bits, 14 frame bits, 3 parities, white. */
const CELLS = 24, SONG_BITS = 4, FRAME_BITS = 14, LEFT = 0.15, SPAN = 0.7, TOP = 0.61, HEIGHT = 0.06;
/** Tones: a pilot, one naming the song, and a ramp naming the source second. */
const PILOT = 1000, SONG_TONE = index => 0.5 + 0.03 * index, RAMP = 3000, SLOPE = 40;
/** The second track plays the same tones a quarter tone higher. */
const TRACK = 2 ** (0.5 / 12);

/** `audioSeconds` may end before the picture; `rate` is the audio sample rate. */
export const SONGS = [
  {name: 'hd30', size: '1920x1080', fps: '30', seconds: 110, codec: 'libx264', audio: 'aac', rate: 48000},
  {name: 'film', size: '1920x1080', fps: '24000/1001', seconds: 95, codec: 'libx264', audio: 'flac', rate: 48000},
  {name: 'hd60', size: '1920x1080', fps: '60', seconds: 75, codec: 'libx264', audio: 'aac', rate: 48000},
  {name: 'square', size: '960x720', fps: '25', seconds: 88, codec: 'libx264', audio: 'aac', rate: 44100},
  {name: 'hevc', size: '852x480', fps: '30', seconds: 70, codec: 'libx265', audio: 'aac', rate: 48000},
  {name: 'short-audio', size: '1280x720', fps: '30', seconds: 60, audioSeconds: 56, codec: 'libx264', audio: 'aac', rate: 48000},
].map((song, index) => ({...song, index}));
const rational = text => { const [n, d = 1] = text.split('/').map(Number); return n / d; };

function run(program, args, {input, timeout = 600_000} = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(program, args, {stdio: [input ? 'pipe' : 'ignore', 'pipe', 'pipe']});
    let errors = ''; const chunks = [];
    const timer = setTimeout(() => child.kill('SIGKILL'), timeout);
    child.stdout.on('data', data => chunks.push(data));
    child.stderr.on('data', data => { errors = (errors + data).slice(-8000); });
    child.on('error', reject);
    child.on('close', status => { clearTimeout(timer);
      if (status === 0) resolve(Buffer.concat(chunks)); else reject(new Error(`${program} failed (${status}): ${errors}`)); });
    if (input) child.stdin.end(input);
  });
}

function drawing(song) {
  const cell = SPAN / CELLS, bit = k => `floor(n/${2 ** k})`;
  const box = (index, enable) => `drawbox=x=iw*${(LEFT + cell * index).toFixed(5)}:y=ih*${TOP}:w=iw*${cell.toFixed(5)}:h=ih*${HEIGHT}:color=white:t=fill${enable ? `:enable='${enable}'` : ''}`;
  const boxes = [`drawbox=x=iw*${LEFT - cell}:y=ih*${TOP - 0.01}:w=iw*${SPAN + 2 * cell}:h=ih*${HEIGHT + 0.02}:color=black:t=fill`, box(0)];
  for (let k = 0; k < SONG_BITS; k++) if (song.index >> k & 1) boxes.push(box(2 + k));
  for (let k = 0; k < FRAME_BITS; k++) boxes.push(box(2 + SONG_BITS + k, `eq(mod(${bit(k)},2),1)`));
  for (let g = 0; g < 3; g++) {
    const terms = [String(parity(song.index << FRAME_BITS, g))];
    for (let k = g; k < FRAME_BITS; k += 3) terms.push(bit(k));
    boxes.push(box(2 + SONG_BITS + FRAME_BITS + g, `eq(mod(${terms.join('+')},2),1)`));
  }
  boxes.push(box(CELLS - 1));
  return boxes.join(',');
}
/** Parity of every third bit; song bits sit above the frame bits. */
function parity(value, group) {
  let sum = 0;
  for (let k = group; k < SONG_BITS + FRAME_BITS; k += 3) sum += Math.floor(value / 2 ** k) % 2;
  return sum % 2;
}

/** Makes missing fixture files once in `directory`; returns name -> song with paths. */
export async function makeSongs(directory, names = SONGS.map(song => song.name)) {
  mkdirSync(directory, {recursive: true});
  const songs = {};
  for (const song of SONGS.filter(song => names.includes(song.name))) {
    const video = path.join(directory, `${song.name}.mp4`), fps = rational(song.fps);
    assert.ok(song.seconds * fps < 2 ** FRAME_BITS, `${song.name} fits the frame counter`);
    if (!existsSync(video)) {
      const gop = String(Math.round(fps * 5)), x265 = song.codec === 'libx265';
      await run(FFMPEG, ['-hide_banner', '-loglevel', 'error', '-y', '-f', 'lavfi', '-i', `testsrc2=s=${song.size}:r=${song.fps}:d=${song.seconds}`,
        '-vf', drawing(song), '-c:v', song.codec, '-preset', 'veryfast', '-threads', '3', '-pix_fmt', 'yuv420p', '-g', gop, '-b:v', '3M', '-maxrate', '5M', '-bufsize', '6M',
        ...(x265 ? ['-x265-params', 'log-level=error:pools=3', '-tag:v', 'hvc1'] : ['-bf', '3']), '-movflags', '+faststart', `${video}.part.mp4`]);
      renameSync(`${video}.part.mp4`, video);
    }
    const audio = {};
    for (const [id, factor] of [['original', 1], ['instrumental', TRACK]]) {
      const file = path.join(directory, `${song.name}-${id}.${song.audio === 'flac' ? 'mp4' : 'm4a'}`), tone = (f, a) => `${a}*sin(2*PI*${(f * factor).toFixed(6)}*t)`;
      if (!existsSync(file)) {
        const expression = `${tone(PILOT, 0.2)}+${tone(PILOT * SONG_TONE(song.index), 0.08)}+0.16*sin(2*PI*${factor.toFixed(9)}*(${RAMP}*t+${SLOPE / 2}*t*t))`;
        await run(FFMPEG, ['-hide_banner', '-loglevel', 'error', '-y', '-f', 'lavfi', '-i', `aevalsrc='${expression}|${expression}':s=${song.rate}:d=${song.audioSeconds ?? song.seconds}`,
          ...(song.audio === 'flac' ? ['-c:a', 'flac', '-strict', '-2'] : ['-c:a', 'aac', '-b:a', '192k']), `${file}.part.mp4`]);
        renameSync(`${file}.part.mp4`, file);
      }
      audio[id] = file;
    }
    songs[song.name] = {...song, video, audio, bytes: statSync(video).size};
  }
  return songs;
}

// ---- transport stream ------------------------------------------------------

const WRAP = 2 ** 33;
/**
 * Follows a TS as it arrives: PES times of both tracks, AAC continuity, and
 * how far the received media reaches ahead of real time. Constant memory.
 */
export class TransportObserver {
  constructor() {
    this.rest = Buffer.alloc(0);
    this.bytes = 0; this.packets = 0; this.lostSync = 0;
    this.audio = {count: 0, first: null, last: null, gaps: [], gapTotal: 0};
    this.video = {count: 0, first: null, last: null, backwards: 0, longest: 0, longestAt: 0};
    this.uncovered = 0; this.continuity = new Map(); this.continuityErrors = 0;
  }
  push(chunk) {
    this.bytes += chunk.length;
    let data = this.rest.length ? Buffer.concat([this.rest, chunk]) : chunk, at = 0;
    for (; at + 188 <= data.length; at += 188) {
      if (data[at] !== 0x47) { this.lostSync++; continue; }
      this.packet(data.subarray(at, at + 188));
    }
    this.rest = Buffer.from(data.subarray(at));
  }
  packet(p) {
    this.packets++;
    const pid = (p[1] & 31) << 8 | p[2];
    if (p[3] & 16) {
      const counter = p[3] & 15, before = this.continuity.get(pid);
      if (before !== undefined && (before + 1 & 15) !== counter) this.continuityErrors++;
      this.continuity.set(pid, counter);
    }
    if (!(p[1] & 64) || !(p[3] & 16)) return;
    const pes = p.subarray(p[3] & 32 ? 5 + p[4] : 4);
    if (pes.length < 14 || pes[0] || pes[1] || pes[2] !== 1 || !(pes[7] & 128)) return;
    const raw = (pes[9] >> 1 & 7) * 2 ** 30 + pes[10] * 2 ** 22 + (pes[11] >> 1) * 2 ** 15 + pes[12] * 128 + (pes[13] >> 1);
    const track = (pes[3] & 0xe0) === 0xc0 ? this.audio : (pes[3] & 0xf0) === 0xe0 ? this.video : null;
    if (!track) return;
    const pts = track.last === null ? raw : raw + Math.round((track.last - raw) / WRAP) * WRAP;
    if (track === this.audio) {
      const end = track.last === null ? pts : track.last + 1920;
      if (pts !== end) { track.gapTotal += pts - end; if (track.gaps.length < 64) track.gaps.push({at: end / 90000, ms: (pts - end) / 90}); }
    } else {
      if (track.last !== null) {
        const step = pts - track.last;
        if (step <= 0) track.backwards++;
        if (step > track.longest) { track.longest = step; track.longestAt = track.last / 90000; }
      }
      if (this.audio.last === null || this.audio.last + 1920 <= pts) this.uncovered++;
    }
    track.first ??= pts; track.last = pts; track.count++;
  }
  /** Seconds of stream received so far (audio leads the pictures). */
  seconds() { return this.audio.last === null ? 0 : (this.audio.last + 1920 - this.audio.first) / 90000; }
  report() {
    return {bytes: this.bytes, packets: this.packets, lost_sync: this.lostSync, continuity_errors: this.continuityErrors,
      audio_frames: this.audio.count, audio_seconds: +this.seconds().toFixed(3), audio_gaps: this.audio.gaps, audio_gap_total_ms: this.audio.gapTotal / 90,
      pictures: this.video.count, pictures_backwards: this.video.backwards, longest_picture_step_ms: +(this.video.longest / 90).toFixed(1),
      longest_picture_step_at: +this.video.longestAt.toFixed(2), pictures_ahead_of_audio: this.uncovered};
  }
}
export async function observeFile(file) {
  const observer = new TransportObserver(), handle = await open(file);
  try { for await (const chunk of handle.createReadStream({highWaterMark: 188 * 4096})) observer.push(chunk); } finally { await handle.close(); }
  return observer.report();
}

// ---- decoded pictures ------------------------------------------------------

/** Reads one row of 320 averaged grey values; null when no valid code is shown. */
function readCode(row) {
  // A 4:3 source sits in the middle of the 16:9 picture.
  for (const [left, span] of [[LEFT, SPAN], [0.5 + (LEFT - 0.5) * 0.75, SPAN * 0.75]]) {
    const cell = span / CELLS * 320, bits = [];
    let contrast = 255;
    for (let i = 0; i < CELLS; i++) {
      const from = left * 320 + cell * i, a = Math.round(from + cell * 0.3), b = Math.max(a + 1, Math.round(from + cell * 0.7));
      let sum = 0;
      for (let x = a; x < b; x++) sum += row[x];
      const level = sum / (b - a);
      contrast = Math.min(contrast, Math.abs(level - 126));
      bits.push(level > 126 ? 1 : 0);
    }
    if (contrast < 40 || !bits[0] || bits[1] || !bits[CELLS - 1]) continue;
    const number = (from, count) => bits.slice(from, from + count).reduce((value, bit, k) => value + bit * 2 ** k, 0);
    const song = number(2, SONG_BITS), frame = number(2 + SONG_BITS, FRAME_BITS), value = song * 2 ** FRAME_BITS + frame;
    if ([0, 1, 2].every(g => bits[2 + SONG_BITS + FRAME_BITS + g] === parity(value, g))) return {song, frame};
  }
  return null;
}

/** Every decoded picture: `{pts, song, source}`; song is null on a card. */
export async function readPictures(file) {
  const times = (await run(FFPROBE, ['-v', 'error', '-threads', '2', '-select_streams', 'v:0', '-show_entries', 'frame=best_effort_timestamp_time', '-of', 'csv=p=0', file], {timeout: 1_200_000}))
    .toString('utf8').split('\n').map(line => parseFloat(line)).filter(Number.isFinite);
  const pictures = [], size = 320 * 2;
  await stream(FFMPEG, ['-hide_banner', '-loglevel', 'error', '-threads', '2', '-i', file, '-map', '0:v:0', '-vsync', 'passthrough',
    '-vf', `crop=iw:ih*${HEIGHT * 0.6}:0:ih*${TOP + HEIGHT * 0.2},scale=320:2:flags=area,format=gray`, '-f', 'rawvideo', 'pipe:1'], size, row => {
    const line = new Uint8Array(320);
    for (let x = 0; x < 320; x++) line[x] = (row[x] + row[x + 320]) >> 1;
    const code = readCode(line);
    pictures.push(code && SONGS[code.song] ? {pts: 0, song: code.song, source: code.frame / rational(SONGS[code.song].fps)} : {pts: 0, song: null, source: null});
  });
  assert.equal(pictures.length, times.length, 'every picture has a time');
  pictures.forEach((picture, i) => { picture.pts = times[i]; });
  return pictures;
}

/** Runs a decoder and hands over fixed-size records without keeping them. */
function stream(program, args, size, record) {
  return new Promise((resolve, reject) => {
    const child = spawn(program, args, {stdio: ['ignore', 'pipe', 'pipe']});
    let rest = Buffer.alloc(0), errors = '';
    child.stderr.on('data', data => { errors = (errors + data).slice(-8000); });
    child.stdout.on('data', chunk => {
      const data = rest.length ? Buffer.concat([rest, chunk]) : chunk;
      let at = 0;
      for (; at + size <= data.length; at += size) record(data.subarray(at, at + size));
      rest = Buffer.from(data.subarray(at));
    });
    child.on('error', reject);
    child.on('close', status => status === 0 ? resolve(errors) : reject(new Error(`${program} failed (${status}): ${errors}`)));
  });
}

// ---- decoded audio ---------------------------------------------------------

const WINDOW = 4096, HOP = 1024, RATE = 48000;
const hann = Float64Array.from({length: WINDOW}, (_, i) => 0.5 - 0.5 * Math.cos(2 * Math.PI * i / WINDOW));
const cosines = Float64Array.from({length: WINDOW / 2}, (_, i) => Math.cos(2 * Math.PI * i / WINDOW));
const sines = Float64Array.from({length: WINDOW / 2}, (_, i) => -Math.sin(2 * Math.PI * i / WINDOW));
function transform(re, im) {
  for (let i = 1, j = 0; i < WINDOW; i++) {
    let bit = WINDOW >> 1;
    for (; j & bit; bit >>= 1) j ^= bit;
    j ^= bit;
    if (i < j) { const r = re[i], m = im[i]; re[i] = re[j]; im[i] = im[j]; re[j] = r; im[j] = m; }
  }
  for (let half = 1; half < WINDOW; half *= 2) {
    const step = WINDOW / (2 * half);
    for (let start = 0; start < WINDOW; start += 2 * half) for (let k = 0; k < half; k++) {
      const a = start + k, b = a + half, c = cosines[k * step], s = sines[k * step];
      const r = re[b] * c - im[b] * s, m = re[b] * s + im[b] * c;
      re[b] = re[a] - r; im[b] = im[a] - m; re[a] += r; im[a] += m;
    }
  }
}
/** The strongest tone between two frequencies, interpolated between bins. */
function peak(power, from, to) {
  const lo = Math.max(2, Math.ceil(from * WINDOW / RATE)), hi = Math.min(WINDOW / 2 - 2, Math.floor(to * WINDOW / RATE));
  let best = lo;
  for (let i = lo; i <= hi; i++) if (power[i] > power[best]) best = i;
  const [a, b, c] = [power[best - 1], power[best], power[best + 1]].map(v => Math.log(v + 1e-20)), curve = a - 2 * b + c;
  return {hz: (best + (curve ? (a - c) / (2 * curve) : 0)) * RATE / WINDOW, level: Math.sqrt(power[best]) * 4 / WINDOW};
}

/**
 * One reading per 1024 samples: `{pts, rms, song, source, key, track}`; the
 * last four are null when the window is silent or not a clean fixture tone.
 * `start` is the PTS of the first AAC frame; AAC must be contiguous.
 */
export async function readAudio(file, start) {
  const readings = [], samples = new Float64Array(WINDOW), re = new Float64Array(WINDOW), im = new Float64Array(WINDOW), power = new Float64Array(WINDOW / 2);
  let count = 0;
  await stream(FFMPEG, ['-hide_banner', '-loglevel', 'error', '-i', file, '-map', '0:a:0', '-ac', '1', '-ar', String(RATE), '-f', 'f32le', 'pipe:1'], HOP * 4, block => {
    samples.copyWithin(0, HOP);
    let hop = 0;
    for (let i = 0; i < HOP; i++) { const v = block.readFloatLE(i * 4); samples[WINDOW - HOP + i] = v; hop += v * v; }
    count += HOP;
    if (count < WINDOW) return;
    let energy = 0;
    for (let i = 0; i < WINDOW; i++) { re[i] = samples[i] * hann[i]; im[i] = 0; energy += samples[i] ** 2; }
    const reading = {pts: start + (count - WINDOW / 2) / RATE, rms: Math.sqrt(energy / WINDOW), last: Math.sqrt(hop / HOP), song: null, source: null, key: null, track: null};
    readings.push(reading);
    if (reading.rms < 1e-3) return;
    transform(re, im);
    for (let i = 0; i < WINDOW / 2; i++) power[i] = re[i] ** 2 + im[i] ** 2;
    const pilot = peak(power, 600, 1700), ramp = peak(power, pilot.hz * 2, pilot.hz * 13), name = peak(power, pilot.hz * 0.46, pilot.hz * 0.9);
    if (pilot.level < 1e-3 || ramp.level < pilot.level * 0.2 || name.level < pilot.level * 0.1) return;
    const halves = Math.round(24 * Math.log2(pilot.hz / PILOT)), exact = PILOT * 2 ** (halves / 24);
    const song = Math.round((name.hz / pilot.hz - 0.5) / 0.03);
    if (Math.abs(pilot.hz - exact) > 6 || !SONGS[song] || Math.abs(name.hz / pilot.hz - SONG_TONE(song)) > 0.008) return;
    const track = Math.abs(halves % 2);
    // The exact pilot keeps its measurement noise out of the source time.
    Object.assign(reading, {song, track, key: (halves - track) / 2, source: (ramp.hz / exact * PILOT - RAMP) / SLOPE});
  });
  return readings;
}

// ---- comparisons -----------------------------------------------------------

export const median = values => { const sorted = [...values].sort((a, b) => a - b); return sorted.length ? sorted[sorted.length >> 1] : null; };
export function spread(values) {
  const sorted = [...values].sort((a, b) => a - b), at = q => sorted.length ? +sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))].toFixed(3) : null;
  return {n: sorted.length, min: at(0), p5: at(0.05), p50: at(0.5), p95: at(0.95), max: at(1)};
}

/**
 * Consecutive pictures of one song whose source moves (`play`) or stands
 * still (`hold`), and cards. `offset` is source minus stream time.
 */
export function segments(pictures) {
  const runs = [];
  for (let i = 0; i < pictures.length; i++) {
    const p = pictures[i], next = pictures[i + 1], before = pictures[i - 1];
    // A picture repeats while held; a 24 fps song also repeats some at 30 fps.
    const moves = q => q && q.song === p.song && Math.abs(q.source - p.source) > 1e-6;
    let kind = 'card';
    if (p.song !== null) {
      let still = 1;
      for (let j = i + 1; j < i + 8 && pictures[j]?.song === p.song && !moves(pictures[j]); j++) still++;
      for (let j = i - 1; j > i - 8 && pictures[j]?.song === p.song && !moves(pictures[j]); j--) still++;
      kind = still >= 6 ? 'hold' : 'play';
    }
    const last = runs.at(-1), jump = kind === 'play' && last?.kind === 'play' && before && Math.abs(p.source - before.source - (p.pts - before.pts)) > 0.15;
    if (last && last.kind === kind && last.song === p.song && !jump) { last.end = next?.pts ?? p.pts; last.to = p.source; last.pictures.push(p); }
    else runs.push({kind, song: p.song, start: p.pts, end: next?.pts ?? p.pts, from: p.source, to: p.source, pictures: [p]});
  }
  for (const run of runs) run.offset = run.kind === 'play' ? median(run.pictures.map(p => p.source - p.pts)) : null;
  return runs;
}

/** Source frames shown twice or passed over within one moving run (a 60 fps song plays every second one at `most` 30). */
export function cadence(run, most = 30) {
  const rate = rational(SONGS[run.song].fps), step = Math.max(1, Math.round(rate / most)), frames = run.pictures.map(p => Math.round(p.source * rate));
  let repeated = 0, skipped = 0;
  for (let i = 1; i < frames.length; i++) if (frames[i] === frames[i - 1]) repeated++; else if (frames[i] - frames[i - 1] > step) skipped++;
  return {pictures: frames.length, repeated, skipped};
}
