import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readdirSync, readFileSync, rmSync } from 'node:fs';
import path from 'node:path';
import { generate, phoneVideo } from './local_video_cache_fixtures.mjs';
import playwright from 'playwright';
import { errors, generateTimed, installRecorder, networkSong, openPage, playbackHost, toneOf, waited } from './local_video_playback_support.mjs';

const skip = !process.env.BILIKARA_TEST_LIBAV_COMPANION && 'BILIKARA_TEST_LIBAV_COMPANION is not set';
// Playwright mutes a headless Chromium, so the recorder is the only listener.
const launch = (engine = 'chromium') => playwright[engine].launch({ headless: true,
  args: engine === 'chromium' ? ['--autoplay-policy=no-user-gesture-required'] : [] });
const median = values => values.toSorted((a, b) => a - b)[Math.floor(values.length / 2)];
const round = value => Math.round(value * 10) / 10;

// Every start leaves the two clocks of a song a little apart, and on a desktop the
// player lets anything below 140 ms stand, for the whole song. Songs from the
// network begin 40 to 125 ms apart as well, so no fixed limit fits. Single songs of
// one kind scatter by up to 20 ms (one standard deviation, 20 songs), medians of
// five by 9. The tolerance to which the player resumes, 45 ms, is thus three times
// what chance makes of the difference between two medians, and a local song that
// begins later than others by a tenth of a second is beyond it.
const [tolerance, corrected] = ['DriftTolerance', 'ModerateSyncThreshold'].map(name => 1000 *
  Number(readFileSync(new URL('../static/app.js', import.meta.url), 'utf8')
    .match(new RegExp(`const localPlayer${name}Seconds = ([\\d.]+);`))[1]));
const noWorse = (name, local, network) => assert.ok(median(local) <= median(network) + tolerance,
  `${name}: local ${local.map(round)} network ${network.map(round)}`);

const playing = (page, id, variant, from) => page.waitForFunction(({ id, variant, from }) => {
  const item = state.data?.current_item, { video, audio } = state.hostPlaybackSession || {};
  return item?.id === id && (!variant || item.selected_audio_variant_id === variant) && video && audio &&
    !video.paused && !audio.paused && !video.seeking && !audio.seeking &&
    audio.currentSrc.includes(item.audio_variants.find(v => v.id === item.selected_audio_variant_id).audio_url) &&
    video.currentTime > from && video.currentTime < from + 6 && audio.currentTime > from;
}, { id, variant, from }, { timeout: 20000, polling: 20 });

const now = page => page.evaluate(() => performance.now());
const recording = page => page.evaluate(() => window.playbackRecording);

// A correction may still run in the first moments after a start or a change.
async function phase(page, id, variant, from, settle, listen) {
  await playing(page, id, variant, from);
  await page.waitForTimeout(settle);
  const start = await now(page);
  await page.waitForTimeout(listen);
  const end = await now(page);
  await page.waitForTimeout(150);
  const heard = await recording(page), found = errors(heard, start, end);
  assert.ok(found.length >= 1, `${id} ${variant} after ${from}: no flash with a pulse ` + JSON.stringify({
    start, end, frames: heard.frames.length, last: heard.frames.at(-1), pulses: heard.pulses, sound: heard.sound, events: heard.events.slice(-30) }));
  return { late: median(found.map(pair => pair.late - pair.drift)), drift: median(found.map(pair => pair.drift)), tones: found.map(pair => pair.tone) };
}

const songs = [
  { name: 'control' },
  { name: 'sound-late.mp4', sound: .5 },
  { name: 'picture-late.mp4', picture: .25 },
  { name: 'both-late.mkv', sound: 1, picture: 1, codecs: ['aac', 'flac'] },
];

test('local songs with late sound, late picture or a late start keep picture and sound together', {
  timeout: 240000, skip,
}, async t => {
  const fixture = await playbackHost(t, (home, source) => Promise.all(songs.map(song => song.name === 'control'
    ? networkSong(home, 'control') : generateTimed(path.join(source, song.name), song))));
  const browser = await launch();
  try {
    const page = await openPage(browser, fixture.host), failures = [];
    page.on('pageerror', error => failures.push(error.message));
    await page.addInitScript(installRecorder);
    await page.goto(fixture.host.base);
    const report = {}, drifts = {};
    for (const { name, sound = 0, picture = 0, codecs = ['aac'] } of songs) {
      await page.evaluate(() => {
        for (const list of Object.values(window.playbackRecording)) list.length = 0;
      });
      const local = name !== 'control';
      const id = await (local ? fixture.addLocal(name) : fixture.addNetwork(name));
      const item = await fixture.ready(id);
      if (local) await fixture.next();
      const result = report[name] = {};
      const common = Math.min(sound, picture);
      const drift = drifts[name] = [], keep = (key, found) => { result[key] = found.late; drift.push(Math.abs(found.drift)); };
      keep('start', await phase(page, id, null, .3, 0, 5200));
      // The former song still plays on for a moment after its successor is chosen.
      const all = await recording(page);
      const [begun] = all.events.findLast(([, tag, type]) => tag === 'VIDEO' && type === 'loadedmetadata');
      const [frames, heard, events] = [all.frames, all.sound, all.events].map(list => list.filter(([time]) => time > begun));
      // Where the file begins on the clock of the page. The first picture may
      // stand there earlier, while the sound is still being loaded.
      const moving = frames.filter(([, media]) => media > .5 && media < 4);
      const zero = median(moving.map(([time, media]) => time - media * 1000));
      const [began] = heard.find(([time, on]) => on && time > zero - 500);
      result.firstSound = began - zero;
      result.secondPicture = frames.find(([, media]) => media > frames[0][1] + .001)[0] - zero;
      // The player may move the sound once in the first seconds of any song.
      result.silentMs = heard.reduce((sum, [time, on], index) => sum +
        (!on && time > began ? (heard[index + 1]?.[0] ?? time) - time : 0), 0);
      result.waited = waited(events);
      // The files themselves, without the clocks of a player: the silence before
      // the first sound, and each pulse against the time of its flash.
      const tracks = await page.evaluate(urls => Promise.all(urls.map(async url => {
        const buffer = await fetch(url).then(res => res.arrayBuffer())
          .then(data => new OfflineAudioContext(1, 1, 48000).decodeAudioData(data));
        const data = buffer.getChannelData(0), pulses = [];
        for (let at = 0, last = -1e9; at < data.length; ++at) if (Math.abs(data[at]) > .2) {
          if (at - last > 4800) pulses.push(at / 48);
          last = at;
        }
        return { silence: data.findIndex(value => Math.abs(value) > .004) / 48, pulses };
      })), item.audio_variants.map(variant => variant.audio_url));
      result.silence = tracks[0].silence;
      const flashes = frames.filter(([, , light], index) => index && light > 180 && frames[index - 1][2] <= 180);
      assert.ok(flashes.length >= 2, name);
      // A busy browser passes over the first picture of some flashes. The error
      // of a file is the same all through it, so the best match tells it.
      result.fileError = Math.max(...tracks.map(track => Math.min(...flashes.flatMap(([, media]) =>
        track.pulses.map(pulse => Math.abs(pulse - media * 1000))))));
      if (codecs.length > 1) {
        await page.locator('.audio-variant-button[data-variant-id="p2_track_2"]:visible').click();
        const changed = await phase(page, id, 'p2_track_2', 5, 1200, 4200);
        keep('otherTrack', changed);
        assert.ok(changed.tones.every(tone => Math.abs(tone - toneOf(2)) < 120), JSON.stringify(changed));
      }
      await page.evaluate(() => { state.hostPlaybackSession.video.currentTime = 13.4; });
      keep('seek', await phase(page, id, null, 13.4, 1000, 4200));
      await fixture.control('seek-absolute', 0);
      await fixture.control('play');
      keep('replay', await phase(page, id, null, 0, 300, 4500));
      result.playerDrift = Math.max(...drift);
      for (const key of Object.keys(result)) result[key] = round(result[key]);
      t.diagnostic(name + ' ' + JSON.stringify(result));
      assert.ok(result.waited < 50 && result.silentMs < 150, `${name} ${JSON.stringify(result)}`);
      assert.ok(Math.abs(result.silence - (sound - common) * 1000) < 25, `${name} silence ${result.silence}`);
    }
    const control = report.control;
    noWorse('drift', songs.slice(1).flatMap(({ name }) => drifts[name]), drifts.control);
    for (const { name, sound = 0, picture = 0 } of songs.slice(1)) {
      const result = report[name], common = Math.min(sound, picture);
      assert.ok(result.fileError < 12, `${name} ${result.fileError}`);
      for (const key of ['start', 'otherTrack', 'seek', 'replay']) {
        if (result[key] === undefined) continue;
        // One picture lasts 25 ms and the clocks of a page are no finer. A file
        // out of step shows in fileError; this finds a player that is.
        assert.ok(Math.abs(result[key] - (control[key] ?? control.start)) < 57, `${name} ${key} ${JSON.stringify(report)}`);
      }
      // A page may show the first pictures up to three frames early or late, in
      // the control as well. A picture that is really held is 250 ms late.
      assert.ok(Math.abs(result.secondPicture - control.secondPicture - (picture - common) * 1000) < 80,
        `${name} ${JSON.stringify(report)}`);
      assert.ok(Math.abs(result.firstSound - control.firstSound - (sound - common) * 1000) < 100, name);
    }
    assert.deepEqual(failures, []);
  } finally {
    await browser.close();
  }
});

test('ten songs, from the network and from local files in turn, follow each other without a pause', {
  timeout: 240000, skip,
}, async t => {
  const seconds = 7, order = [];
  const locals = [
    { codecs: ['aac'] }, { codecs: ['mp3'], sound: .5 }, { codecs: ['flac', 'aac'] },
    { codecs: ['aac'], channels: 6 }, { codecs: ['aac', 'aac', 'flac'], picture: .25 },
  ].map((song, index) => ({ ...song, seconds, name: `local-${index}.mkv` }));
  // A change of the channels lets the browser start about 50 ms later, whatever
  // the source, so each local song has a song from the network with its channels.
  const fixture = await playbackHost(t, (home, source) => Promise.all(locals.flatMap((song, index) => [
    networkSong(home, 'network-' + index, { seconds, channels: song.channels }), generateTimed(path.join(source, song.name), song),
  ])));
  await fixture.host.api('/api/player/advance-delay', { delay_seconds: 0 });
  // WebKit plays media only on Linux and macOS, so another engine is a choice
  // of the caller.
  const engine = process.env.BILIKARA_LOCAL_PLAYBACK_ENGINE;
  const browser = await launch(engine);
  try {
    const page = await openPage(browser, fixture.host), failures = [];
    page.on('pageerror', error => failures.push(error.message));
    await page.addInitScript(() => {
      const log = window.songLog = [];
      setInterval(() => {
        if (typeof state === 'undefined') return;
        const { video, audio } = state.hostPlaybackSession || {}, id = state.data?.current_item?.id;
        if (!video || !audio || !id || video.dataset.playerItemId !== id) return;
        let song = log.at(-1);
        if (song?.id !== id) log.push(song = { id, begun: performance.now(), length: 0, gap: 0, drift: 0, drifts: [], events: [] });
        const time = performance.now(), moving = !video.paused && !audio.paused;
        if (song.media !== video) {
          song.media = video;
          for (const media of [video, audio]) for (const type of ['waiting', 'playing']) media.addEventListener(type, () => {
            if (media.currentTime < media.duration - .3) song.events.push([performance.now(), media.tagName, type, media.currentTime]);
          });
        }
        if (moving && video.currentTime > .8 && video.currentTime < video.duration - .5) {
          if (song.last) song.gap = Math.max(song.gap, time - song.last[0] - (video.currentTime - song.last[1]) * 1000);
          song.last = [time, video.currentTime];
          song.drifts.push(Math.abs(video.currentTime - audio.currentTime) * 1000);
          song.drift = Math.max(song.drift, song.drifts.at(-1));
        }
        if (moving) song.heard = time;
        song.next = [state.data.playlist?.[0]?.id, state.data.playlist?.[0]?.cache_status];
        song.length = Math.max(song.length, video.currentTime);
      }, 50);
    });
    for (const [index, song] of locals.entries()) {
      order.push(await fixture.addNetwork('network-' + index), await fixture.addLocal(song.name));
    }
    await fixture.ready(order[0]);
    await page.goto(fixture.host.base);
    await page.waitForFunction(() => window.songLog.length > 0 && !state.data.current_item, null, { timeout: 170000 })
      .catch(async error => assert.fail(error.message + ' ' + await page.evaluate(() => JSON.stringify([window.songLog.map(song => [song.id, song.length]),
        state.hostPlaybackSession?.phase, [...document.querySelectorAll('video, audio')].map(media => [media.tagName, media.currentTime, media.duration, media.paused, media.ended, media.readyState, media.error?.code])]))));
    const log = await page.evaluate(() => window.songLog.map(({ media, last, ...song }) => song));
    assert.deepEqual(log.map(song => song.id), order);
    for (const [index, song] of log.entries()) {
      const pause = index ? song.begun - log[index - 1].heard : 0;
      t.diagnostic(JSON.stringify({ id: index % 2 ? 'local-' + (index >> 1) : song.id, length: round(song.length),
        gapMs: round(song.gap), driftMs: round(song.drift), usualDriftMs: round(median(song.drifts)), waitedMs: round(waited(song.events)), pauseMs: round(pause) }));
    }
    for (const song of log) {
      assert.ok(song.length > seconds - .3, JSON.stringify(song));
      assert.ok(waited(song.events) < 50, JSON.stringify(song));
      assert.ok(song.gap < 300, JSON.stringify(song));
    }
    const [network, local] = [0, 1].map(kind => log.filter((_, index) => index % 2 === kind));
    for (const song of log) assert.ok(median(song.drifts) < corrected, JSON.stringify(song.id));
    noWorse('peak drift', local.map(song => song.drift), network.map(song => song.drift));
    noWorse('usual drift', local.map(song => median(song.drifts)), network.map(song => median(song.drifts)));
    // A song is prepared while the one before it plays, not when its turn has come.
    for (const [index, { next }] of log.slice(0, -1).entries()) assert.deepEqual(next, [order[index + 1], 'ready']);
    assert.equal((await fixture.state()).playlist.length, 0);
    assert.deepEqual(failures, []);
  } finally {
    await browser.close();
  }
});

// Only the relay of the shell between the two windows is a fixture.
async function openAudience(browser, page, host) {
  const session = { generation: 7, mode: 'localDualScreen', phase: 'active', controllerReady: true, playbackAuthority: 'host', mediaRendererOwner: 'host' };
  const audience = await openPage(browser, host);
  await audience.addInitScript(session => {
    const listeners = new Map();
    window.relay = (name, payload) => (listeners.get(name) || []).forEach(callback => callback({ payload }));
    window.__TAURI__ = {
      core: { invoke: async name => {
        if (name === 'get_presentation_session') return session;
        if (name === 'request_presentation_output_state') window.audienceReady = true;
      } },
      event: { listen: async (name, callback) => {
        listeners.set(name, [...listeners.get(name) || [], callback]);
        return () => {};
      } },
    };
  }, session);
  await audience.goto(host.base + '/controller.html?presentationGeneration=7');
  await audience.waitForFunction(() => window.audienceReady);
  await page.exposeBinding('relayToAudience', async (_, command, args) => {
    if (command !== 'publish_presentation_output_state') return args.playbackState;
    await audience.evaluate(envelope => window.relay('bilikara-presentation-output-state', envelope), args.envelope);
  });
  await page.evaluate(session => {
    const invoke = tauriInvoke;
    tauriInvoke = capability => capability === 'presentation' ? window.relayToAudience : invoke(capability);
    applyPresentationSession({ ...state.presentationSession, ...session });
    applyPresentationCompositionDom(session.generation, 'stageOnly');
    publishPresentationOutputState(undefined, { force: true });
  }, session);
  return audience;
}

test('the audience window follows a local song in silence and says when it cannot be played', {
  timeout: 120000, skip,
}, async t => {
  const song = { name: 'both.mkv', picture: .25, codecs: ['aac', 'flac'], seconds: 20 };
  const fixture = await playbackHost(t, async (home, source) => {
    await generateTimed(path.join(source, song.name), song);
    generate(source, phoneVideo, 3);
  });
  const browser = await launch();
  try {
    const page = await openPage(browser, fixture.host), failures = [];
    page.on('pageerror', error => failures.push(error.message));
    const id = await fixture.addLocal(song.name);
    await fixture.ready(id);
    await page.goto(fixture.host.base);
    await playing(page, id, null, .3);
    const audience = await openAudience(browser, page, fixture.host);
    audience.on('pageerror', error => failures.push(error.message));
    const follows = async from => {
      await playing(page, id, null, from);
      await audience.waitForFunction(from => {
        const video = document.querySelector('video');
        return video && !video.paused && !video.seeking && video.videoWidth && video.currentTime > from;
      }, from);
      await page.waitForTimeout(1500);
      const [host, shown] = await Promise.all([page.evaluate(() => state.hostPlaybackSession.video.currentTime),
        audience.evaluate(() => {
          const media = [...document.querySelectorAll('video, audio')].filter(element => !element.paused);
          return { at: document.querySelector('video').currentTime, silent: media.every(element => element.muted || element.volume === 0) };
        })]);
      assert.ok(shown.silent, 'only the Host window sounds');
      assert.ok(Math.abs(host - shown.at) < .25, `${host} ${shown.at}`);
      t.diagnostic(`audience ${from} apart ${round((shown.at - host) * 1000)} ms`);
    };
    await follows(.3);
    await page.evaluate(id => apiPostExactStateCommand('/api/player/audio-variant', { item_id: id,
      variant_id: 'p2_track_2', expected_item_incarnation_id: state.data.current_item.item_incarnation_id }).then(() => render()), id);
    await playing(page, id, 'p2_track_2', 2);
    await follows(2);
    await page.evaluate(() => { state.hostPlaybackSession.video.currentTime = 12; });
    await follows(12);
    const refused = await fixture.addLocal(phoneVideo.name);
    await fixture.ready(refused);
    await fixture.next();
    await page.waitForFunction(id => state.hostPlaybackSession?.video?.dataset.playerItemId === id &&
      (state.hostPlaybackSession.localRejected || state.hostPlaybackSession.video.currentTime > .5), refused);
    if (await page.evaluate(() => Boolean(state.hostPlaybackSession.localRejected))) {
      await audience.waitForFunction(() => document.body.innerText.includes('这台设备放不了'));
    } else t.diagnostic('this browser decodes HEVC');
    // The Host prepares what follows although the current song does not play.
    const again = await fixture.addLocal(song.name), later = await fixture.addLocal(song.name);
    await fixture.ready(again);
    await fixture.ready(later);
    await fixture.next();
    await playing(page, again, null, .5);
    await audience.waitForFunction(() => document.querySelector('video')?.currentTime > .5 &&
      !document.body.innerText.includes('这台设备放不了'));
    assert.deepEqual(failures, []);
  } finally {
    await browser.close();
  }
});

test('a prepared song whose files are gone is a failed preparation, not a limit of this device', {
  timeout: 90000, skip,
}, async t => {
  const song = { name: 'gone.mkv', seconds: 12 };
  const fixture = await playbackHost(t, (home, source) => generateTimed(path.join(source, song.name), song));
  await fixture.host.api('/api/player/advance-delay', { delay_seconds: 0 });
  const browser = await launch();
  try {
    const page = await openPage(browser, fixture.host), failures = [];
    page.on('pageerror', error => failures.push(error.message));
    const first = await fixture.addLocal(song.name);
    await fixture.ready(first);
    await page.goto(fixture.host.base);
    await playing(page, first, null, .3);
    const id = await fixture.addLocal(song.name), item = await fixture.ready(id);
    const group = readdirSync(fixture.home, { recursive: true }).filter(name => path.basename(name) === item.artifact_set_id);
    assert.equal(group.length, 1);
    rmSync(path.join(fixture.home, group[0]), { recursive: true });
    await fixture.next();
    // The Host finds out when the song's turn comes and prepares it again.
    await playing(page, id, null, .3);
    const panel = page.locator('.local-playback-rejected');
    assert.equal(await panel.isVisible(), false);
    const last = await fixture.addLocal(song.name), { artifact_set_id } = await fixture.ready(last);
    // Files that go after that moment are missing for the page alone.
    await page.context().route(url => url.pathname.includes(artifact_set_id), route => route.fulfill({ status: 404 }));
    const requests = [];
    page.on('request', request => requests.push(new URL(request.url()).pathname));
    await fixture.next();
    await panel.waitFor({ state: 'visible' });
    assert.equal(await panel.locator('p').textContent(), '这首歌没有准备好。可以重新准备，或切到下一首。');
    assert.equal(await page.locator('.split-playback-start-button:visible').count(), 0);
    await page.waitForTimeout(1500);
    assert.deepEqual(requests.filter(route => /^\/api\/(?:cache|player\/next)/.test(route)), [], 'nothing goes on by itself');
    assert.equal((await fixture.state()).current_item.id, last);
    await panel.locator('button').first().click();
    await playing(page, last, null, .3);
    assert.equal(await panel.isVisible(), false);
    assert.deepEqual(failures, []);
  } finally {
    await browser.close();
  }
});

test('pitch, delay, tracks with a gap in their numbers and a second request after the end work on a local song', {
  timeout: 90000, skip,
}, async t => {
  // The middle track is refused by the split, so the numbers 1 and 3 remain.
  const song = { name: 'gap.mkv', codecs: ['aac', 'pcm_s16le', 'flac'], seconds: 16 };
  const fixture = await playbackHost(t, (home, source) => generateTimed(path.join(source, song.name), song));
  await fixture.host.api('/api/player/advance-delay', { delay_seconds: 0 });
  const browser = await launch();
  try {
    const page = await openPage(browser, fixture.host), failures = [];
    page.on('pageerror', error => failures.push(error.message));
    const id = await fixture.addLocal(song.name);
    const item = await fixture.ready(id);
    assert.deepEqual(item.audio_variants.map(variant => variant.id), ['p1_track_1', 'p3_track_3']);
    assert.ok(Math.abs(item.duration_ms - song.seconds * 1000) < 100, String(item.duration_ms));
    await page.goto(fixture.host.base);
    await playing(page, id, null, .3);
    await fixture.host.api('/api/player/key-shift', { key_shift: 2 });
    await page.waitForFunction(() => state.data.player_settings.key_shift === 2 && state.hostPlaybackSession.audio.bilikaraPitch);
    await page.locator('.audio-variant-button[data-variant-id="p3_track_3"]:visible').click();
    await playing(page, id, 'p3_track_3', 1);
    let base; // The changed pitch takes time that the player makes up for.
    for (const delay of [0, 300, -200]) {
      await page.evaluate(delay => performAvDelayAction({ type: 'set_effective', effective_delay_ms: delay }), delay);
      await page.waitForFunction(delay => currentAvOffsetMs() === delay, delay);
      await page.waitForTimeout(1200);
      const apart = [];
      for (let n = 0; n < 9; ++n) {
        apart.push(await page.evaluate(() => (state.hostPlaybackSession.video.currentTime - state.hostPlaybackSession.audio.currentTime) * 1000));
        await page.waitForTimeout(60);
      }
      base ??= median(apart);
      t.diagnostic(`delay ${delay} apart ${round(median(apart) - base)} ms`);
      assert.ok(Math.abs(median(apart) - base - delay) < 80, `${delay} ${apart}`);
    }
    // The end leads to an empty queue and an entry in the history.
    await page.evaluate(() => { state.hostPlaybackSession.video.currentTime = 14.5; });
    await page.waitForFunction(() => !state.data.current_item && state.data.history.length === 1);
    await fixture.addLocal(song.name);
    await page.waitForFunction(id => state.data.current_item && state.data.current_item.id !== id, id);
    await playing(page, (await fixture.state()).current_item.id, null, .3);
    assert.deepEqual(failures, []);
  } finally {
    await browser.close();
  }
});
