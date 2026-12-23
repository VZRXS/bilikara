// Long composited casts (L2) on Linux against the simulated television. Not
// part of any CI selection: run it by hand before a release or after changing
// the show, the splice or the companion.
//
//   node tests/run_cast_l2_endurance.mjs --scenario continuous --minutes 30
//   node tests/run_cast_l2_endurance.mjs --scenario operations --rounds 20
//   node tests/run_cast_l2_endurance.mjs --scenario switching --rounds 10
//   node tests/run_cast_l2_endurance.mjs --scenario operations --picture transitions
//   node tests/run_cast_l2_endurance.mjs --scenario operations --picture passing --frames 60
//
// `--slow-disk 200-1600` makes every sync of a saved state take that long
// (milliseconds). `--output` keeps the captures, samples and report; `--analyze` reads one
// again. A simulated receiver and the software MPEG-2 encoder are no evidence
// for a television, a phone or a hardware encoder.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {createHash} from 'node:crypto';
import {existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {parseArgs} from 'node:util';
import {buildNativeHostTests} from './native_runtime_artifacts.mjs';
import {root} from './desktop_construction_support.mjs';
import {isolatedEnvironment} from './native_host_support.mjs';
import {SONGS, cadence, makeSongs, median, observeFile, readAudio, readPictures, segments, spread} from './cast_l2_media_observer.mjs';

const lines = file => readFileSync(file, 'utf8').split('\n').filter(Boolean).map(JSON.parse);
const json = file => JSON.parse(readFileSync(file, 'utf8'));
const round = (value, digits = 3) => value === null || value === undefined ? null : +value.toFixed(digits);

async function runScenario({scenario, minutes, rounds, slowDisk, picture, frames, output, songsDirectory}) {
  const companion = process.env.BILIKARA_TEST_LIBAV_COMPANION;
  assert.ok(companion && path.isAbsolute(companion) && existsSync(companion), 'BILIKARA_TEST_LIBAV_COMPANION: actual L2 companion is required');
  const songs = await makeSongs(songsDirectory), home = mkdtempSync(path.join(tmpdir(), 'bilikara-l2-endurance-'));
  try {
    const binary = await buildNativeHostTests(), environment = isolatedEnvironment(home), data = path.join(home, 'cast-data');
    mkdirSync(data);
    Object.assign(environment, {BILIKARA_TEST_LIBAV_COMPANION: companion, BILIKARA_LIBAV_COMPANION: companion, BILIKARA_TEST_CAST_HOME: data, BILIKARA_TEST_NODE: process.execPath,
      BILIKARA_CF_API_URL: '', BILIKARA_CATALOG_SHEETS_URL: '', BILIKARA_ENDURANCE_SCENARIO: scenario, BILIKARA_ENDURANCE_MINUTES: String(minutes), BILIKARA_ENDURANCE_ROUNDS: String(rounds), BILIKARA_ENDURANCE_SLOW_DISK: slowDisk, BILIKARA_ENDURANCE_PICTURE: picture, BILIKARA_ENDURANCE_FRAMES: frames,
      BILIKARA_ENDURANCE_OUTPUT: output, BILIKARA_ENDURANCE_SONGS: JSON.stringify(songs)});
    // Songs in their own pictures need H.264 between them, which Linux has only as a command.
    if (picture !== 'composited' || frames !== '30') {
      const command = process.env.PATH.split(path.delimiter).map(directory => path.join(directory, 'ffmpeg')).find(existsSync);
      Object.assign(environment, {BILIKARA_TEST_CAST_X264: '1', BILIKARA_TEST_FIXTURE_FFMPEG: process.env.BILIKARA_TEST_FIXTURE_FFMPEG || command});
    }
    writeFileSync(path.join(output, 'run.json'), JSON.stringify({scenario, picture, frames, minutes, rounds, slow_disk_ms: slowDisk || null, started: new Date().toISOString(), binary, companion_sha256: createHash('sha256').update(readFileSync(companion)).digest('hex')}, null, 1));
    const status = await new Promise((resolve, reject) => {
      const child = spawn(binary, ['--exact', 'native_host::node_receiver_tests::node_receiver_endurance_host', '--ignored', '--nocapture'], {cwd: root, env: environment, stdio: ['ignore', 'inherit', 'inherit']});
      child.on('error', reject); child.on('close', resolve);
    });
    if (!existsSync(path.join(output, 'result.json'))) throw new Error(`the Host or its driver stopped without a result (${status})`);
    return status;
  } finally { rmSync(home, {recursive: true, force: true}); }
}

// ---- reading one capture -----------------------------------------------------

async function readCapture(output, pull) {
  const file = path.join(output, `pull-${pull.n}.ts`), received = await observeFile(file);
  if (received.audio_frames < 20 || received.pictures < 5) return {received, pictures: [], audio: [], runs: []};
  const pictures = await readPictures(file), first = await firstAudio(file);
  return {received, pictures, audio: await readAudio(file, first), runs: segments(pictures)};
}
async function firstAudio(file) {
  const {TransportObserver} = await import('./cast_l2_media_observer.mjs'), {open} = await import('node:fs/promises');
  const observer = new TransportObserver(), handle = await open(file);
  try { for await (const chunk of handle.createReadStream({highWaterMark: 188 * 1024})) { observer.push(chunk); if (observer.audio.first !== null) break; } } finally { await handle.close(); }
  return observer.audio.first / 90000;
}
const within = (audio, from, to) => { // readings whose whole window lies inside
  const half = 2048 / 48000;
  let lo = 0, hi = audio.length;
  while (lo < hi) { const mid = lo + hi >> 1; if (audio[mid].pts - half < from) lo = mid + 1; else hi = mid; }
  const found = [];
  for (; lo < audio.length && audio[lo].pts + half <= to; lo++) found.push(audio[lo]);
  return found;
};
const audioOffset = readings => median(readings.filter(r => r.source !== null).map(r => r.source - r.pts));
/** Milliseconds the sound runs ahead of the picture between two stream times. */
function soundLead(capture, run, from = run.start, to = run.end) {
  const sound = audioOffset(within(capture.audio, from, to)), picture = median(run.pictures.filter(p => p.pts >= from && p.pts < to).map(p => p.source - p.pts));
  return sound === null || picture === null ? null : (sound - picture) * 1000;
}
const loudest = (audio, from, to) => within(audio, from, to).reduce((most, r) => Math.max(most, r.rms), 0);

/** Songs whose pictures do not advance evenly: every run has a frame or two at its cut, not dozens. */
function uneven(runs, most) {
  return runs.filter(run => run.kind === 'play').map(run => ({song: SONGS[run.song].name, at: round(run.start, 1), from: round(run.from, 3), ...cadence(run, most)}))
    .filter(run => run.repeated + run.skipped > 4 + run.pictures * 0.01);
}
/** Least squares slope per minute. */
function slope(points) {
  const n = points.length, mx = points.reduce((s, p) => s + p[0], 0) / n, my = points.reduce((s, p) => s + p[1], 0) / n;
  const top = points.reduce((s, p) => s + (p[0] - mx) * (p[1] - my), 0), bottom = points.reduce((s, p) => s + (p[0] - mx) ** 2, 0);
  return bottom ? top / bottom * 60 : 0;
}

// ---- conclusions -------------------------------------------------------------

/** A splice between two songs or around a pause: what the ear and eye get. */
function silences(capture) {
  return capture.runs.filter(run => run.kind !== 'play' && run.end - run.start > 0.5)
    .map(run => ({kind: run.kind, start: round(run.start, 2), seconds: round(run.end - run.start, 2), loudest: round(loudest(capture.audio, run.start + 0.05, run.end - 0.05), 5)}));
}
function resources(samples) {
  const steady = samples.filter(s => s.t > 120), minutes = [...new Set([1, 2, 5, 10, 15, 20, 25, 30].map(m => samples.find(s => s.t >= m * 60)).filter(Boolean))];
  const last = samples.at(-1), first = samples[0];
  return {samples: samples.length, seconds: round(last.t - first.t, 0), cpu_percent_of_one_core: round((last.cpu_s - first.cpu_s) / (last.t - first.t) * 100, 1),
    at_minutes: minutes.map(s => ({minute: round(s.t / 60, 1), rss_mb: round((s.rss_kb + s.swap_kb) / 1024, 1), anon_mb: round((s.anon_kb + s.swap_kb) / 1024, 1), threads: s.threads, files: s.files})),
    rss_mb: spread(steady.map(s => (s.rss_kb + s.swap_kb) / 1024)), anon_mb_per_minute: steady.length > 10 ? round(slope(steady.map(s => [s.t, (s.anon_kb + s.swap_kb) / 1024])), 3) : null,
    threads: spread(steady.map(s => s.threads)), files: spread(steady.map(s => s.files)),
    disk_mb: samples.filter(s => s.disk_bytes !== undefined).filter((_, i, all) => i % Math.max(1, Math.floor(all.length / 12)) === 0).map(s => ({minute: round(s.t / 60, 1), mb: round(s.disk_bytes / 1e6, 1), files: s.disk_files})),
    ahead_s: spread(samples.filter(s => s.ahead !== null && s.level === 'L2').map(s => s.ahead)), host_lead_ms: spread(samples.map(s => s.timing?.lead_ms).filter(Number.isFinite))};
}

/** The longest stream of the show itself: pure media can be larger in less time. */
function longestShow(output, result) {
  const shows = new Set(lines(path.join(output, 'events.jsonl')).filter(e => ['show', 'enter'].includes(e.kind)).map(e => e.pull));
  return result.pulls.filter(pull => shows.has(pull.n)).reduce((a, b) => b.received.bytes > a.received.bytes ? b : a);
}
async function continuousReport(output, result) {
  const most = Number(json(path.join(output, 'run.json')).frames ?? 30);
  const show = longestShow(output, result), capture = await readCapture(output, show);
  const plays = capture.runs.filter(run => run.kind === 'play' && run.end - run.start > 4);
  const measured = plays.map(run => {
    const part = Math.min(12, (run.end - run.start - 1) / 2), head = soundLead(capture, run, run.start + 1, run.start + 1 + part), tail = soundLead(capture, run, run.end - part, run.end - 0.1);
    return {song: SONGS[run.song].name, start: round(run.start, 1), seconds: round(run.end - run.start, 1), from: round(run.from, 2), to: round(run.to, 2), sound_lead_ms: round(soundLead(capture, run, run.start + 1), 1), first_ms: round(head, 1), last_ms: round(tail, 1)};
  });
  const leads = measured.filter(m => m.sound_lead_ms !== null).map(m => [m.start, m.sound_lead_ms]);
  const problems = uneven(capture.runs, most).map(run => ({what: 'uneven pictures', ...run}));
  // A television with a second of buffer is dry when less than nothing is ahead.
  if (show.least_ahead < 0) problems.push({what: 'the television ran dry', least_ahead_s: round(show.least_ahead), at: show.least_ahead_at, longest_wait_ms: round(show.longest_wait_ms, 0)});
  const steps = capture.pictures.slice(1).map((p, i) => (p.pts - capture.pictures[i].pts) * 1000);
  return {problems, stream: capture.received, wall_seconds: round((show.last_ms - show.first_ms) / 1000, 1), longest_wait_ms: round(show.longest_wait_ms, 0), least_ahead_s: round(show.least_ahead), least_ahead_at: show.least_ahead_at,
    picture_steps_ms: spread(steps), sound_lead_ms: spread(leads.map(l => l[1])), sound_lead_drift_ms_per_minute: round(slope(leads), 4), songs: measured,
    silences: {n: silences(capture).length, loudest: silences(capture).reduce((most, s) => Math.max(most, s.loudest), 0), list: silences(capture)}, resources: resources(lines(path.join(output, 'samples.jsonl'))), pipeline: json(path.join(output, 'pipeline.json'))};
}

/** When the sound stops and starts again around a silence, to a few samples: a partly filled 1024 sample block tells how much of it sounds. */
function soundEdges(audio, from, to, level) {
  const block = 1024 / 48000, end = r => r.pts + 2 * block, share = r => Math.min(1, (r.last / level) ** 2), near = audio.filter(r => end(r) > from - 0.5 && end(r) < to + 0.5);
  const middle = near.findIndex(r => end(r) - block > (from + to) / 2);
  let last = middle, first = middle;
  while (last > 0 && share(near[last]) < 0.01) last--;
  while (first < near.length - 1 && share(near[first]) < 0.01) first++;
  return {stops: end(near[last]) - block + share(near[last]) * block, starts: end(near[first]) - share(near[first]) * block, inside: near.slice(last + 1, first).reduce((most, r) => Math.max(most, r.last), 0)};
}
/** Source content across a pause. A negative gap was heard twice, a positive one was skipped. */
function resumption(capture, held) {
  const at = capture.runs.indexOf(held), before = capture.runs[at - 1], after = capture.runs[at + 1];
  if (before?.kind !== 'play' || after?.kind !== 'play' || before.song !== after.song) return null;
  const leaving = within(capture.audio, Math.max(before.start + 0.3, before.end - 1), before.end - 0.1), arriving = within(capture.audio, after.start + 0.4, Math.min(after.end, after.start + 1.6));
  const outgoing = audioOffset(leaving), incoming = audioOffset(arriving);
  if (outgoing === null || incoming === null) return null;
  const edges = soundEdges(capture.audio, held.start, held.end, median(arriving.map(r => r.rms)));
  return {seconds: round(held.end - held.start, 2), audio_gap_ms: round((edges.starts + incoming - edges.stops - outgoing) * 1000, 1), picture_gap_ms: round((after.from - before.to) * 1000, 1),
    sound_after_picture_stops_ms: round((edges.stops - held.start) * 1000, 0), sound_before_picture_moves_ms: round((held.end - edges.starts) * 1000, 0), loudest: round(edges.inside, 5)};
}

async function operationsReport(output, result) {
  const most = Number(json(path.join(output, 'run.json')).frames ?? 30);
  const events = lines(path.join(output, 'events.jsonl')), show = longestShow(output, result), capture = await readCapture(output, show);
  const {runs, audio} = capture, problems = [], rows = [], of = (kind, n) => events.find(e => e.kind === kind && e.round === n);
  const settings = (from, to, wanted, what) => { // the last edit is what the television hears
    const heard = within(audio, from, to).filter(r => r.source !== null);
    const wrong = heard.filter(r => r.key !== wanted.key || r.track !== (wanted.track === 'instrumental' ? 1 : 0));
    if (!heard.length || wrong.length > heard.length * 0.05) problems.push({what, wanted, heard: heard.length, wrong: wrong.length, sample: wrong[0] && {key: wrong[0].key, track: wrong[0].track}});
    return heard.length;
  };
  let at = 0;
  const following = test => { const found = runs.findIndex((run, i) => i >= at && test(run, i)); if (found < 0) return null; at = found; return runs[found]; };
  for (let n = 1; of('round', n); n++) {
    const row = {round: n}, held = following(run => run.kind === 'hold' && run.end - run.start > 0.5);
    if (!held) { problems.push({what: 'a pause is missing in the stream', round: n}); break; }
    Object.assign(row, resumption(capture, held));
    const resumed = of('resumed', n), sought = of('sought', n), next = of('next', n);
    // A delay edited during the pause moves the sound by exactly that much.
    const moved = of('paused', n).delay - (resumed ?? of('paused', n)).delay;
    if (Number.isFinite(row.audio_gap_ms)) Object.assign(row, {delay_moved_ms: moved, audio_gap_ms: round(row.audio_gap_ms - moved, 1)});
    const after = following((run, i) => i > runs.indexOf(held) && run.kind === 'play');
    if (after && resumed && after.end - after.start > 2) { settings(after.start + 1, Math.min(after.end, after.start + 2.8), resumed, `settings after pause ${n}`); row.delay_ms = resumed.delay; row.sound_lead_ms = round(soundLead(capture, after, after.start + 1, Math.min(after.end, after.start + 3)), 0); }
    if (sought) {
      const landed = following((run, i) => i > runs.indexOf(after) && run.kind === 'play' && Math.abs(run.from - sought.target) < 0.5);
      if (!landed) problems.push({what: 'a seek does not show its target', round: n, target: sought.target, near: runs.slice(at, at + 4).map(r => [r.kind, round(r.from, 2)])});
      else { row.seek_error_ms = round((landed.from - sought.target) * 1000, 0); if (landed.end - landed.start > 3) settings(landed.end - 1.5, landed.end - 0.1, sought, `settings after seek ${n}`); }
    }
    if (next) {
      const card = following(run => run.kind === 'card' && run.end - run.start > 1), song = following((run, i) => card && i > runs.indexOf(card) && run.kind === 'play'), wanted = next.item.replace(/^song-\d+-/, '');
      if (!card || !song || SONGS[song.song].name !== wanted || song.from > 0.2) problems.push({what: 'Next does not show the next song from its start', round: n, wanted, shown: song && SONGS[song.song].name, from: song?.from});
      else Object.assign(row, {card_s: round(card.end - card.start, 2), card_loudest: round(loudest(audio, card.start + 0.1, card.end - 0.05), 5), new_song_from: round(song.from, 3)});
    }
    rows.push(row);
  }
  for (const run of uneven(runs, most)) problems.push({what: 'uneven pictures', ...run});
  if (show.least_ahead < 0) problems.push({what: 'the television ran dry', least_ahead_s: round(show.least_ahead), longest_wait_ms: round(show.longest_wait_ms, 0)});
  const all = key => spread(rows.map(row => row[key]).filter(value => value !== null && value !== undefined));
  return {stream: capture.received, longest_wait_ms: round(show.longest_wait_ms, 0), least_ahead_s: round(show.least_ahead), rounds: rows.length, problems,
    audio_gap_ms: all('audio_gap_ms'), picture_gap_ms: all('picture_gap_ms'), sound_after_picture_stops_ms: all('sound_after_picture_stops_ms'), sound_before_picture_moves_ms: all('sound_before_picture_moves_ms'), hold_loudest: all('loudest'), card_loudest: all('card_loudest'),
    seek_error_ms: all('seek_error_ms'), card_s: all('card_s'), sound_lead_minus_delay: spread(rows.filter(r => Number.isFinite(r.sound_lead_ms)).map(r => r.sound_lead_ms + r.delay_ms)), counts: Object.fromEntries(['play', 'hold', 'card'].map(kind => [kind, runs.filter(run => run.kind === kind).length])), rows,
    resources: resources(lines(path.join(output, 'samples.jsonl'))), pipeline: json(path.join(output, 'pipeline.json'))};
}

async function switchingReport(output, result) {
  // Songs in their own pictures keep their own decoding order.
  const encodesAll = (json(path.join(output, 'run.json')).picture ?? 'composited') === 'composited';
  const most = Number(json(path.join(output, 'run.json')).frames ?? 30);
  const events = lines(path.join(output, 'events.jsonl')), problems = [], rows = [], captures = new Map();
  for (const pull of result.pulls) captures.set(pull.n, await readCapture(output, pull));
  const shown = n => { const run = captures.get(n)?.runs.find(run => run.kind !== 'card'); return run && {song: SONGS[run.song].name, from: run.from}; };
  for (const enter of events.filter(e => e.kind === 'enter')) {
    const leave = events.findLast(e => e.kind === 'leave' && e.what === enter.what && e.round === enter.round && e.t < enter.t), song = leave.item.replace(/^song-\d+-/, ''), first = shown(enter.pull);
    const pure = events.find(e => e.kind === 'pure' && e.t > leave.t && e.t < enter.t), row = {what: enter.what, round: enter.round, paused: enter.paused, before: round(leave.position, 2), host_after: round(enter.position, 2), shown_song: first?.song, shown_from: round(first?.from, 2), output: [leave.output, enter.output], left: round(enter.left, 2)};
    // The picture on the television at that moment: its clock started with the first byte.
    const old = captures.get(leave.pull), screen = old?.pictures.findLast(p => p.pts - old.pictures[0].pts <= leave.tv_seconds);
    if (screen?.source != null) row.behind_screen = round(leave.position - screen.source, 2);
    if (pure && !pure.paused) { const media = shown(pure.pull); Object.assign(row, {pure_from: round(media?.from, 2), pure_file: pure.file}); if (media && media.song !== song) problems.push({what: 'pure media shows another song', ...row}); }
    // A playing song moves on while another output plays it; it never goes back.
    const expected = enter.left ?? leave.position;
    if (!first || first.song !== song || first.from < expected - 1.5 || first.from > expected + 6) problems.push({what: 'the show does not continue at the old position', expected: round(expected, 2), ...row});
    rows.push(row);
  }
  const composited = new Set(events.filter(e => ['show', 'enter'].includes(e.kind)).map(e => e.pull));
  for (const pull of result.pulls) { // no picture or sound of anything but its own songs, in order
    const capture = captures.get(pull.n), numbers = [...new Set(capture.runs.filter(run => run.song !== null).map(run => run.song))];
    const strange = capture.audio.filter(r => r.song !== null && !numbers.includes(r.song)).length;
    if (strange > 3) problems.push({what: 'sound of a song without its picture', pull: pull.n, readings: strange, numbers});
    for (const run of composited.has(pull.n) ? uneven(capture.runs, most) : []) problems.push({what: 'uneven pictures', pull: pull.n, ...run});
    // Pure media keeps the song's own reordered pictures and grouped audio frames.
    if (composited.has(pull.n) && (capture.received.audio_gaps.length || (encodesAll && capture.received.pictures_backwards) || capture.received.pictures_ahead_of_audio)) problems.push({what: 'a stream has a gap', pull: pull.n, received: capture.received});
  }
  const by = what => { const mine = rows.filter(row => row.what === what); return {rounds: mine.length, playing_step_s: spread(mine.filter(r => !r.paused && r.shown_from !== null).map(r => r.shown_from - r.before)), position_minus_screen_s: spread(mine.filter(r => !r.paused && r.behind_screen !== undefined).map(r => r.behind_screen)), paused_step_s: spread(mine.filter(r => r.paused && r.shown_from !== null).map(r => r.shown_from - r.before))}; };
  return {problems, pulls: result.pulls.length, composited: composited.size, summary: Object.fromEntries([...new Set(rows.map(row => row.what))].map(what => [what, by(what)])), rows, resources: resources(lines(path.join(output, 'samples.jsonl'))), totals: json(path.join(output, 'pipeline.json'))};
}

async function analyze(output) {
  const result = json(path.join(output, 'result.json'));
  const report = await {continuous: continuousReport, operations: operationsReport, switching: switchingReport}[result.scenario](output, result);
  writeFileSync(path.join(output, 'report.json'), JSON.stringify({scenario: result.scenario, live_problems: result.problems, ...report}, null, 1));
  const {resources: used, rows, songs, silences: quiet, stream, pipeline, ...rest} = report;
  console.log(JSON.stringify({scenario: result.scenario, live_problems: result.problems.length, ...rest}, null, 1));
  console.log(`report: ${path.join(output, 'report.json')}`);
  return result.problems.length + (report.problems?.length ?? 0) === 0;
}

const {values} = parseArgs({options: {scenario: {type: 'string'}, minutes: {type: 'string', default: '30'}, rounds: {type: 'string'}, 'slow-disk': {type: 'string', default: ''}, picture: {type: 'string', default: 'composited'}, frames: {type: 'string', default: '30'}, output: {type: 'string'}, songs: {type: 'string'}, analyze: {type: 'string'}}});
if (values.analyze) process.exitCode = await analyze(path.resolve(values.analyze)) ? 0 : 1;
else {
  assert.ok(['continuous', 'operations', 'switching'].includes(values.scenario), '--scenario continuous | operations | switching');
  const output = path.resolve(values.output ?? mkdtempSync(path.join(tmpdir(), `bilikara-l2-${values.scenario}-`)));
  mkdirSync(output, {recursive: true});
  assert.ok(['composited', 'transitions', 'passing'].includes(values.picture), '--picture composited | transitions | passing');
  assert.ok(['30', '60'].includes(values.frames), '--frames 30 | 60');
  assert.match(values['slow-disk'], /^(\d+-\d+)?$/, '--slow-disk <shortest>-<longest> milliseconds');
  assert.ok(!existsSync(path.join(output, 'result.json')), `${output} already holds a run`);
  const status = await runScenario({scenario: values.scenario, minutes: Number(values.minutes), rounds: Number(values.rounds ?? (values.scenario === 'operations' ? 20 : 10)), slowDisk: values['slow-disk'], picture: values.picture, frames: values.frames, output, songsDirectory: path.resolve(values.songs ?? path.join(tmpdir(), 'bilikara-l2-songs'))});
  process.exitCode = await analyze(output) && status === 0 ? 0 : 1;
}
