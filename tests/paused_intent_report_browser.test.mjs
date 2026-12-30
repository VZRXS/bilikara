// A paused Host must tell Rust that it no longer intends to play, even when a
// status observation with the old play intent already went out in the same
// second. Rust restores a failed Pure K handback from that intent: a home
// Dolphinstar room takes playback over before it registers, so a registration
// failure hands back to the local player with whatever intent Rust last saw.
// On device (9000042) a paused Host started playing aloud after such a failure.
//
// The Host, its status de-duplication, the cast worker and the handback are
// real; the receiver is a local HTTP fixture that refuses registration.
import assert from 'node:assert/strict';
import test, {after, before} from 'node:test';
import {chromium} from 'playwright';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {waitFor} from './native_host_support.mjs';
import {mediaFixtures, receiver, skip, startHost} from './cast_real_host_support.mjs';

let alpha, media;
before(async () => {
  if (skip) return;
  alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  media = await mediaFixtures();
}, {timeout: 300000});
after(() => media?.remove());

// A desktop Host page whose split Web player is playing the current song.
async function playingHost(t, host) {
  const browser = await chromium.launch({headless: true, args: ['--autoplay-policy=no-user-gesture-required']});
  t.after(() => browser.close());
  const context = await browser.newContext({reducedMotion: 'reduce', viewport: {width: 1280, height: 800}});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (['/', '/index.html'].includes(url.pathname)) {
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  const reports = [];
  page.on('request', request => {
    if (request.method() === 'POST' && new URL(request.url()).pathname === '/api/player/status') reports.push(request.postDataJSON());
  });
  await page.goto(host.base);
  await page.waitForFunction(() => typeof state !== 'undefined' && state.hostPlaybackSession?.readyCommitted, null, {timeout: 30000});
  if (await page.evaluate(() => state.hostPlaybackSession.video.paused)) {
    const s = await host.api('/api/state');
    await host.api('/api/player/control', {action: 'play', item_id: s.current_item.id, playback_generation: s.playback_generation});
  }
  await page.waitForFunction(() => state.hostPlaybackSession?.phase === 'playing' && !state.hostPlaybackSession.video.paused, null, {timeout: 30000});
  await waitFor(async () => (await host.api('/api/state')).player_status?.anchor?.play_intent === true, 'Rust sees the local play intent', 15000);
  return {page, reports};
}

// The race seen on device: a status sample observes the paused element before
// its pause callback has cleared the play intent (paused/play_intent=true),
// and the callback then commits the explicit pause in the same second.
// The sample runs once the media elements and the audio clock have stopped but
// before the element's pause event has been dispatched; the session is idle
// so the sample is sent rather than coalesced behind an earlier request.
// The idle check and the sample share one page task: a periodic report that
// starts between two calls would queue the sample, and the pause replaces it.
// The periodic check of the pair starts anew in the same task. Between the sample
// and the pause event it would take both stopped elements for a stall and play on.
async function earlyPausedSample(page) {
  await page.waitForFunction(() => {
    const session = state.hostPlaybackSession, {video, audio} = session;
    // A slow machine lets the picture wait for the sound. Pausing it then changes nothing.
    if (session.playerStatusInFlight || video.paused || session.phase !== 'playing') return false;
    clearInterval(session.syncTimer);
    session.syncTimer = null;
    session.startSyncTimer();
    video.pause();
    audio.pause();
    audio.bilikaraAudioClock?.stop();
    reportPlayerStatus(video.dataset.playerItemId, video, session);
    return true;
  });
}

async function pauseBehindAnEarlySample(page) {
  await earlyPausedSample(page);
  await page.waitForFunction(() => state.hostPlaybackSession.logicalPlayIntent === false && state.hostPlaybackSession.phase === 'paused');
}

const lastIndex = (reports, predicate) => reports.reduce((found, report, index) => predicate(report, index) ? index : found, -1);

async function assertPausedIntentReported(host, page, reports, mark) {
  const early = lastIndex(reports, (r, i) => i >= mark && r.is_paused === true && r.play_intent === true);
  const summary = reports.slice(mark).map(r => [r.status_sequence, r.observed_phase, r.is_paused, r.play_intent, Math.round(r.current_time)].join('/'));
  assert.ok(early >= 0, `the early sample reported paused with the old play intent: ${summary.join(' ')}`);
  await waitFor(async () => lastIndex(reports, r => r.is_paused === true && r.play_intent === false) > early,
    'the explicit pause is reported after the early sample', 10000);
  const pause = reports[lastIndex(reports, r => r.is_paused === true && r.play_intent === false)];
  assert.ok(pause.status_sequence > reports[early].status_sequence, 'the pause carries a newer status sequence');
  assert.equal(Math.round(pause.current_time), Math.round(reports[early].current_time), 'both observations fall in the same second');
  await waitFor(async () => {
    const status = (await host.api('/api/state')).player_status;
    return status.is_paused === true && status.anchor?.play_intent === false && status;
  }, 'Rust records the paused Host without a play intent', 10000);
  // An unchanged observation stays de-duplicated.
  const settled = reports.length;
  await page.evaluate(() => { const s = state.hostPlaybackSession; reportPlayerStatus(s.video.dataset.playerItemId, s.video, s); });
  await page.waitForTimeout(500);
  assert.equal(reports.length, settled, 'repeating the same paused observation sends nothing');
}

test('an explicit pause after a same-second paused/play-intent sample still reports play_intent=false', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const {page, reports} = await playingHost(t, host);
  const mark = reports.length;
  await pauseBehindAnEarlySample(page);
  await assertPausedIntentReported(host, page, reports, mark);
});

test('the explicit pause is still reported when the early sample is in flight', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const {page, reports} = await playingHost(t, host);
  let held = null;
  await page.route('**/api/player/status', async route => {
    const body = route.request().postDataJSON();
    if (!held && body.is_paused === true && body.play_intent === true) { held = route; return; }
    return route.continue();
  });
  const mark = reports.length;
  await pauseBehindAnEarlySample(page);
  await waitFor(async () => held, 'the early paused/play-intent sample is in flight', 10000);
  await page.waitForTimeout(300);
  assert.equal(lastIndex(reports, (r, i) => i > mark && r.play_intent === false), -1, 'nothing overtakes the request in flight');
  await held.continue();
  await page.unroute('**/api/player/status');
  await assertPausedIntentReported(host, page, reports, mark);
});


// A control that pauses directly (button, media key, controller) commits the
// pause through the split-player intent without a media pause event of its
// own: the report must already be queued when that call returns.
test('a direct button pause reports play_intent=false before it returns', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const {page, reports} = await playingHost(t, host);
  await page.waitForFunction(() => !state.hostPlaybackSession.playerStatusInFlight);
  const mark = reports.length;
  const result = await page.evaluate(() => {
    const session = state.hostPlaybackSession, before = session.statusSequence;
    const accepted = setSplitPlaybackIntent(session.video, session.audio, false, {source: 'test-button-pause'});
    return {accepted, before, after: session.statusSequence, intent: session.logicalPlayIntent};
  });
  assert.equal(result.accepted, true);
  assert.equal(result.intent, false);
  assert.ok(result.after > result.before, `the pause is reported synchronously (${result.before} -> ${result.after})`);
  await waitFor(async () => lastIndex(reports, (r, i) => i >= mark && r.is_paused === true && r.play_intent === false
    && r.status_sequence === result.after) >= 0, 'the queued report carries the pause', 10000);
  await waitFor(async () => (await host.api('/api/state')).player_status?.anchor?.play_intent === false,
    'Rust records the paused Host without a play intent', 10000);
});

// A home Dolphinstar QR pointing at the fixture, whose registration is refused.
function homeRoom(tv) {
  const room = new URL('http://conn.dolphinstar.cn/Remote');
  room.searchParams.set('url', tv.base); room.searchParams.set('token', '1234abcd-5678'); room.searchParams.set('name', 'Home fixture');
  return room.href;
}

async function prepareFailingHomeRoom(host, tv) {
  tv.refuse = true;
  await host.api('/api/purek/prepare', {url: homeRoom(tv)});
  await waitFor(async () => (await host.api('/api/state')).cast_connection?.room_name, 'the home room is prepared', 10000);
}

// The refused registration hands playback back to the local player; this
// check's own error and the handback's resume intent are reported to the page.
async function handedBack(host, page, paused) {
  const s = await waitFor(async () => {
    const s = await host.api('/api/state');
    return s.cast_connection?.error_code && s.cast_connection.phase === 'idle' && s.media_output?.target === 'local' && s;
  }, 'the home room registration fails and hands back', 30000);
  assert.equal(s.cast_connection.error_code, 'cast_network', 'the failure is this registration');
  await page.waitForFunction(() => state.data?.cast?.resume, null, {timeout: 10000});
  assert.equal(await page.evaluate(() => state.data.cast.resume.is_paused), paused, 'the handback resumes with the local intent');
}

async function checkFailingHomeRoom(host, page, tv, paused) {
  await prepareFailingHomeRoom(host, tv);
  const accepted = await host.api('/api/cast/connect', {});
  assert.ok(Number.isSafeInteger(accepted?.operation_id) && accepted.superseded !== true, 'the connection check is accepted');
  await handedBack(host, page, paused);
}

// Local media state sampled for a while after the handback.
async function localAfterHandback(page, host, ms = 4000) {
  const samples = [];
  const end = Date.now() + ms;
  while (Date.now() < end) {
    samples.push(await page.evaluate(() => {
      const s = state.hostPlaybackSession;
      return {videoPaused: s.video.paused, audioPaused: s.audio.paused, intent: s.logicalPlayIntent, shouldPlay: state.localShouldBePlaying};
    }));
    await page.waitForTimeout(200);
  }
  return {samples, status: (await host.api('/api/state')).player_status};
}

const assertStaysPaused = ({samples, status}) => {
  assert.deepEqual(samples.filter(s => !s.videoPaused || !s.audioPaused || s.intent || s.shouldPlay), [],
    'neither the restore seek nor a later command starts the local player');
  assert.equal(status.is_paused, true, 'Rust still sees the Host paused');
  assert.equal(status.anchor?.play_intent, false);
};

test('checking a home Pure K room while paused keeps the Host paused when registration fails', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const {page} = await playingHost(t, host);
  await pauseBehindAnEarlySample(page);
  // The early paused/play-intent sample also reads is_paused; wait for the intent itself.
  await waitFor(async () => (await host.api('/api/state')).player_status?.anchor?.play_intent === false,
    'Rust records the pause without a play intent', 10000);
  await checkFailingHomeRoom(host, page, tv, true);
  assertStaysPaused(await localAfterHandback(page, host));
});

// The early sample reached Rust but its response is still outstanding, so the
// explicit pause waits behind it; a connection check started right away must
// not hand Rust's older play intent to the receiver (and back).
test('a connection check right after a pause waits for the pause to reach Rust', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const {page} = await playingHost(t, host);
  await prepareFailingHomeRoom(host, tv);
  const connects = [];
  page.on('request', request => { if (new URL(request.url()).pathname === '/api/cast/connect') connects.push(Date.now()); });
  let release = null;
  const hold = async route => {
    const body = route.request().postDataJSON();
    if (!release && body.is_paused === true && body.play_intent === true) {
      const response = await route.fetch();
      release = () => route.fulfill({response});
      return;
    }
    return route.continue();
  };
  await page.route('**/api/player/status', hold);
  await pauseBehindAnEarlySample(page);
  await waitFor(async () => release, 'Rust has the early sample and its response is held', 10000);
  await waitFor(async () => (await host.api('/api/state')).player_status?.anchor?.play_intent === true,
    'Rust still holds the older play intent', 10000);
  await page.evaluate(() => window.BilikaraCast.show());
  await page.locator('#cast-submit').click();
  await page.waitForTimeout(500);
  assert.equal(await page.locator('#cast-submit').getAttribute('aria-busy'), 'true', 'the check stays busy while it waits');
  assert.deepEqual(connects, [], 'no takeover is requested before the pause is acknowledged');
  await release();
  // Only this handler: the one that records reports may be busy with one.
  await page.unroute('**/api/player/status', hold);
  await waitFor(async () => connects.length === 1, 'the check connects once the pause is acknowledged', 10000);
  await handedBack(host, page, true);
  assertStaysPaused(await localAfterHandback(page, host));
});

// A status report that keeps failing is not resent in a loop: the takeover is
// refused after a bounded number of reports and the Host keeps its state.
test('a takeover refuses instead of resending a failing pause report', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const {page, reports} = await playingHost(t, host);
  await prepareFailingHomeRoom(host, tv);
  const connects = [];
  page.on('request', request => { if (new URL(request.url()).pathname === '/api/cast/connect') connects.push(Date.now()); });
  await page.route('**/api/player/status', route => route.fulfill({status: 500, contentType: 'application/json', body: '{"ok":false,"error":"status_unavailable"}'}));
  await page.waitForFunction(() => !state.hostPlaybackSession.playerStatusInFlight);
  await page.evaluate(() => { const s = state.hostPlaybackSession; setSplitPlaybackIntent(s.video, s.audio, false, {source: 'test-button-pause'}); });
  await page.waitForFunction(() => !state.hostPlaybackSession.playerStatusInFlight);
  await page.evaluate(() => window.BilikaraCast.show());
  const mark = reports.length;
  const clicked = Date.now();
  await page.locator('#cast-submit').click();
  await page.waitForFunction(() => !document.getElementById('cast-error').hidden, null, {timeout: 10000});
  assert.ok(Date.now() - clicked < 2000, 'the refusal does not wait for the 4 s bound');
  await page.waitForFunction(() => document.getElementById('cast-submit').getAttribute('aria-busy') === null);
  // Other page paths resend after a failure (the failure clears the signature);
  // the takeover wait itself refuses on the failure instead of looping, which
  // sent well over a thousand reports here before.
  await page.waitForTimeout(Math.max(0, 4000 - (Date.now() - clicked)));
  const sent = reports.length - mark;
  assert.ok(sent >= 1 && sent <= 40, `the reports sent during the takeover window stay bounded (${sent})`);
  assert.equal(await page.locator('#cast-error').textContent(), await page.evaluate(() => t('cast.error.cast_local_status_pending')));
  assert.deepEqual(connects, [], 'the takeover is refused');
  assert.deepEqual(await page.evaluate(() => ({paused: state.hostPlaybackSession.video.paused, intent: state.hostPlaybackSession.logicalPlayIntent})),
    {paused: true, intent: false}, 'the local player keeps its pause');
});

// The output switch waits for the native presentation switch after settling.
// A fake presentation bridge holds that switch so the test can act meanwhile.
async function holdPresentation(page) {
  await page.evaluate(() => {
    window.presentationCalls = [];
    window.releasePresentation = null;
    const original = window.tauriInvoke;
    const invoke = async (command, args) => {
      if (command !== 'set_network_presentation') return null;
      window.presentationCalls.push(args);
      if (args.active) await new Promise(resolve => { window.releasePresentation = resolve; });
      return {mode: args.active ? 'networkRenderer' : 'singleScreen', phase: args.active ? 'active' : 'inactive', generation: args.generation + 1,
        playbackAuthority: 'host', mediaRendererOwner: args.active ? 'networkRenderer' : 'host'};
    };
    window.tauriInvoke = (capability = 'desktop') => capability === 'presentation' ? invoke : original(capability);
    state.presentationSession ||= {mode: 'singleScreen', phase: 'inactive', generation: 1};
    window.outputResult = null;
    void BilikaraCast.requestOutput('/api/player/output', {target: 'cast', experimental: true})
      .then(() => { window.outputResult = 'accepted'; }, error => { window.outputResult = error?.code || 'failed'; });
  });
  await page.waitForFunction(() => typeof window.releasePresentation === 'function');
}

const outputRequests = page => {
  const sent = [];
  page.on('request', request => { if (new URL(request.url()).pathname === '/api/player/output') sent.push(Date.now()); });
  return sent;
};

test('an output switch settles a pause made while the native presentation switches', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const {page} = await playingHost(t, host);
  const outputs = outputRequests(page);
  await holdPresentation(page);
  let releaseStatus = null, released = 0;
  await page.route('**/api/player/status', async route => {
    const body = route.request().postDataJSON();
    if (!releaseStatus && body.play_intent === false) {
      const response = await route.fetch();
      releaseStatus = () => { released = Date.now(); return route.fulfill({response}); };
      return;
    }
    return route.continue();
  });
  await page.evaluate(() => { const s = state.hostPlaybackSession; setSplitPlaybackIntent(s.video, s.audio, false, {source: 'test-button-pause'}); });
  await waitFor(async () => releaseStatus, 'the pause report is in flight', 10000);
  await page.evaluate(() => window.releasePresentation());
  await page.waitForTimeout(500);
  assert.deepEqual(outputs, [], 'no output request while the pause is unacknowledged');
  await releaseStatus();
  await page.unroute('**/api/player/status');
  await page.waitForFunction(() => window.outputResult !== null, null, {timeout: 15000});
  assert.ok(outputs.length === 1 && outputs[0] >= released, 'the output request follows the acknowledged pause');
  assert.equal((await host.api('/api/state')).player_status?.anchor?.play_intent, false);
});

test('an output switch is refused when the player is replaced while the native presentation switches', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const {page} = await playingHost(t, host);
  const outputs = outputRequests(page);
  await holdPresentation(page);
  const before = await page.evaluate(() => state.hostPlaybackSession.playbackGeneration);
  await host.api('/api/player/restart-program', {});
  await page.waitForFunction(generation => state.data?.playback_generation !== generation, before, {timeout: 15000});
  await page.evaluate(() => window.releasePresentation());
  await page.waitForFunction(() => window.outputResult !== null, null, {timeout: 15000});
  assert.equal(await page.evaluate(() => window.outputResult), 'cast_local_status_pending');
  assert.deepEqual(outputs, [], 'no output request for the replaced player');
  // Rolled back: the reserved network renderer is released again.
  await page.waitForFunction(() => window.presentationCalls.some(call => call.active === false), null, {timeout: 10000});
  assert.deepEqual(await page.evaluate(() => window.presentationCalls.map(call => call.active)), [true, false]);
  assert.equal(await page.evaluate(() => state.presentationSession.mode), 'singleScreen', 'the presentation reservation is rolled back');
});

test('checking a home Pure K room while playing keeps the Host playing when registration fails', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const {page} = await playingHost(t, host);
  await checkFailingHomeRoom(host, page, tv, false);
  await page.waitForFunction(() => !state.hostPlaybackSession.video.paused && state.hostPlaybackSession.logicalPlayIntent === true,
    null, {timeout: 15000});
  const {samples, status} = await localAfterHandback(page, host, 2000);
  assert.ok(samples.every(s => s.intent === true), 'the play intent survives the handback');
  assert.equal(status.is_paused, false, 'Rust sees the Host playing again');
});
