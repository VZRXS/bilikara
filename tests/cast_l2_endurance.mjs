// Drives one long composited cast (L2) against a real Rust Host over HTTP, as
// the Host page, a Remote and a television would, and records what happened.
// Started by the ignored Rust case `node_receiver_endurance_host`; the outer
// `run_cast_l2_endurance.mjs` decodes the captures and draws conclusions.
//
// A driver only fails at once when the run cannot continue. Everything else
// it finds is written down with its time, so one defect does not hide others.
import assert from 'node:assert/strict';
import {createWriteStream, readFileSync, readdirSync, statSync, writeFileSync} from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import {createInterface} from 'node:readline';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture, transfer} from './cast_receiver_support.mjs';
import {waitFor} from './native_host_support.mjs';
import {TransportObserver} from './cast_l2_media_observer.mjs';

const scenario = process.env.BILIKARA_ENDURANCE_SCENARIO, output = process.env.BILIKARA_ENDURANCE_OUTPUT;
const rounds = Number(process.env.BILIKARA_ENDURANCE_ROUNDS), minutes = Number(process.env.BILIKARA_ENDURANCE_MINUTES);
const songs = JSON.parse(process.env.BILIKARA_ENDURANCE_SONGS), hostPid = process.env.BILIKARA_TEST_HOST_PID;
const home = process.env.BILIKARA_TEST_CAST_HOME;
const began = performance.now(), clock = () => +((performance.now() - began) / 1000).toFixed(3);

const events = createWriteStream(path.join(output, 'events.jsonl')), samples = createWriteStream(path.join(output, 'samples.jsonl'));
const problems = [];
const note = (kind, data = {}) => { events.write(JSON.stringify({t: clock(), kind, ...data}) + '\n'); };
function check(ok, what, data = {}) {
  if (ok) return true;
  problems.push({t: clock(), what, ...data}); note('problem', {what, ...data});
  process.stderr.write(`[${clock()}] PROBLEM ${what} ${JSON.stringify(data)}\n`);
  return false;
}

// ---- the Rust side: requested songs and finished downloads ------------------

const answers = createInterface({input: process.stdin})[Symbol.asyncIterator]();
let asking = Promise.resolve();
const ask = request => (asking = asking.then(async () => {
  process.stdout.write(`@host ${JSON.stringify(request)}\n`);
  return JSON.parse((await answers.next()).value);
}));
let requested = 0;
const songOf = id => songs[id.replace(/^song-\d+-/, '')];
const tell = (id, ready) => ask({id, ready, title: `${id.replace(/^song-\d+-/, '')} 第${id.split('-')[1]}首`, song: {...songOf(id), bvid: `BV1xx411c${id.split('-')[1].padStart(3, '0')}`}});
async function request(name, {ready = true} = {}) {
  const id = `song-${++requested}-${name}`;
  await tell(id, ready); note('request', {id, ready});
  return id;
}
const finishDownload = async id => { await tell(id, true); note('ready', {id}); };
/** Keeps two songs waiting: the Host caches the current song and the next two. */
async function stock(names) {
  for (let s = await state(); s.playlist.length < 2; s = await state()) await request(names[requested % names.length]);
}

// ---- the television ---------------------------------------------------------

// Never reads ahead of the network, keeps its own play clock, and leaves a
// stream open until the Host ends it: a stream that outlives its output or
// writes into the next one is then visible.
const f = await fixture({vendor: true, pull: false, sink: 'http-get:*:video/MP2T:*'});
const tv = {state: 'STOPPED', held: 0, since: null, pull: null, pulls: []};
const played = () => tv.held + (tv.since === null ? 0 : (performance.now() - tv.since) / 1000);
Object.defineProperty(f, 'transport', {get() {
  if (tv.state === 'PLAYING' && tv.pull?.file && tv.pull.seconds && played() >= tv.pull.seconds) { tv.held = tv.pull.seconds; tv.since = null; tv.state = 'STOPPED'; }
  return tv.state;
}, set(value) {
  if (value === 'PLAYING') {
    if (tv.pull?.uri !== f.uri) { if (!tv.deaf) pull(f.uri); } else if (tv.since === null && tv.pull.first) tv.since = performance.now();
  } else { tv.held = value === 'STOPPED' ? 0 : played(); tv.since = null; }
  tv.state = value;
}});
Object.defineProperty(f, 'position', {get() { return Math.floor(played()); }, set(value) { tv.held = value; tv.since = tv.since === null ? null : performance.now(); }});
Object.defineProperty(f, 'duration', {get() { return tv.pull?.file ? Math.round(tv.pull.seconds) : 0; }, set() {}});
function pull(uri) {
  const entry = {n: tv.pulls.length, uri, set_at: clock(), first: null, last: null, ended: null, status: null, file: false, seconds: 0, longest_wait_ms: 0, least_ahead: null, observer: new TransportObserver()};
  tv.held = 0; tv.since = null; tv.pull = entry; tv.pulls.push(entry);
  const sink = createWriteStream(path.join(output, `pull-${entry.n}.ts`));
  note('pull', {n: entry.n});
  const get = http.request(uri, {agent: false}, response => {
    entry.status = response.statusCode;
    entry.file = response.headers['accept-ranges'] === 'bytes';
    if (entry.file) lastTime(uri, Number(response.headers['content-length'])).then(value => { entry.seconds = value; }, error => check(false, 'the end of a file is readable', {n: entry.n, error: error.message}));
    response.on('data', data => {
      const now = performance.now();
      if (entry.first === null) { entry.first = now; if (tv.pull === entry && tv.state === 'PLAYING') tv.since = now; }
      else entry.longest_wait_ms = Math.max(entry.longest_wait_ms, now - entry.last);
      entry.last = now; entry.observer.push(data);
      if (!sink.write(data)) { response.pause(); sink.once('drain', () => response.resume()); }
    });
    const end = why => { if (entry.ended === null) { entry.ended = clock(); entry.end = why; sink.end(); note('pull-end', {n: entry.n, why}); } };
    response.on('end', () => end('end')); response.on('error', error => end(error.code || error.message)); response.on('close', () => end('close'));
  });
  get.on('error', error => { if (entry.ended === null) { entry.ended = clock(); entry.end = error.code; note('pull-end', {n: entry.n, why: error.code}); } });
  get.end();
}
/** A television reads the end of a file first to learn its length. */
async function lastTime(uri, length) {
  const from = Math.max(0, Math.floor((length - 4_000_000) / 188) * 188);
  const [head, tail] = await Promise.all([[0, 376_000 - 1], [from, length - 1]].map(([a, b]) => transfer(uri, {headers: {Range: `bytes=${a}-${Math.min(b, length - 1)}`}})));
  const times = [head, tail].map(part => { const observer = new TransportObserver(); observer.push(part.bytes); return observer; });
  return (times[1].audio.last + 1920 - times[0].audio.first) / 90000;
}
/** Seconds of media received ahead of real time since the first byte. */
const ahead = entry => entry?.first ? entry.observer.seconds() - (performance.now() - entry.first) / 1000 : null;

// ---- the Host page ----------------------------------------------------------

const owner = {'X-Bilikara-Client': 'endurance-host-page'};
/** The Host's state. A loaded disk can hold it up; that is noted, not fatal. */
async function state() {
  for (let tries = 1; ; tries++) {
    const asked = performance.now();
    try { const s = await f.state(), ms = performance.now() - asked; if (ms > 2000) note('slow-answer', {ms: Math.round(ms)}); return s; }
    catch (error) { if (tries === 4 || !/deadline|ECONNRESET/.test(error.message)) throw error; note('slow-answer', {ms: Math.round(performance.now() - asked), error: error.message}); }
  }
}
const casting = s => s.cast.owns_playback && s.cast.phase === 'active' && !s.cast.busy;
/** Plays locally whenever the television does not: applies the Host's queued controls and reports a moving clock. */
const page = {program: null, sequence: 0, position: 0, playing: false, at: 0, acknowledged: 0, applied: [], stopped: false};
const pagePosition = () => page.position + (page.playing ? (performance.now() - page.at) / 1000 : 0);
async function runPage() {
  while (!page.stopped) {
    try {
      const s = await state(), item = s.current_item;
      if (!item || s.cast.owns_playback || item.cache_status !== 'ready') { page.program = null; await delay(200); continue; }
      const identity = {playback_generation: s.playback_generation, item_incarnation_id: item.item_incarnation_id, artifact_set_id: item.artifact_set_id};
      if (page.program !== s.playback_generation) {
        if (!(await f.client.api('/api/player/claim-program', identity, owner)).claimed) { await delay(100); continue; }
        Object.assign(page, {program: s.playback_generation, position: 0, playing: true, at: performance.now()});
      }
      const command = s.player_control_command;
      if (command?.seq > page.acknowledged) {
        const now = pagePosition();
        if (command.action === 'seek-absolute') { page.position = command.target_seconds; if (typeof command.play_intent === 'boolean') page.playing = command.play_intent; }
        else if (command.action === 'pause') { page.position = now; page.playing = false; }
        else if (command.action === 'play') { page.position = now; page.playing = true; }
        page.at = performance.now(); page.applied.push({t: clock(), action: command.action, target: command.target_seconds, play_intent: command.play_intent, generation: s.playback_generation});
        await report(s); await f.client.api('/api/player/control-ack', {seq: command.seq}, owner); page.acknowledged = command.seq;
        continue;
      }
      await report(s);
    } catch (error) {
      // The television takes over between two requests.
      if (!['network_output_active', 'stale_player', 'stale_status'].includes(error.data?.code)) check(false, 'local playback request', {error: error.message, code: error.data?.code});
    }
    await delay(150);
  }
}
const report = s => f.client.api('/api/player/status', {playback_generation: s.playback_generation, item_id: s.current_item.id, status_sequence: ++page.sequence,
  observed_phase: page.playing ? 'playing' : 'paused', is_paused: !page.playing, play_intent: page.playing, current_time: +pagePosition().toFixed(3), duration: songOf(s.current_item.id).seconds}, owner);

const refused = {};
/** A button press: like the pages, waits while the previous command is pending. */
async function control(action, extra = {}, client = f.remote) {
  const pressed = clock();
  for (let tries = 0; ; tries++) {
    const s = await state();
    try {
      await client.api('/api/player/control', {action, item_id: s.current_item.id, playback_generation: s.playback_generation, ...(action === 'next-track' ? {expected_queue_version: s.queue_version} : {}), ...extra});
      note('control', {action, ...extra, pressed, item: s.current_item.id, position: s.cast.position, stream: +(f && tv.pull ? tv.pull.observer.seconds() : 0).toFixed(2)});
      return s;
    } catch (error) {
      const code = error.data?.code; refused[code] = (refused[code] || 0) + 1;
      if (code !== 'cast_busy' || tries > 100) throw error;
      await delay(20);
    }
  }
}
const settled = async (what, test, timeout = 20000) => {
  try { return await waitFor(async () => { const s = await state(); return test(s) && s; }, what, timeout); }
  catch (error) { const s = await state(); check(false, what, {cast: {phase: s.cast.phase, busy: s.cast.busy, error: s.cast.error_code, position: s.cast.position, owns: s.cast.owns_playback}, status: s.media_output.status, level: s.media_output.pipeline_level, reason: s.media_output.composite_reason, item: s.current_item?.id}); return s; }
};
const sets = () => f.actions.filter(action => action === 'SetAVTransportURI').length;
// `passing`: composited where something is drawn over the song, for a receiver that follows such changes.
const KIND = process.env.BILIKARA_ENDURANCE_PICTURE || 'composited', SHOW = KIND === 'passing' ? 'composited' : KIND;
async function choosePicture(picture) {
  const s = await settled('ready for a picture change', s => !s.cast.busy);
  return f.client.api('/api/cast/command', {command: 'cast.set_device_picture', device_key: s.cast.selected, revision: s.revision, picture});
}
async function chooseMode(mode) {
  const s = await settled('ready for a delivery change', s => !s.cast.busy);
  return f.client.api('/api/cast/command', {command: 'cast.set_device_mode', device_key: s.cast.selected, revision: s.revision, mode});
}
const onShow = s => casting(s) && s.media_output.pipeline_level === 'L2' && ['streaming', 'paused'].includes(s.media_output.status);
let device;
async function startShow() {
  await f.connect();
  await settled('the pure connection', s => casting(s) && s.media_output.status === 'streaming', 30000);
  device = (await state()).cast.selected;
  await f.client.api('/api/player/advance-delay', {delay_seconds: 3});
  if (KIND === 'passing') await ask({follows: true});
  if (process.env.BILIKARA_ENDURANCE_FRAMES === '60') await f.client.api('/api/cast/command', {command: 'cast.set_device_frame_rate', device_key: device, revision: (await state()).revision, frame_rate: 60});
  await choosePicture(SHOW);
  const s = await settled('the composited show', onShow, 30000);
  assert.ok(onShow(s), 'the composited show started');
  note('show', {pull: tv.pull.n, encoder: s.media_output.composite_encoder});
}
/** A television that refuses Pause and once missed a new address: from then on
 *  every operation is drawn into one stream, whatever it is and however long it lasts. */
async function startOneAddress() {
  f.refusePause = true;
  await startShow();
  await delay(3000);
  tv.deaf = true;
  await control('seek-absolute', {target_seconds: 1});
  await settled('the address that nobody fetched', s => !s.cast.output_enabled && !s.cast.busy && s.cast.connected, 60000);
  tv.deaf = false;
  await f.client.api('/api/cast/output', {enabled: true});
  const s = await settled('the show after it', onShow, 30000);
  note('show', {pull: tv.pull.n, encoder: s.media_output.composite_encoder});
}
/** What the Host page shows on screen, so the overlay is used like in production. */
const overlay = (toast, feedback = []) => f.client.api('/api/cast/overlay', {toast: toast && {key: `${toast}-${clock()}`, label: '新点歌', title: toast, expires_at: Date.now() + 6000},
  feedback: feedback.map(([label, value]) => ({key: label, label, value: String(value), expires_at: Date.now() + 2000}))});

/** Quick edits from two devices without waiting for each other. */
async function edits(round, {tracks = true} = {}) {
  const s = await state(), item = s.current_item, keys = [3, -2, 1, -4, 2].map(k => k * (round % 2 ? 1 : -1)), last = [-3, -1, 0, 2, 4][round % 5], delayMs = [-200, 0, 150, 300, -100][round % 5];
  let track = item.selected_audio_variant_id;
  // Three controls moved at once; each sends its next value after the last answer.
  const drag = async (values, send) => { for (const value of values) { await send(value); await delay(30); } };
  const variants = !tracks ? [] : round % 2 ? ['instrumental', 'original', 'instrumental'] : ['original', 'instrumental', 'original'];
  track = variants.at(-1) ?? track;
  const started = performance.now(), results = await Promise.allSettled([
    drag([...keys, last], key => f.remote.api('/api/player/key-shift', {key_shift: key})),
    drag([delayMs + 100, delayMs - 50, delayMs], target => f.client.api('/api/player/av-delay-action', {type: 'set_effective', effective_delay_ms: target})),
    drag(variants, variant => f.remote.api('/api/player/audio-variant', {item_id: item.id, expected_item_incarnation_id: item.item_incarnation_id, variant_id: variant})),
    overlay(null, [['变调', last], ['音画延迟', delayMs]]),
  ]);
  for (const result of results) check(result.status === 'fulfilled', 'a quick edit is accepted', {error: result.reason?.message, data: result.reason?.data?.code});
  const after = await state();
  const now = {key: after.player_settings.key_shift, delay: after.player_settings.av_offset_ms, track: after.current_item.selected_audio_variant_id};
  check(now.key === last && now.delay === delayMs && now.track === track, 'the last quick edit wins', {now, expected: {key: last, delay: delayMs, track}});
  note('edits', {round, item: item.id, took_ms: Math.round(performance.now() - started), ...now});
  return now;
}

// ---- measurements -----------------------------------------------------------

function directoryBytes(directory) {
  let bytes = 0, files = 0;
  for (const entry of readdirSync(directory, {withFileTypes: true})) {
    const name = path.join(directory, entry.name);
    try { if (entry.isDirectory()) { const inner = directoryBytes(name); bytes += inner.bytes; files += inner.files; } else { bytes += statSync(name).size; files++; } } catch (error) { if (error.code !== 'ENOENT') throw error; }
  }
  return {bytes, files};
}
function hostProcess() {
  const status = readFileSync(`/proc/${hostPid}/status`, 'utf8'), value = name => Number(status.match(new RegExp(`^${name}:\\s+(\\d+)`, 'm'))[1]);
  const stat = readFileSync(`/proc/${hostPid}/stat`, 'utf8').split(') ')[1].split(' ');
  return {rss_kb: value('VmRSS'), anon_kb: value('RssAnon'), swap_kb: value('VmSwap'), threads: value('Threads'), files: readdirSync(`/proc/${hostPid}/fd`).length, cpu_s: (Number(stat[11]) + Number(stat[12])) / 100};
}
const castReport = async () => (await f.client.api('/api/cast/report')).diagnostics.cast;
let measuring = true;
async function measure() {
  for (let n = 0; measuring; n++) {
    const s = await state().catch(() => null);
    if (!s) { note('sample-missed'); await delay(5000); continue; }
    const sample = {t: clock(), ...hostProcess(), stream: tv.pull && +tv.pull.observer.seconds().toFixed(2), ahead: tv.pull && +(ahead(tv.pull) ?? 0).toFixed(3), item: s.current_item?.id ?? null,
      waiting: s.playlist.length, position: s.cast.position, status: s.media_output.status, level: s.media_output.pipeline_level, sets: sets()};
    if (n % 3 === 0) {
      const disk = directoryBytes(home); Object.assign(sample, {disk_bytes: disk.bytes, disk_files: disk.files});
      const report = await castReport().catch(() => null), pipeline = report?.output?.composite_pipeline;
      Object.assign(sample, {timing: report?.output?.composite_timing, counters: pipeline?.counters, failures: pipeline?.failures?.length});
    }
    samples.write(JSON.stringify(sample) + '\n');
    if (n % 12 === 0) process.stderr.write(`[${sample.t}] ${scenario} ${sample.item} ${sample.status} ahead ${sample.ahead}s rss ${Math.round(sample.rss_kb / 1024)} MB threads ${sample.threads} fd ${sample.files} problems ${problems.length}\n`);
    await delay(5000);
  }
}
/** The smallest reserve of received media after the first seconds of a stream. */
const watchReserve = setInterval(() => {
  const entry = tv.pull;
  if (!entry?.first || entry.ended !== null || entry.file || performance.now() - entry.first < 3000) return;
  const value = ahead(entry);
  if (entry.least_ahead === null || value < entry.least_ahead) { entry.least_ahead = value; entry.least_ahead_at = clock(); }
}, 100);
/** The pages keep an event stream open for the whole session. */
function listen(client) {
  const feed = {events: 0, closed: null};
  const get = http.get(new URL('/api/events', client.base), {agent: false, headers: {Cookie: [...client.cookies].map(([k, v]) => `${k}=${v}`).join('; ')}}, response => {
    response.on('data', data => { feed.events += data.toString('latin1').split('\n\n').length - 1; });
    response.on('close', () => { feed.closed = clock(); });
  });
  get.on('error', () => { feed.closed = clock(); });
  feed.stop = () => get.destroy();
  return feed;
}

// ---- T02 --------------------------------------------------------------------

async function continuous() {
  const order = ['hd30', 'film', 'hd60', 'square', 'hevc', 'short-audio'];
  for (const name of order.slice(0, 3)) await request(name);
  await startOneAddress();
  const uri = f.uri, first = sets(), show = tv.pull, until = performance.now() + minutes * 60_000;
  let next = 3, songsPlayed = 0, current = null, empties = 0, waited = 0, drained = null, refill = true, loud = true;
  const adjusted = new Set();
  const add = async options => { const id = await request(order[next++ % order.length], options); await overlay(id); return id; };
  let running = 0;
  while (performance.now() < until) {
    const s = await state();
    check(s.media_output.pipeline_level === 'L2' && s.cast.connected && f.uri === uri && sets() === first && show.ended === null, 'the cast stays on one address', {level: s.media_output.pipeline_level, reason: s.media_output.composite_reason, error: s.cast.error_code, sets: sets() - first, ended: show.end});
    if (show.ended !== null) return;
    if ((s.current_item?.id ?? null) !== current) {
      current = s.current_item?.id ?? null; running = performance.now();
      note('current', {id: current, waiting: s.playlist.length});
      if (current) songsPlayed++; else { empties++; refill = true; drained = performance.now(); }
      // Every seventh song is the last one: the queue runs out.
      if (songsPlayed && songsPlayed % 7 === 5) refill = false;
    }
    const left = (until - performance.now()) / 1000, seconds = (performance.now() - running) / 1000;
    if (!current && performance.now() - drained > 45_000) {
      // The first request after an empty queue still has to download.
      const id = await add({ready: false}); await delay(15_000); await finishDownload(id); waited++;
      await add(); await add();
      drained = Infinity;
    } else if (current && refill && s.playlist.length < 2 && left > 60) await add();
    // Ordinary use: one adjustment per song at different times.
    if (current && seconds > 25 && !adjusted.has(current)) {
      adjusted.add(current);
      const kind = songsPlayed % 5;
      if (kind === 1) { await control('pause'); await delay(12_000); await control('play'); }
      else if (kind === 2) { await f.remote.api('/api/player/key-shift', {key_shift: 2}); await overlay(null, [['变调', '+2']]); }
      else if (kind === 3) { const at = (await state()).cast.position; await control('seek-absolute', {target_seconds: Math.max(0, at - 15)}); }
      else if (kind === 4) { loud = !loud; await f.remote.api('/api/player/volume', {volume_percent: loud ? 100 : 80}); await overlay(null, [['音量', loud ? '100%' : '80%']]); }
    }
    await delay(500);
  }
  note('finished', {songs: songsPlayed, empties, waited});
  const report = await castReport();
  writeFileSync(path.join(output, 'pipeline.json'), JSON.stringify({timing: report.output.composite_timing, pipeline: report.output.composite_pipeline, songs: songsPlayed, empties, waited}, null, 1));
}

// ---- T03 --------------------------------------------------------------------

async function operations() {
  const names = ['hd30', 'film', 'square', 'hd60', 'short-audio'];
  await request(names[0]); await stock(names);
  await startOneAddress();
  const uri = f.uri, first = sets();
  await delay(3000);
  for (let round = 1; round <= rounds; round++) {
    note('round', {round});
    let settings = await edits(round);
    await delay(1500);
    // Pause: the state answers, the queue does not move.
    let before = await state();
    await control('pause');
    let s = await settled('paused', s => !s.cast.busy && s.player_status.is_paused && s.media_output.status === 'paused');
    check(s.current_item.id === before.current_item.id && s.playback_generation === before.playback_generation, 'a pause keeps the song', {round});
    note('paused', {round, position: s.cast.position, ...settings});
    if (round % 4 === 0) settings = await edits(round + 1);
    // The Host estimates the picture on the television; it stands still once the pause has arrived there.
    await delay(round % 5 === 0 ? 7500 : 1800);
    const held = await state();
    if (round % 5 === 0) { const later = (await delay(500), await state()); check(later.cast.position === held.cast.position, 'the paused position stands still', {round, held: held.cast.position, later: later.cast.position}); }
    await control('play');
    s = await settled('playing', s => !s.cast.busy && !s.player_status.is_paused && s.media_output.status === 'streaming');
    note('resumed', {round, position: s.cast.position, held: held.cast.position, ...settings});
    await delay(4000);
    // Seek, forwards and backwards, with an edit right behind it.
    const at = (await state()).cast.position, target = round % 2 ? Math.min(at + 20, 55) : Math.max(at - 6, 1) + 0.4;
    await control('seek-absolute', {target_seconds: target});
    if (round % 3 === 0) settings = await edits(round + 2, {tracks: false});
    s = await settled('the position follows a seek', s => !s.cast.busy && s.cast.position >= target - 0.5 && s.cast.position < target + 6);
    note('sought', {round, target, position: s.cast.position, ...settings});
    await delay(4500);
    // Next: exactly the waiting head, once.
    before = await state();
    await control('next-track');
    const pressed = performance.now();
    s = await settled('the waiting head is promoted', s => s.current_item?.id !== before.current_item.id);
    check(s.current_item.id === before.playlist[0].id && JSON.stringify(s.playlist.map(i => i.id)) === JSON.stringify(before.playlist.slice(1).map(i => i.id)), 'Next takes only the waiting head', {round, now: s.current_item.id, head: before.playlist[0].id});
    check(s.cast.position < 1, 'a new song does not show the old position', {round, position: s.cast.position, old: before.cast.position});
    const started = s.current_item.id;
    s = await settled('the next song plays', s => s.current_item.id === started && s.cast.position > 0.5 && s.cast.position < 5 && s.media_output.status === 'streaming');
    note('next', {round, item: started, shown_after: +((performance.now() - pressed) / 1000).toFixed(2)});
    await stock(names);
    check(f.uri === uri && sets() === first && tv.pull.ended === null, 'an operation keeps the address', {round, sets: sets() - first, ended: tv.pull.end});
  }
  await delay(5000);
  const report = await castReport();
  writeFileSync(path.join(output, 'pipeline.json'), JSON.stringify({timing: report.output.composite_timing, pipeline: report.output.composite_pipeline, sets: sets() - first, refused, actions: count(f.actions)}, null, 1));
}
const count = values => values.reduce((all, value) => ({...all, [value]: (all[value] || 0) + 1}), {});

// ---- T04 --------------------------------------------------------------------

/** Changes the output with `leave`, checks the way back with `enter`. */
async function around(kind, round, paused, leave, enter) {
  let s = await state();
  if (paused !== s.cast.is_paused) { await control(paused ? 'pause' : 'play'); s = await settled(paused ? 'paused' : 'playing', s => !s.cast.busy && s.cast.is_paused === paused && casting(s)); }
  if (paused) await delay(4500); // the picture on the screen has stopped too
  s = await state();
  const old = tv.pull, from = {uri: old.uri, paused, position: s.cast.position, item: s.current_item.id, generation: s.playback_generation, output: s.cast.generation, preferences: s.cast.devices[device]};
  note('leave', {round, what: kind, pull: old.n, tv_seconds: +played().toFixed(3), ...from, uri: undefined});
  const left = await leave(from), middle = tv.pull === old ? null : tv.pull;
  const gone = await waitFor(() => old.ended !== null, 'the old stream ends', 5000).catch(() => false);
  check(gone, 'the Host ends the old stream', {what: kind, round, pull: old.n});
  const bytes = old.observer.bytes;
  await delay(1500);
  await enter(from);
  s = await settled('back on the composited show', s => onShow(s) && tv.pull !== old && tv.pull !== middle && tv.pull.first !== null, 30000);
  note('enter', {round, what: kind, paused, pull: tv.pull.n, position: s.cast.position, output: s.cast.generation, left});
  check(s.current_item.id === from.item && s.playback_generation === from.generation, 'the song is kept', {what: kind, round, now: s.current_item.id});
  check(s.cast.is_paused === paused, 'paused or playing is kept', {what: kind, round, paused, now: s.cast.is_paused});
  check(s.cast.generation > from.output, 'a new output has a new generation', {what: kind, round, before: from.output, now: s.cast.generation});
  check(JSON.stringify(s.cast.devices[device]) === JSON.stringify({...from.preferences, last_used: s.cast.devices[device]?.last_used}), 'the device preferences are kept', {what: kind, round, before: from.preferences, now: s.cast.devices[device]});
  check(old.observer.bytes === bytes, 'the old stream stays silent', {what: kind, round, extra: old.observer.bytes - bytes});
  const answer = await transfer(old.uri, {maxBytes: 1024 * 1024}).then(r => r.status, error => error.message);
  check(answer !== 200 && answer !== 206, 'the old address is retired', {what: kind, round, answer});
  await delay(paused ? 2500 : 5000);
  if (!paused) { const now = await state(); check(now.cast.position >= from.position - 1, 'playback moves on from the old position', {what: kind, round, before: from.position, now: now.cast.position}); }
}
async function switching() {
  const names = ['hd30', 'film', 'square'];
  await request(names[0]); await stock(names);
  void runPage();
  await settled('the page plays locally', s => s.player_status?.current_time > 0);
  await startShow();
  await delay(6000);
  let connections = f.registrations;
  const refresh = async () => { // keep every round inside one song
    const s = await state();
    if (s.cast.position < 55) return;
    if (s.cast.is_paused) { await control('play'); await settled('playing', s => !s.cast.busy && !s.cast.is_paused); }
    await control('next-track');
    await settled('the next song plays', s => s.cast.position > 2 && s.cast.position < 8 && casting(s)); await stock(names); await delay(3000);
  };
  const pure = async (from, level) => {
    const {paused, uri} = from;
    await choosePicture('pure');
    if (paused) { // Nothing is published for a paused picture before Play.
      const s = await settled('a paused switch to pure media', s => !s.cast.busy && s.cast.is_paused && s.media_output.pipeline_level !== 'L2' && s.media_output.picture === 'pure');
      await delay(3000);
      const later = await state();
      check(f.uri === uri && later.cast.is_paused && later.cast.position === from.position, 'a paused switch stays paused at its position', {position: later.cast.position, before: from.position, published: f.uri !== uri});
      note('pure', {paused, position: s.cast.position, wanted: level});
      return later.cast.position;
    }
    const s = await settled('pure media', s => casting(s) && s.media_output.pipeline_level !== 'L2' && s.media_output.picture === 'pure' && s.media_output.status === 'streaming' && f.uri !== uri, 40000);
    note('pure', {pull: tv.pull.n, file: tv.pull.file, level: s.media_output.pipeline_level, mode: s.cast.effective_mode, position: s.cast.position, wanted: level});
    check(s.cast.effective_mode === level, 'pure media keeps its delivery preference', {mode: s.cast.effective_mode, wanted: level});
    await delay(3500);
    return (await state()).cast.position;
  };
  for (const mode of ['file', 'live']) {
    await chooseMode(mode);
    for (let round = 1; round <= rounds; round++) {
      await refresh();
      await around(`picture-${mode}`, round, round % 2 === 0, from => pure(from, mode), () => choosePicture(SHOW));
    }
  }
  check(f.registrations === connections, 'a picture change keeps the registration', {registrations: f.registrations - connections});
  const local = async (what, from) => {
    const s = await settled(`local playback after ${what}`, s => !s.cast.owns_playback && !s.cast.busy && page.program === s.playback_generation && s.player_status?.current_time > 0 && Math.abs(s.player_status.current_time - pagePosition()) < 1.5, 10000);
    const resumed = page.applied.filter(c => c.action === 'seek-absolute').at(-1);
    check(resumed && Math.abs(resumed.target - from.position) < 1.5, 'local playback continues where the television was', {what, target: resumed?.target, position: from.position});
    note('local', {what, target: resumed?.target, reported: s.player_status.current_time, paused: s.player_status.is_paused});
    return resumed?.target;
  };
  for (let round = 1; round <= rounds; round++) {
    await refresh();
    const releases = f.releases; connections = f.registrations;
    await around('connection', round, round % 2 === 0, async from => { await f.client.api('/api/cast/disconnect', {}); return local('a disconnect', from); }, async () => f.connect());
    check(f.releases === releases + 1 && f.registrations === connections + 1, 'each connection registers and releases once', {round, releases: f.releases - releases, registrations: f.registrations - connections});
  }
  connections = f.registrations;
  for (let round = 1; round <= rounds; round++) {
    await refresh();
    await around('output', round, round % 2 === 0, async from => { await f.client.api('/api/cast/output', {enabled: false}); return local('output off', from); }, async () => { await settled('ready for output', s => !s.cast.busy && s.cast.phase === 'active'); await f.client.api('/api/cast/output', {enabled: true}); });
  }
  check(f.registrations === connections, 'an output switch keeps the registration', {registrations: f.registrations - connections});
  // The song has changed but the television still shows the card: leaving now
  // must start the new song, not continue at the old song's position.
  for (const what of ['output', 'picture', 'connection']) {
    let s = await state();
    if (s.cast.is_paused) await control('play');
    s = await settled('some seconds of the old song', s => casting(s) && !s.cast.is_paused && s.cast.position > 6);
    const old = s.cast.position; await control('next-track');
    s = await settled('the next song is current', next => next.current_item?.id !== s.current_item.id && !next.cast.busy);
    await delay(1000); s = await state();
    note('card', {what, old, position: s.cast.position, item: s.current_item.id});
    page.applied.length = 0;
    if (what === 'output') await f.client.api('/api/cast/output', {enabled: false}); else if (what === 'connection') await f.client.api('/api/cast/disconnect', {}); else await choosePicture('pure');
    if (what === 'picture') {
      s = await settled('pure media of the new song', s => casting(s) && s.media_output.pipeline_level !== 'L2' && s.media_output.status === 'streaming', 40000);
      check(s.cast.position < 5, 'pure media starts the new song', {position: s.cast.position, old}); note('card-left', {what, pull: tv.pull.n, position: s.cast.position});
      await choosePicture(SHOW);
    } else {
      await waitFor(() => page.applied.some(c => c.action === 'seek-absolute'), 'a local position', 5000).catch(() => {});
      const target = page.applied.find(c => c.action === 'seek-absolute')?.target;
      check(target !== undefined && target < 5, 'local playback starts the new song', {what, target, old}); note('card-left', {what, target});
      await delay(1000);
      if (what === 'output') { await settled('ready for output', s => !s.cast.busy && s.cast.phase === 'active'); await f.client.api('/api/cast/output', {enabled: true}); } else await f.connect();
    }
    await settled('back on the composited show', onShow, 30000); await stock(names); await delay(2000);
  }
  writeFileSync(path.join(output, 'pipeline.json'), JSON.stringify({refused, registrations: f.registrations, releases: f.releases, sets: sets(), actions: count(f.actions)}, null, 1));
}

// ---- run --------------------------------------------------------------------

const feeds = [listen(f.client), listen(f.remote)];
const measured = measure();
let failure = null;
try { await {continuous, operations, switching}[scenario](); }
catch (error) { failure = error; check(false, 'the run could not continue', {error: error.message, stack: error.stack?.split('\n').slice(1, 4).join(' | ')}); }
page.stopped = true; measuring = false; clearInterval(watchReserve);
try {
  await measured;
  for (const [i, feed] of feeds.entries()) { check(feed.closed === null, 'an event stream stays open', {feed: i, closed: feed.closed}); feed.stop(); }
  await f.close();
  check(f.releases === f.registrations, 'every registration is released', {registrations: f.registrations, releases: f.releases});
  await waitFor(() => tv.pulls.every(entry => entry.ended !== null), 'every stream ends after a disconnect', 8000).catch(() => check(false, 'every stream ends after a disconnect'));
} catch (error) { check(false, 'the connection closes', {error: error.message}); }
writeFileSync(path.join(output, 'result.json'), JSON.stringify({scenario, seconds: clock(), problems, refused, feeds: feeds.map(({events, closed}) => ({events, closed})),
  pulls: tv.pulls.map(({observer, first, last, ...entry}) => ({...entry, uri: undefined, first_ms: first && Math.round(first - began), last_ms: last && Math.round(last - began), received: observer.report()}))}, null, 1));
await Promise.all([events, samples].map(stream => new Promise(resolve => stream.end(resolve))));
process.stdout.write(`endurance ${scenario}: ${problems.length} problems\n`);
process.exit(failure ? 1 : 0);
