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
import {skip, requireCompanion, mediaFixtures, receiver, startHost, connectRoom} from './purek_yield_real_support.mjs';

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
// (a seek); a control sent then is refused and is sent again.
const castControl = (host, action, extra) => waitFor(async () => {
  try { await control(host, action, extra); return true; }
  catch (error) { if (/cast_not_active/.test(String(error?.message))) return false; throw error; }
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
      && s.media_output.target === 'purek' && s.cast.owns_playback && s.cast.is_paused === false && s;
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
  await waitFor(async () => { const s = await host.api('/api/state'); return s.media_output.target === 'local' && !s.cast.owns_playback && s.cast.resume && s; },
    'the disconnect has drained', 20000);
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
  await castFromLocal(host, tv, page);
  const at = (await seekCast(host, 18)).cast.position;
  const mark = await engineMark(page);
  tv.refuse = true;
  const handedBack = await remountedAfterHandback(host, page, 'playing loss');
  assert.equal(handedBack.cast.resume.is_paused, false, 'Rust keeps the play state of the lost receiver');
  await page.waitForFunction(() => __fakeEngine.current()?.playing && state.hostPlaybackSession?.logicalPlayIntent === true,
    null, {timeout: 15000});
  const load = (await engineSince(page, mark)).find(entry => entry.command === 'load');
  assert.equal(load?.play, true, 'the remount loads with play intent');
  assert.ok(Math.abs(load.seconds - at) <= 2, `the remount loads at ${load.seconds}, saved ${at}`);
  // The local playback Rust handed back does not cancel its reconnect.
  await page.waitForTimeout(4000);
  const after = await host.api('/api/state');
  assert.equal(after.player_status.anchor.play_intent, true);
  assert.ok(after.cast.auto_reconnect || after.cast.phase === 'recovering' || after.cast.phase === 'waiting_network',
    `the reconnect continues (phase ${after.cast.phase})`);
});

test('an unconfirmed handback the local pipeline takes over is not replayed when it returns', {skip, timeout: 180000}, async t => {
  const host = await startHost(t, alpha, media);
  const tv = await receiver(t);
  const page = await androidHostPage(t, host);
  await castFromLocal(host, tv, page);
  const old = (await seekCast(host, 20)).cast.position;
  await host.api('/api/cast/disconnect', {});
  // The pipeline takes playback before the Host confirms the handback.
  const handedBack = await waitFor(async () => { const s = await host.api('/api/state'); return s.media_output.target === 'local' && s.cast.resume_pending === true && s; },
    'Rust hands back, still unconfirmed', 20000);
  assert.ok(Math.abs(handedBack.cast.resume.position - old) <= 1);
  const mark = await engineMark(page);
  await host.api('/api/player/output', {target: 'native', experimental: true});
  await waitFor(async () => (await host.api('/api/state')).media_output.target === 'native', 'the local pipeline owns playback', 30000);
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
