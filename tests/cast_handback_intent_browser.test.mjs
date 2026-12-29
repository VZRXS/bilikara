// A receiver handback only changes the output device; it never changes the
// play/pause state Rust hands back (cast.resume.is_paused). Real Rust Host,
// real KTV receiver on a private interface and the real Host page; only the
// Android engine bridge is the deterministic in-page engine. The local native
// player is retired while the receiver owns playback, so every handback here
// remounts it: the new session must take Rust's handback intent, not the
// ordinary "start playing" default of a freshly mounted program.
import assert from 'node:assert/strict';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {waitFor} from './native_host_support.mjs';
import {installFakeEngine} from './native_engine_fake.mjs';
import {skip, requireCompanion, mediaFixtures, receiver, startHost, connectRoom} from './cast_real_host_support.mjs';

let alpha, media;
before(async () => {
  if (skip) return;
  requireCompanion();
  alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  media = await mediaFixtures();
}, {timeout: 300000});

// The Host page on the Android engine, playing the cached current song.
async function androidHostPage(t, host) {
  const browser = await chromium.launch({headless: true});
  t.after(() => browser.close());
  const context = await browser.newContext({viewport: {width: 412, height: 850}, hasTouch: true});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  await context.addInitScript(installFakeEngine, 'android');
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, [], 'page errors'));
  await page.goto(host.base);
  await page.waitForFunction(() => state.mediaEngineStatus?.configured === 'legacy' && state.hostPlaybackSession?.video);
  await page.evaluate(() => changeMediaEnginePreference('android'));
  await page.waitForFunction(() => state.hostPlaybackSession?.engine === 'android' && state.hostPlaybackSession.phase === 'playing',
    null, {timeout: 20000});
  return page;
}

const control = async (host, action, extra = {}) => {
  const s = await host.api('/api/state');
  return host.api('/api/player/control', {action, item_id: s.current_item.id, playback_generation: s.playback_generation, ...extra});
};

// The receiver fixture reports the position it was last told to seek to, so a
// handback position is only meaningful after an explicit seek Rust observed.
// A receiver session briefly leaves Active while it starts or re-delivers
// (a seek), and has commands of its own after a song change; a control sent
// then is refused and is sent again.
const castControl = (host, action, extra) => waitFor(async () => {
  try { await control(host, action, extra); return true; }
  catch (error) { if (/cast_not_active|cast_busy/.test(String(error?.message))) return false; throw error; }
}, `the receiver session accepts ${action}`, 15000);
async function seekCast(host, seconds) {
  await castControl(host, 'seek-absolute', {target_seconds: seconds});
  return waitFor(async () => {
    const s = await host.api('/api/state');
    return s.cast.phase === 'active' && Math.abs(s.cast.position - seconds) <= 1 && s;
  }, `the receiver reports ${seconds}s`, 20000);
}
async function pauseCast(host) {
  await castControl(host, 'pause');
  return waitFor(async () => { const s = await host.api('/api/state'); return s.cast.is_paused === true && s; },
    'the receiver paused in place', 20000);
}

// Holds every matching page request until released, for ordering a report
// against the ACK that drains the Host control queue.
async function holdRequests(page, pattern) {
  const held = [];
  let holding = true;
  await page.route(pattern, route => { if (holding) held.push(route); else route.continue(); });
  return {
    count: () => held.length,
    release: async () => { holding = false; for (const route of held.splice(0)) await route.continue(); await page.unroute(pattern); },
  };
}

// Hold the ACK of the queue-head command with this action; others pass.
async function holdAckFor(page, host, action) {
  let held = null, holding = true;
  await page.route('**/api/player/control-ack', async route => {
    const seq = Number(route.request().postDataJSON()?.seq);
    const head = holding && !held && (await host.api('/api/state')).player_control_command;
    if (head && Number(head.seq) === seq && head.action === action) held = route;
    else await route.continue();
  });
  return {
    held: () => Boolean(held),
    release: async () => { holding = false; const route = held; held = null; if (route) await route.continue(); await page.unroute('**/api/player/control-ack'); },
  };
}

// Status reports the page posts, in order.
function statusReports(page) {
  const sent = [];
  page.on('request', request => { if (request.method() === 'POST' && request.url().endsWith('/api/player/status')) sent.push(request.postDataJSON()); });
  return sent;
}

// The receiver owns playback and the local native player has stopped.
async function castFromLocal(host, tv, page) {
  await connectRoom(host, tv);
  const owned = await waitFor(async () => { const s = await host.api('/api/state'); return s.cast.phase === 'active' && s; },
    'the receiver session is active', 20000);
  await page.waitForFunction(() => !__fakeEngine.current()?.playing, null, {timeout: 10000});
  return owned;
}

// What the local side does after a handback has remounted the native player.
const localView = page => page.evaluate(() => {
  const session = state.hostPlaybackSession, engine = __fakeEngine.current();
  return {
    engine: session?.engine, ready: Boolean(session?.readyCommitted), intent: session?.logicalPlayIntent,
    shouldPlay: state.localShouldBePlaying, enginePlaying: Boolean(engine?.playing), engineIntent: Boolean(engine?.intent),
    position: engine?.position ?? null,
    // A started sink is audible; the page itself must not own another one.
    pageMediaPlaying: [...document.querySelectorAll('#player-frame video, #player-frame audio')].some(media => !media.paused),
  };
});

// The engine commands and observations since a log mark: the remount itself.
const engineSince = (page, mark) => page.evaluate(mark => __fakeEngine.log.slice(mark), mark);
const engineMark = page => page.evaluate(() => __fakeEngine.log.length);
// A paused handback must load paused at the saved position and never start;
// a later seek/pause would only stop a sink that already played (A5 on device).
function assertLoadedPaused(remount, at) {
  const load = remount.find(entry => entry.command === 'load');
  assert.ok(load, 'the handback remounts the native player');
  assert.equal(load.play, false, 'the remount loads without play intent');
  assert.ok(Math.abs(load.seconds - at) <= 2, `the remount loads at ${load.seconds}, saved ${at}`);
  assert.deepEqual(remount.filter(entry => entry.command === 'play' || entry.observation?.type === 'playing'), [],
    'the remounted engine never starts');
}

// Rust confirms a handback once the Host reports a matching status.
const handbackConfirmed = host => waitFor(async () => { const s = await host.api('/api/state'); return s.cast.resume_pending === false && s; },
  'Rust confirms the handback', 15000);

async function remountedAfterHandback(host, page, label) {
  const handedBack = await waitFor(async () => {
    const s = await host.api('/api/state');
    return s.media_output.target === 'local' && !s.cast.owns_playback && s.cast.resume && s;
  }, `${label}: Rust hands playback back to the Host`, 60000);
  await page.waitForFunction(() => state.hostPlaybackSession?.engine === 'android' && state.hostPlaybackSession.readyCommitted
    && Boolean(__fakeEngine.current()), null, {timeout: 20000});
  return handedBack;
}

test('a receiver lost while paused hands back a remounted native player that stays paused and silent', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  await seekCast(host, 12);
  const paused = await pauseCast(host);
  const at = paused.cast.position;
  assert.ok(at >= 11, `a non-zero saved position (${at})`);
  const mark = await engineMark(page);
  // The receiver stops answering: Rust ends the session and hands back.
  tv.refuse = true;
  const handedBack = await remountedAfterHandback(host, page, 'paused loss');
  assert.equal(handedBack.cast.resume.is_paused, true, 'Rust hands back a paused program');
  // Longer than a native load plus the Host status cadence.
  await page.waitForTimeout(6000);
  const view = await localView(page);
  assert.equal(view.engine, 'android');
  assert.equal(view.ready, true);
  assert.equal(view.enginePlaying, false, 'the local engine does not start');
  assert.equal(view.engineIntent, false);
  assert.equal(view.intent, false, 'the remounted session takes the handback intent');
  assert.equal(view.shouldPlay, false);
  assert.equal(view.pageMediaPlaying, false);
  assert.ok(Math.abs(view.position - at) <= 2, `local position ${view.position} follows the saved position ${at}`);
  assertLoadedPaused(await engineSince(page, mark), at);
  const after = await host.api('/api/state');
  assert.equal(after.player_status.is_paused, true);
  assert.equal(after.player_status.anchor.play_intent, false, 'the Host reports no play intent');
});

test('a handback that keeps playing (explicit disconnect) still plays on the remounted native player', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  const at = (await seekCast(host, 16)).cast.position;
  const mark = await engineMark(page);
  await host.api('/api/cast/disconnect', {});
  const handedBack = await remountedAfterHandback(host, page, 'disconnect');
  assert.equal(handedBack.cast.resume.is_paused, false, 'Rust hands back a playing program');
  await page.waitForFunction(() => __fakeEngine.current()?.playing && state.hostPlaybackSession?.logicalPlayIntent === true,
    null, {timeout: 15000});
  const view = await localView(page);
  assert.equal(view.enginePlaying, true);
  assert.equal(view.shouldPlay, true);
  const load = (await engineSince(page, mark)).find(entry => entry.command === 'load');
  assert.equal(load?.play, true, 'a playing handback loads with play intent');
  assert.ok(Math.abs(load.seconds - at) <= 2, `a playing handback loads at its position (${load.seconds}, saved ${at})`);
  await waitFor(async () => (await host.api('/api/state')).player_status?.anchor?.play_intent === true,
    'the Host reports the play intent', 10000);
});

test('turning the receiver output off while paused keeps the local player paused', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  await seekCast(host, 9);
  const paused = await pauseCast(host);
  const mark = await engineMark(page);
  await host.api('/api/player/output', {target: 'local'});
  await remountedAfterHandback(host, page, 'output off');
  await page.waitForTimeout(6000);
  const view = await localView(page);
  assert.equal(view.enginePlaying, false);
  assert.equal(view.intent, false);
  assert.equal(view.shouldPlay, false);
  assert.equal((await host.api('/api/state')).player_status.anchor.play_intent, false);
  assertLoadedPaused(await engineSince(page, mark), paused.cast.position);
  tv.verify();
});

test('a song changed on the receiver and lost while paused remounts that song paused at its own position', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  const first = await castFromLocal(host, tv, page);
  // The receiver keeps the output across the song change; the local player
  // stays retired and never sees the new program.
  await host.api('/api/player/next', {playback_generation: first.playback_generation});
  const second = await waitFor(async () => {
    const s = await host.api('/api/state');
    return s.playback_generation > first.playback_generation && s.current_item.id !== first.current_item.id
      && s.media_output.target === 'cast' && s.cast.owns_playback && s.cast.is_paused === false && s;
  }, 'the receiver plays the next song', 60000);
  assert.equal(await page.evaluate(() => Boolean(__fakeEngine.current())), false, 'no local engine during the song change');
  await seekCast(host, 14);
  const paused = await pauseCast(host);
  const at = paused.cast.position;
  const mark = await engineMark(page);
  tv.refuse = true;
  const handedBack = await remountedAfterHandback(host, page, 'paused loss after a song change');
  assert.equal(handedBack.current_item.id, second.current_item.id);
  assert.equal(handedBack.cast.resume.playback_generation, second.playback_generation);
  assert.equal(handedBack.cast.resume.is_paused, true);
  await page.waitForTimeout(6000);
  const remount = await engineSince(page, mark);
  assertLoadedPaused(remount, at);
  assert.equal(remount.find(entry => entry.command === 'load').generation, second.playback_generation, 'the remount loads the new song');
  const view = await localView(page);
  assert.equal(view.enginePlaying, false);
  assert.equal(view.intent, false);
  assert.equal((await host.api('/api/state')).player_status.anchor.play_intent, false);
});

test('a consumed handback is not replayed when the same song later leaves the local pipeline', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  const old = (await seekCast(host, 20)).cast.position;
  await host.api('/api/cast/disconnect', {});
  const handedBack = await remountedAfterHandback(host, page, 'disconnect');
  assert.ok(Math.abs(handedBack.cast.resume.position - old) <= 1, 'Rust keeps this handback in its projection');
  await page.waitForFunction(() => __fakeEngine.current()?.playing, null, {timeout: 15000});
  await handbackConfirmed(host);
  // The standalone local pipeline (not a receiver) takes and returns playback
  // of the same program; Rust still projects the old receiver handback.
  const mark = await engineMark(page);
  await host.api('/api/player/output', {target: 'native', experimental: true});
  await waitFor(async () => (await host.api('/api/state')).media_output.target === 'native', 'the local pipeline owns playback', 30000);
  await page.waitForFunction(() => !__fakeEngine.current(), null, {timeout: 15000});
  await control(host, 'pause');
  await host.api('/api/player/output', {target: 'local'});
  const back = await remountedAfterHandback(host, page, 'pipeline exit');
  assert.ok(Math.abs(back.cast.resume.position - old) <= 1, 'the old receiver handback is still projected');
  const load = (await engineSince(page, mark)).find(entry => entry.command === 'load');
  assert.ok(load, 'leaving the pipeline remounts the native player');
  assert.ok(Math.abs(load.seconds - old) > 2, `the remount does not reuse the consumed handback position (${load.seconds})`);
});

test('a paused handback while the old native player has not confirmed its stop still remounts paused', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  // The local engine's stop reply is held: the page has seen the receiver take
  // playback but the native retirement is still pending.
  await page.evaluate(() => { window.__holdNativeStop = true; });
  await connectRoom(host, tv);
  await waitFor(async () => (await host.api('/api/state')).cast.phase === 'active', 'the receiver session is active', 20000);
  await page.waitForFunction(() => typeof window.__releaseNativeStop === 'function', null, {timeout: 10000});
  await seekCast(host, 10);
  const at = (await pauseCast(host)).cast.position;
  const mark = await engineMark(page);
  await host.api('/api/player/output', {target: 'local'});
  await waitFor(async () => { const s = await host.api('/api/state'); return s.media_output.target === 'local' && s.cast.resume_pending === true && s; },
    'Rust hands back while the stop is held', 20000);
  // The page itself has the handback snapshot while its retirement still waits.
  await page.waitForFunction(() => state.data?.media_output?.target === 'local' && state.data.cast?.resume_pending === true
    && Boolean(state.localNativeRetirement), null, {timeout: 15000});
  await page.evaluate(() => { window.__holdNativeStop = false; window.__releaseNativeStop(); });
  await remountedAfterHandback(host, page, 'held stop');
  await page.waitForTimeout(6000);
  assertLoadedPaused((await engineSince(page, mark)).filter(entry => entry.command !== 'stop'), at);
  assert.equal((await localView(page)).enginePlaying, false);
});

test('a paused disconnect the page only sees in its final snapshot still remounts paused', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  await seekCast(host, 11);
  const at = (await pauseCast(host)).cast.position;
  const mark = await engineMark(page);
  // The page reads no snapshot while the disconnect drains (its operation id
  // changes); it next sees only the final local one.
  await page.context().setOffline(true);
  await host.api('/api/cast/disconnect', {});
  // The replaced operation drains first and hands back too. For a moment the
  // session then looks idle although the disconnect itself has not drained: the
  // handback the page finally sees belongs to that last operation.
  await waitFor(async () => {
    const s = await host.api('/api/state');
    return s.media_output.target === 'local' && !s.cast.owns_playback && s.cast.phase === 'idle' && !s.cast.busy
      && s.cast.resume?.operation_id === s.cast.operation_id;
  }, 'the disconnect has drained and handed back itself', 20000);
  await page.context().setOffline(false);
  await remountedAfterHandback(host, page, 'final snapshot only');
  await page.waitForTimeout(6000);
  assertLoadedPaused(await engineSince(page, mark), at);
  assert.equal((await localView(page)).enginePlaying, false);
});

// After a confirmed paused handback the user plays on locally from another
// position; a later remount must follow that, not the handback. An explicit
// disconnect hands back without a reconnect, which would refuse local controls.
async function confirmedHandbackThenLocalPlay(t) {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  await seekCast(host, 12);
  const at = (await pauseCast(host)).cast.position;
  await host.api('/api/cast/disconnect', {});
  const handedBack = await remountedAfterHandback(host, page, 'paused disconnect');
  assert.equal(handedBack.cast.resume.is_paused, true);
  // A paused handback may stay unconfirmed until the next Host report; the
  // local play below produces one and confirms it.
  await control(host, 'seek-absolute', {target_seconds: 30});
  await control(host, 'play');
  await page.waitForFunction(() => __fakeEngine.current()?.playing && __fakeEngine.current().position >= 29, null, {timeout: 15000});
  await handbackConfirmed(host);
  return {host, page, at};
}
const notTheHandback = (load, at) => {
  assert.ok(load, 'the native player remounts');
  assert.ok(!(load.play === false && Math.abs(load.seconds - at) <= 2),
    `the remount does not reapply the confirmed handback (play ${load.play} at ${load.seconds}, handback ${at})`);
};

test('a confirmed handback is not applied again when the native player remounts later', {skip, timeout: 180000}, async t => {
  const {page, at} = await confirmedHandbackThenLocalPlay(t);
  const mark = await engineMark(page);
  await page.evaluate(() => remountCurrentHostPlaybackSession(state.hostPlaybackSession, {reason: 'test'}));
  await page.waitForFunction(mark => __fakeEngine.log.slice(mark).some(entry => entry.command === 'load'), mark, {timeout: 15000});
  notTheHandback((await engineSince(page, mark)).find(entry => entry.command === 'load'), at);
});

test('a confirmed handback is not applied again after the Host page reloads', {skip, timeout: 180000}, async t => {
  const {page, at} = await confirmedHandbackThenLocalPlay(t);
  // The reloaded page starts on the default engine; selecting Android mounts
  // the native player again while Rust still projects the old handback.
  await page.reload();
  await page.waitForFunction(() => state.mediaEngineStatus && state.hostPlaybackSession?.video, null, {timeout: 20000});
  assert.equal((await page.evaluate(() => state.data.cast.resume_pending)), false);
  assert.ok(await page.evaluate(() => Boolean(state.data.cast.resume)), 'Rust still projects the old handback');
  await page.evaluate(() => changeMediaEnginePreference('android'));
  await page.waitForFunction(() => __fakeEngine.log.some(entry => entry.command === 'load'), null, {timeout: 20000});
  notTheHandback(await page.evaluate(() => __fakeEngine.log.find(entry => entry.command === 'load')), at);
});

test('a receiver lost while playing hands back a remounted native player that keeps playing from its position', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  const before = await castFromLocal(host, tv, page);
  const {cast} = await seekCast(host, 18);
  const at = cast.position;
  // Active already exposes the new URI's start. Wait for a real poll here
  // to distinguish this case from loss during the first GET below.
  assert.notEqual(cast.generation, before.cast.generation);
  await waitFor(async () => {
    const output = (await host.api('/api/cast/report')).diagnostics.cast.output;
    return output?.generation === cast.generation && output.last_polls.some(p =>
      p.state === 'playing' && !p.position_error && Number.isFinite(p.receiver_position_s)
      && Math.abs(p.receiver_position_s - 18) <= 1);
  }, 'the new live URI reports playback at 18s', 20000);
  const mark = await engineMark(page);
  tv.refuse = true;
  const handedBack = await remountedAfterHandback(host, page, 'playing loss');
  assert.equal(handedBack.cast.resume.is_paused, false, 'Rust keeps the play state of the lost receiver');
  const resume = handedBack.cast.resume.position;
  assert.ok(Math.abs(resume - 18) <= 1, `Rust hands back at ${resume}, expected 18`);
  await page.waitForFunction(() => __fakeEngine.current()?.playing && state.hostPlaybackSession?.logicalPlayIntent === true,
    null, {timeout: 15000});
  const load = (await engineSince(page, mark)).find(entry => entry.command === 'load');
  assert.equal(load?.play, true, 'the remount loads with play intent');
  assert.equal(load.seconds, resume, 'the remount uses the Rust handback position');
  assert.ok(Math.abs(load.seconds - at) <= 2, `the remount loads at ${load.seconds}, saved ${at}`);
  // The local playback Rust handed back does not cancel its reconnect.
  await page.waitForTimeout(4000);
  const after = await host.api('/api/state');
  assert.equal(after.player_status.anchor.play_intent, true);
  assert.ok(after.cast.auto_reconnect || after.cast.phase === 'recovering' || after.cast.phase === 'waiting_network',
    `the reconnect continues (phase ${after.cast.phase})`);
});

test('a live receiver lost before its first poll hands back the seek origin despite HTTP progress', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  const before = await castFromLocal(host, tv, page);
  const mark = await engineMark(page);
  const uri = tv.uri, pulls = tv.pulls.size;
  await castControl(host, 'seek-absolute', {target_seconds: 18});
  await waitFor(() => tv.uri !== uri && tv.pulls.size > pulls, 'the receiver requests the new stream');
  tv.refuse = true; // Leave the existing HTTP request open, refuse subsequent SOAP.
  const advanced = await waitFor(async () => {
    const {cast} = await host.api('/api/state');
    return cast.owns_playback && cast.generation !== before.cast.generation && cast.position > 20 && cast;
  }, 'delivery advances the displayed clock past the seek');
  const {output} = (await host.api('/api/cast/report')).diagnostics.cast;
  assert.equal(output.generation, advanced.generation);
  assert.ok(!output.last_polls.some(p => p.state === 'playing' || Number.isFinite(p.receiver_position_s)));
  const {cast} = await remountedAfterHandback(host, page, 'loss during first GET');
  assert.equal(cast.resume.position, 18);
  assert.equal(cast.resume.is_paused, false);
  const load = (await engineSince(page, mark)).find(entry => entry.command === 'load');
  assert.equal(load?.play, true);
  assert.equal(load.seconds, 18);
  tv.verify();
});

test('an unconfirmed handback the local pipeline takes over is not replayed when it returns', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  const old = (await seekCast(host, 20)).cast.position;
  // The page reports nothing until the pipeline owns playback, so the
  // handback cannot be confirmed in between.
  const reports = await holdRequests(page, '**/api/player/status');
  await host.api('/api/cast/disconnect', {});
  const handedBack = await waitFor(async () => { const s = await host.api('/api/state'); return s.media_output.target === 'local' && s.cast.resume_pending === true && s; },
    'Rust hands back, still unconfirmed', 20000);
  assert.ok(Math.abs(handedBack.cast.resume.position - old) <= 1);
  await host.api('/api/player/output', {target: 'native', experimental: true});
  await waitFor(async () => (await host.api('/api/state')).media_output.target === 'native', 'the local pipeline owns playback', 30000);
  await page.waitForFunction(() => state.data?.media_output?.target === 'native' && !__fakeEngine.current(), null, {timeout: 15000});
  const mark = await engineMark(page);
  await reports.release();
  assert.equal((await host.api('/api/state')).cast.resume_pending, false, 'the pipeline retires the unconfirmed handback');
  await control(host, 'pause');
  await host.api('/api/player/output', {target: 'local'});
  await waitFor(async () => { const s = await host.api('/api/state'); return s.media_output.target === 'local' && s; }, 'the pipeline returns playback', 30000);
  assert.equal((await host.api('/api/state')).cast.resume_pending, false, 'the handback does not come back');
  await page.waitForFunction(mark => __fakeEngine.log.slice(mark).some(entry => entry.command === 'load'
    && entry.generation === state.data.playback_generation), mark, {timeout: 20000});
  const load = (await engineSince(page, mark)).filter(entry => entry.command === 'load').at(-1);
  assert.ok(!(load.play === true && Math.abs(load.seconds - old) <= 2),
    `the remount does not reapply the retired receiver handback (play ${load.play} at ${load.seconds})`);
});

test('a song that an output takes over while the page claims it plays here again afterwards', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media), page = await androidHostPage(t, host);
  const output = target => host.api('/api/player/output', {target, ...(target === 'native' ? {experimental: true} : {})});
  const owned = target => waitFor(async () => (await host.api('/api/state')).media_output.target === target, `playback belongs to ${target}`, 30000);
  const seen = target => page.waitForFunction(target => state.data?.media_output?.target === target, target, {timeout: 20000});
  await output('native'); await owned('native'); await seen('native');
  await page.waitForFunction(() => !__fakeEngine.current(), null, {timeout: 20000});
  // The song comes back and the page asks for it. Its question arrives only when the output
  // has the song again, and the answer reaches a page that has not heard of that yet.
  const claims = await holdRequests(page, '**/api/player/claim-program');
  await output('local'); await owned('local'); await seen('local');
  await waitFor(() => claims.count() > 0, 'the page claims the song', 20000);
  await page.evaluate(() => { window.__accept = acceptHostStateSnapshot; acceptHostStateSnapshot = () => false; });
  await output('native'); await owned('native');
  const answered = page.waitForResponse('**/api/player/claim-program');
  await claims.release();
  assert.equal((await (await answered).json()).data.claimed, false, 'the output has the song');
  await page.evaluate(() => { acceptHostStateSnapshot = window.__accept; });
  await seen('native');
  const mark = await engineMark(page);
  await output('local'); await owned('local');
  await page.waitForFunction(mark => __fakeEngine.log.slice(mark).some(entry => entry.command === 'load'
    && entry.generation === state.data.playback_generation), mark, {timeout: 20000});
});

test('an unconfirmed paused handback survives a Host page reload and stays paused at its position', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  await seekCast(host, 12);
  const at = (await pauseCast(host)).cast.position;
  // The old document never takes this handback: it is offline while another
  // client disconnects, and a new document opens the Host instead.
  await page.context().setOffline(true);
  await host.api('/api/cast/disconnect', {});
  const handed = await waitFor(async () => { const s = await host.api('/api/state'); return s.media_output.target === 'local' && s.cast.resume_pending === true && s; },
    'Rust hands back, unconfirmed', 20000);
  // Until the new document commits, the old one may neither report nor ACK.
  let oldDocument = true;
  const fence = route => oldDocument ? route.abort() : route.continue();
  await page.route('**/api/player/status', fence);
  await page.route('**/api/player/control-ack', fence);
  page.on('framenavigated', frame => { if (frame === page.mainFrame()) oldDocument = false; });
  await page.addInitScript(() => {
    window.__playing = [];
    document.addEventListener('playing', event => window.__playing.push(event.target.tagName), true);
  });
  await page.context().setOffline(false);
  assert.equal((await host.api('/api/state')).cast.resume_pending, true, 'the handback is still unconfirmed at reload');
  await page.reload();
  // The reloaded document starts on the default engine with its own media.
  await page.waitForFunction(() => state.hostPlaybackSession?.video instanceof HTMLVideoElement && state.hostPlaybackSession.readyCommitted,
    null, {timeout: 30000});
  const seconds = await page.evaluate(() => manualTransitionOverlaySeconds(state.data));
  await page.waitForTimeout(Math.max(seconds, 0) * 1000 + 4000);
  const view = await page.evaluate(() => {
    const session = state.hostPlaybackSession;
    return {paused: session.video.paused && session.audio.paused, time: session.video.currentTime, intent: session.logicalPlayIntent};
  });
  assert.equal(view.paused, true, 'the reloaded page does not start the handed-back song');
  assert.equal(view.intent, false);
  assert.ok(Math.abs(view.time - at) <= 2, `the reloaded page holds ${view.time}, handback ${at}`);
  assert.deepEqual(await page.evaluate(() => window.__playing), [], 'no media plays at any point after the reload');
  const after = await host.api('/api/state');
  assert.equal(after.current_item.id, handed.current_item.id, 'the same song stays current');
  assert.ok(after.playback_generation > handed.playback_generation, 'the new document restarted the program');
  assert.equal(after.player_status.anchor.play_intent, false);
  assert.ok(Math.abs(after.player_status.current_time - at) <= 2);
});

test('a paused seek reported before its ACK is what the next cast resumes from', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  await seekCast(host, 12);
  await pauseCast(host);
  const reports = statusReports(page);
  // The handback's seek ACK passes; its pause ACK reaches Rust only after the
  // paused report.
  const pauseAck = await holdAckFor(page, host, 'pause');
  await host.api('/api/player/output', {target: 'local'});
  await remountedAfterHandback(host, page, 'output off');
  await waitFor(async () => { const s = await host.api('/api/state'); return pauseAck.held() && s.player_status?.is_paused === true && Math.abs(s.player_status.current_time - 12) <= 1
      && s.player_control_command?.action === 'pause' && s.cast.resume_pending === true && s; },
    'the paused report arrives while the pause ACK is held', 20000);
  // The page re-reports only while its own snapshot still shows the handback
  // pending. Rust cannot confirm before the held ACK, so pin the page to that
  // snapshot: a poll answered before the ACK reply could otherwise show the
  // confirmation and legitimately skip the re-report.
  await page.waitForFunction(() => state.data?.cast?.resume_pending === true, null, {timeout: 10000});
  const polls = await holdRequests(page, /\/api\/state(\?|$)/);
  // A poll sent before the route existed may still be in flight. The page runs
  // one poll at a time, so once a later one is held that earlier one is done.
  await waitFor(async () => polls.count() > 0, 'a page state poll is held', 10000);
  const beforeAck = reports.length;
  await pauseAck.release();
  await waitFor(async () => !(await host.api('/api/state')).player_control_command, 'the handback commands drain', 15000);
  // Nothing changed locally, so only the page's post-ACK report can follow.
  await waitFor(async () => reports.slice(beforeAck).some(report => report.is_paused === true && Math.abs(report.current_time - 12) <= 1),
    'the page reports its settled paused state again after the ACK', 5000);
  await polls.release();
  await waitFor(async () => (await host.api('/api/state')).cast.resume_pending === false, 'the handback is confirmed', 10000);
  // A paused seek whose report again precedes its ACK.
  const seekAck = await holdAckFor(page, host, 'seek-absolute');
  await control(host, 'seek-absolute', {target_seconds: 30});
  await waitFor(async () => { const s = await host.api('/api/state'); return seekAck.held() && s.player_status?.is_paused === true && Math.abs(s.player_status.current_time - 30) <= 1 && s; },
    'the paused seek report arrives before its ACK', 20000);
  await seekAck.release();
  await waitFor(async () => !(await host.api('/api/state')).player_control_command, 'the seek drains', 15000);
  await page.waitForTimeout(2000);
  // The receiver output comes back; it must continue from 30s, not the old handback.
  await host.api('/api/player/output', {target: 'cast', experimental: true});
  const resumed = await waitFor(async () => { const s = await host.api('/api/state'); return s.cast.owns_playback && s.media_output.target === 'cast' && s; },
    'the receiver takes playback again', 30000);
  await waitFor(async () => Math.abs((await host.api('/api/state')).cast.position - 30) <= 2, 'the receiver continues from the paused seek', 15000)
    .catch(async error => { const s = await host.api('/api/state'); throw new Error(`receiver at ${s.cast.position} (resume ${JSON.stringify(s.cast.resume)})`, {cause: error}); });
  assert.ok(resumed);
});
