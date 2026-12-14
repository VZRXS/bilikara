// Pure K "yield to the room / resume bilikara" (115's interface). The Host is
// real; the Rust handoff is not delivered yet, so media_output.room_handoff,
// cast.handoff_binding and POST /api/cast/yield|resume are served by a mock
// that follows the agreed contract: the reply only accepts the request (with
// its operation_id) and the state arrives in a later snapshot. Bindings use
// Rust's six fields and rotate on every snapshot.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root, runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {openHostDeviceTools} from './browser/host_tool_navigation.mjs';

const skip = process.platform !== 'linux' && !process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY
  && 'Linux Chromium fixtures, or an explicit BILIKARA_TEST_NATIVE_ALPHA_BINARY';
const BINDING_FIELDS = ['connection_id', 'operation_id', 'room_generation', 'playback_generation', 'output_generation', 'revision'];
const ZH = {
  yield: '让给房台', resume: '继续 bilikara', rescan: '重新扫码',
  yielding: '正在让给房台…', yielded: '已让给房台', foreign: '检测到其他媒体，已暂停', resuming: '正在继续 bilikara…',
  errors: {
    purek_authorization: '房台授权已失效，请断开后重新扫码。',
    purek_identity_changed: '房台已换成其他设备，无法继续。请断开后重新连接。',
    purek_network: '连不上房台，请检查网络后再试。',
    cast_no_media: '没有可以继续播放的歌曲。',
    cast_resume_failed: '没能继续 bilikara，播放保持暂停。',
  },
  requests: {
    cast_handoff_stale: '房台状态已变化，已刷新，请重试。',
    stale_failed: '房台状态已变化，但没能刷新，请稍后重试。',
    cast_handoff_busy: '上一个操作还在进行，请稍候。',
    cast_yielded: '已让给房台，请先点「继续 bilikara」。',
    forbidden: '只有 Host 能执行这个操作。',
    unconfirmed: '暂时没能确认房台的状态，请稍后再看。',
  },
};
const LOCALES = {
  en: {yield: 'Yield to receiver', resume: 'Resume bilikara', yielded: 'Yielded to the receiver', foreign: 'Other media detected; paused'},
  ja: {yield: '受信機に譲る', resume: 'bilikara を再開', yielded: '受信機に譲りました', foreign: 'ほかのメディアを検出したため、一時停止しました'},
};
// Playback writes that must not leave a held page.
const CONTROL_PATHS = ['/api/player/output', '/api/player/control', '/api/player/next', '/api/player/key-shift', '/api/player/av-delay-action',
  '/api/player/restart', '/api/player/audio-variant', '/api/cast/disconnect'];
let alpha, media;
before(async () => {
  alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  media = mkdtempSync(path.join(root, '.tmp/purek-yield-media-'));
  for (const [file, args] of [['video.mp4', ['-f', 'lavfi', '-i', 'color=c=blue:s=320x180:r=15:d=60', '-c:v', 'libx264', '-preset', 'ultrafast', '-g', '15', '-pix_fmt', 'yuv420p']],
    ['audio.m4a', ['-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=48000:duration=60', '-c:a', 'aac']]]) {
    const result = await runNative('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', ...args, path.join(media, file)], process.env, 30000);
    assert.equal(result.status, 0, result.stderr);
  }
}, {timeout: 300000});
test.after(() => media && rmSync(media, {recursive: true, force: true}));

async function open(t, role, {phone = false, clock = false} = {}) {
  const home = mkdtempSync(path.join(root, '.tmp/purek yield 中文 '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true}); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), path.join(media, 'video.mp4'), path.join(media, 'audio.m4a'), '3'],
    isolatedEnvironment(home), true);
  browser = await chromium.launch({headless: true, args: ['--autoplay-policy=no-user-gesture-required']});
  const viewport = role === 'remote' ? {width: 390, height: 844} : phone ? {width: 360, height: 740} : {width: 1280, height: 800};
  const context = await browser.newContext({reducedMotion: 'reduce', viewport, hasTouch: phone});
  if (role === 'host') await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  // Like Rust, a reply names the connection's current operation; it does not
  // advance per request.
  const mock = {posts: [], gate: null, controlGate: null, fail: null, others: [], operation: 40, replied: 0};
  const ref = {};
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (role === 'remote' && url.pathname === '/api/events') return route.abort();
    if (/^\/api\/(catalog\/|d1\/)/.test(url.pathname)) return route.fulfill({json: {ok: true, data: {items: [], categories: [], total: 0}}});
    if (['/api/cast/yield', '/api/cast/resume'].includes(url.pathname)) {
      mock.posts.push({path: url.pathname, body: route.request().postDataJSON()});
      if (mock.gate) await mock.gate;
      if (mock.fail) {
        const {status, code} = mock.fail; mock.fail = null;
        return route.fulfill({status, json: {ok: false, code, error: code}}).catch(() => {});
      }
      await route.fulfill({json: {ok: true, data: {accepted: true, operation_id: mock.operation}}}).catch(() => {});
      mock.replied++;
      return;
    }
    if (route.request().method() === 'POST' && CONTROL_PATHS.includes(url.pathname)) {
      mock.others.push({path: url.pathname, body: route.request().postDataJSON()});
      if (mock.controlGate) await mock.controlGate;
      if (url.pathname === '/api/cast/disconnect') return route.fulfill({json: {ok: true, data: {accepted: true, operation_id: mock.operation}}});
      return route.fulfill({status: 409, json: {ok: false, code: 'cast_yielded', error: 'cast_yielded'}});
    }
    if (role === 'host' && !phone && ['/', '/index.html'].includes(url.pathname)) {
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  ref.page = page;
  if (clock) await page.clock.install();
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base + (role === 'remote' ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.current_item);
  if (role === 'remote') {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Alice', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    await page.evaluate(() => { closeEventStream(); connectStateStream = () => {}; clearTimeout(state.remoteConnectionOfflineTimer); setRemoteConnectionPhase('connected'); });
  }
  await page.evaluate(() => {
    state.eventSource?.close(); window.refetched = 0; window.refetchFails = false; window.refetchPublishes = false;
    // Like the real fetchState: throws when unreachable, returns false when the
    // snapshot is not accepted, and true after accepting a newer one.
    fetchState = async () => {
      window.refetched++;
      if (window.refetchFails) throw new Error('offline');
      if (!window.refetchPublishes) return false;
      publish(window.lastHandoff, {...window.lastOptions, bump: 1});
      return true;
    };
    setLanguage('zh');
  });
  // A connected Pure K room with output on; `handoff` undefined omits the field.
  await page.evaluate(role => {
    window.bindingRevision = 100;
    // Like Rust, the binding revision moves with the handoff (acceptance and
    // each result), not with unrelated snapshots; `bump` models frames that
    // were skipped (for example an unseen resuming frame).
    window.publish = (handoff, {connection_id = 'conn-1', room_generation = 3, bump} = {}) => {
      const mark = JSON.stringify([handoff?.state ?? null, handoff?.error_code ?? null, connection_id, room_generation]);
      window.bindingRevision += bump ?? (mark === window.lastMark ? 0 : 1);
      window.lastMark = mark; window.lastHandoff = handoff; window.lastOptions = {connection_id, room_generation};
      const next = structuredClone(state.data);
      next.state_revision = Number(next.state_revision || 0) + 1;
      next.media_output = {schema_version: 1, target: 'purek', requested_target: 'purek', status: handoff && handoff.state !== 'active' ? 'paused' : 'streaming',
        authorized: true, available: true, can_manage: role === 'host', qualified: true, offset_mode: 'splice', position: 3, duration: 60,
        busy: false, desired_playing: !handoff || handoff.state === 'active', measured_adjust_latency_ms: null, pipeline_level: 'L1', delivery_mode: 'live'};
      if (handoff) next.media_output.room_handoff = {can_yield: false, can_resume: false, error_code: null, ...handoff};
      if (role === 'host') {
        next.purek = {...(next.purek || {}), connected: true, room_name: 'Fixture room', connection_type: 'purek', busy: false};
        next.cast = {...(next.cast || {}), phase: 'active', connected: true, owns_playback: true, busy: false, error_code: null,
          handoff_binding: {connection_id, operation_id: 40, room_generation,
            playback_generation: next.playback_generation || 1, output_generation: 2, revision: window.bindingRevision}};
      }
      state.data = next;
      render();
    };
  }, role);
  t.after(() => assert.deepEqual(errors, []));
  return {host, page, mock};
}

const card = page => page.locator('[data-media-output="settings"]');
const room = page => page.locator('[data-media-output="room"]');
const binding = page => page.evaluate(() => structuredClone(state.data.cast.handoff_binding));
const outputBusy = page => page.evaluate(() => BilikaraMediaOutput.busy());
// The action itself has finished (transitional states may still be busy).
const settled = page => page.waitForFunction(() => !BilikaraMediaOutput.busy());
// A stable state: the action finished and no output group keeps a busy mark.
const busyFree = page => page.waitForFunction(() => !BilikaraMediaOutput.busy() && !document.querySelector('[data-media-output] [aria-busy="true"]'));
const replied = async (mock, count) => { for (let i = 0; i < 400 && mock.replied < count; i++) await new Promise(resolve => setTimeout(resolve, 25)); assert.ok(mock.replied >= count, 'accepted'); };
async function labelsRestored(page) {
  for (const root of ['settings', 'room']) {
    const labels = await page.evaluate(root => [...document.querySelectorAll(`[data-media-output="${root}"] .media-output-yield, [data-media-output="${root}"] .media-output-resume`)]
      .map(node => [node.classList.contains('media-output-yield') ? 'yield' : 'resume', node.textContent, node.getAttribute('aria-busy')]), root);
    for (const [kind, label, busy] of labels) {
      assert.equal(busy, null, `${root} ${kind} keeps no busy mark`);
      assert.equal(label, ZH[kind], `${root} ${kind} label restored`);
    }
  }
}
const toastIs = (page, message) => page.waitForFunction(message => document.getElementById('app-toast').textContent === message, message);
async function tools(page) {
  await openHostDeviceTools(page);
  await page.locator('#purek-settings').scrollIntoViewIfNeeded();
}

test('PUREK-YIELD Host yields explicitly with a busy guard, and only a later snapshot changes the state', {skip, timeout: 180000}, async t => {
  const {page, mock} = await open(t, 'host');
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  await tools(page);
  const group = card(page), yieldButton = group.locator('.media-output-yield'), resume = group.locator('.media-output-resume');
  assert.equal(await yieldButton.isVisible(), true, 'an explicit Yield action lives in the Host cast group');
  assert.equal(await yieldButton.innerText(), ZH.yield);
  assert.equal(await resume.isVisible(), false);
  // The DLNA switch is a separate control and keeps its own meaning.
  assert.equal(await group.locator('.media-output-toggle').isEnabled(), true);
  assert.equal(await group.locator('.media-output-toggle').isChecked(), true);
  assert.equal(await yieldButton.evaluate(n => n.closest('label')), null, 'Yield is never part of the DLNA label');

  let release; mock.gate = new Promise(resolve => { release = resolve; });
  const sent = await binding(page);
  assert.deepEqual(Object.keys(sent).sort(), [...BINDING_FIELDS].sort());
  await yieldButton.click();
  await page.waitForFunction(() => document.querySelector('[data-media-output="settings"] .media-output-yield')?.getAttribute('aria-busy') === 'true');
  assert.equal(await yieldButton.isDisabled(), true, 'disabled immediately');
  // Both Host entries share the guard.
  assert.equal(await room(page).locator('.media-output-yield').evaluate(n => n.disabled), true, 'the dialog entry is blocked too');
  await yieldButton.click({force: true}); await yieldButton.dispatchEvent('click');
  await room(page).locator('.media-output-yield').dispatchEvent('click');
  assert.equal(mock.posts.length, 1, 'duplicate activation is rejected while pending');
  assert.deepEqual(mock.posts[0], {path: '/api/cast/yield', body: sent}, 'the binding is passed through unchanged');
  release(); mock.gate = null;
  // accepted:true alone does not change the state or end the operation.
  await page.waitForTimeout(300);
  assert.equal(await yieldButton.getAttribute('aria-busy'), 'true', 'still waiting for the next snapshot');
  assert.notEqual(await group.locator('.media-output-handoff-status').innerText().catch(() => ''), ZH.yielded);

  await page.evaluate(() => publish({state: 'yielding'}));
  assert.equal(await group.locator('.media-output-handoff-status').innerText(), ZH.yielding);
  for (const control of [yieldButton, resume]) {
    if (await control.isVisible()) {
      assert.equal(await control.isDisabled(), true);
      assert.equal(await control.getAttribute('aria-busy'), 'true', 'yielding is a busy state');
    }
  }
  assert.equal(await group.locator('.media-output-toggle').isDisabled(), true);

  await page.evaluate(() => publish({state: 'yielded', can_resume: true}));
  assert.equal(await group.locator('.media-output-handoff-status').innerText(), ZH.yielded);
  assert.equal(await yieldButton.isVisible(), false);
  assert.equal(await resume.isVisible(), true);
  assert.equal(await resume.isEnabled(), true);
  assert.equal(await resume.innerText(), ZH.resume);
  assert.equal(await group.locator('.media-output-toggle').isDisabled(), true, 'the DLNA switch is disabled while yielded');
  assert.equal(await group.locator('.media-output-retry').isVisible() && await group.locator('.media-output-retry').isEnabled(), false);
  // Ordinary playback controls are disabled.
  assert.equal(await page.evaluate(() => [elements.presentationHostPlay, elements.presentationHostBack, elements.presentationHostForward,
    elements.presentationHostProgress, elements.presentationHostNext, elements.nextButton].every(node => node.disabled)), true);
  await page.evaluate(() => requestNextTrack().catch(() => {}));
  assert.deepEqual(mock.others, [], 'no playback command is sent while yielded');

  // Protective pause has its own wording and offers both choices: confirm the
  // yield, or take playback back. It never reads as already yielded.
  await page.evaluate(() => publish({state: 'foreign', can_yield: true, can_resume: true}));
  const foreign = await group.locator('.media-output-handoff-status').innerText();
  assert.equal(foreign, ZH.foreign);
  assert.notEqual(foreign, ZH.yielded);
  assert.equal(await yieldButton.isVisible(), true, 'foreign offers Yield');
  assert.equal(await yieldButton.isEnabled(), true);
  assert.equal(await resume.isVisible(), true, 'foreign offers Resume');
  assert.equal(await resume.isEnabled(), true);
  assert.equal(await group.locator('.media-output-toggle').isDisabled(), true);
  assert.equal(mock.posts.length, 1, 'foreign never yields by itself');
  // Each choice follows its own capability.
  await page.evaluate(() => publish({state: 'foreign', can_yield: false, can_resume: true}));
  assert.equal(await yieldButton.isDisabled(), true);
  assert.equal(await resume.isEnabled(), true);
  await page.evaluate(() => publish({state: 'foreign', can_yield: true, can_resume: false}));
  assert.equal(await yieldButton.isEnabled(), true);
  assert.equal(await resume.isDisabled(), true);
  // Confirming the yield from foreign posts the current binding and waits.
  const foreignBinding = await binding(page);
  await yieldButton.click();
  await page.waitForFunction(() => document.querySelector('[data-media-output="settings"] .media-output-yield')?.getAttribute('aria-busy') === 'true');
  assert.deepEqual(mock.posts.at(-1), {path: '/api/cast/yield', body: foreignBinding});
  assert.notDeepEqual(foreignBinding, sent, 'each request carries its own binding');
  await page.waitForTimeout(200);
  assert.equal(await group.locator('.media-output-handoff-status').innerText(), ZH.foreign, 'the wording waits for Rust');
  await page.evaluate(() => publish({state: 'yielded', can_resume: true}));
  assert.equal(await group.locator('.media-output-handoff-status').innerText(), ZH.yielded);
  // Resume directly from foreign.
  await page.evaluate(() => publish({state: 'foreign', can_yield: true, can_resume: true}));
  await busyFree(page);
  const resumeBinding = await binding(page);
  await resume.click();
  await page.waitForFunction(() => document.querySelector('[data-media-output="settings"] .media-output-resume')?.getAttribute('aria-busy') === 'true');
  assert.deepEqual(mock.posts.at(-1), {path: '/api/cast/resume', body: resumeBinding});
  await page.evaluate(() => publish({state: 'resuming'}));
  await page.evaluate(() => publish({state: 'active', can_yield: true}));

  // Back to active re-enables the ordinary controls.
  await busyFree(page);
  assert.equal(await yieldButton.isEnabled(), true);
  assert.equal(await group.locator('.media-output-toggle').isEnabled(), true);
  assert.equal(await page.evaluate(() => elements.nextButton.disabled || elements.presentationHostNext.disabled), false);
});

test('PUREK-YIELD Host binds the wait to its request: early, unrelated, other-room and missing snapshots', {skip, timeout: 180000}, async t => {
  const {page, mock} = await open(t, 'host', {clock: true});
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  await tools(page);
  const yieldButton = card(page).locator('.media-output-yield');
  // 1. The progress snapshot arrives before the accepted reply.
  let release; mock.gate = new Promise(resolve => { release = resolve; });
  await yieldButton.click();
  await page.waitForFunction(() => document.querySelector('[data-media-output="settings"] .media-output-yield')?.getAttribute('aria-busy') === 'true');
  await page.evaluate(() => publish({state: 'yielded', can_resume: true}));
  release(); mock.gate = null;
  await page.waitForFunction(() => !BilikaraMediaOutput.busy(), null, {timeout: 2000});
  await busyFree(page);
  assert.equal(await card(page).locator('.media-output-resume').isEnabled(), true, 'no wait after an early snapshot');

  // 2. An unrelated update in the same state does not end the wait.
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  await yieldButton.click();
  await replied(mock, 2);
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  await page.waitForTimeout(200);
  assert.equal(await outputBusy(page), true, 'a same-state update is not progress');
  assert.equal(await yieldButton.getAttribute('aria-busy'), 'true');
  await page.evaluate(() => publish({state: 'yielding'}));
  await settled(page);
  assert.equal(await yieldButton.getAttribute('aria-busy'), 'true', 'yielding itself stays busy');

  // 3. Another room takes over: the wait ends without claiming success.
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  await yieldButton.click();
  await replied(mock, 3);
  await page.evaluate(() => publish({state: 'active', can_yield: true}, {connection_id: 'conn-2', room_generation: 4}));
  await busyFree(page);
  await labelsRestored(page);
  assert.equal(await yieldButton.isEnabled(), true);

  // 4. A second resume ends in the same failure. Rust moves the binding
  // revision through resuming and back, and the page may see only the end.
  const resume = card(page).locator('.media-output-resume');
  for (const [from, early] of [['yielded', false], ['yielded', true], ['foreign', false]]) {
    const failed = {state: from, can_yield: from === 'foreign', can_resume: true, error_code: 'purek_network'};
    await page.evaluate(failed => publish(failed, {connection_id: 'conn-2', room_generation: 4}), failed);
    await busyFree(page);
    let release; if (early) mock.gate = new Promise(resolve => { release = resolve; });
    const count = mock.replied;
    await resume.click();
    await page.waitForFunction(() => document.querySelector('[data-media-output="settings"] .media-output-resume')?.getAttribute('aria-busy') === 'true');
    if (early) {
      // The repeated failure arrives before the accepted reply.
      await page.evaluate(failed => publish(failed, {connection_id: 'conn-2', room_generation: 4, bump: 2}), failed);
      release(); mock.gate = null;
      await replied(mock, count + 1);
    } else {
      await replied(mock, count + 1);
      await page.evaluate(failed => publish(failed, {connection_id: 'conn-2', room_generation: 4, bump: 2}), failed);
    }
    await page.waitForFunction(() => !BilikaraMediaOutput.busy(), null, {timeout: 2000});
    await busyFree(page);
    assert.equal(await card(page).locator('.media-output-handoff-error').innerText(), ZH.errors.purek_network, `${from}${early ? ' early' : ''} keeps the specific error`);
    assert.notEqual(await page.locator('#app-toast').textContent(), ZH.requests.unconfirmed);
    assert.equal(await resume.isEnabled(), true);
  }
  await page.evaluate(() => publish({state: 'active', can_yield: true}, {connection_id: 'conn-2', room_generation: 4}));
  await busyFree(page);

  // 4. No snapshot at all: refresh once, then say it could not be confirmed.
  const posts = mock.posts.length, refreshed = await page.evaluate(() => window.refetched), count = mock.replied;
  await yieldButton.click();
  await replied(mock, count + 1);
  await page.clock.runFor(16000);
  await toastIs(page, ZH.requests.unconfirmed);
  await busyFree(page);
  await labelsRestored(page);
  assert.ok(await page.evaluate(() => window.refetched) > refreshed, 'rereads the state before giving up');
  assert.equal(mock.posts.length, posts + 1, 'never resubmits the old binding');
  assert.equal(await yieldButton.isEnabled(), true);
});

test('PUREK-YIELD keyboard focus follows the handoff action that replaces it', {skip, timeout: 180000}, async t => {
  const {page} = await open(t, 'host');
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  await tools(page);
  const group = card(page);
  await group.locator('.media-output-yield').focus();
  await page.keyboard.press('Enter');
  await page.evaluate(() => publish({state: 'yielding'}));
  await page.evaluate(() => publish({state: 'yielded', can_resume: true}));
  await busyFree(page);
  assert.equal(await page.evaluate(() => document.activeElement?.classList.contains('media-output-resume')
    && document.activeElement.closest('[data-media-output]').dataset.mediaOutput), 'settings');
  await page.keyboard.press('Enter');
  await page.evaluate(() => publish({state: 'resuming'}));
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  await busyFree(page);
  assert.equal(await page.evaluate(() => document.activeElement?.classList.contains('media-output-yield')), true);
  // A deliberate move elsewhere is never pulled back.
  await page.locator('#purek-open').focus();
  await page.evaluate(() => publish({state: 'yielded', can_resume: true}));
  assert.equal(await page.evaluate(() => document.activeElement?.id), 'purek-open');
});

test('PUREK-YIELD Host resume shows the busy state, resume failures and the rescan entry', {skip, timeout: 180000}, async t => {
  const {page, mock} = await open(t, 'host');
  await page.evaluate(() => publish({state: 'yielded', can_resume: true}));
  await tools(page);
  const group = card(page), resume = group.locator('.media-output-resume');
  const sent = await binding(page);
  await resume.click();
  await page.waitForTimeout(200);
  assert.deepEqual(mock.posts.at(-1), {path: '/api/cast/resume', body: sent});
  assert.equal(await resume.getAttribute('aria-busy'), 'true', 'waits for the next snapshot after acceptance');
  await page.evaluate(() => publish({state: 'resuming'}));
  assert.equal(await group.locator('.media-output-handoff-status').innerText(), ZH.resuming);
  assert.equal(await resume.isDisabled(), true);
  assert.equal(await resume.getAttribute('aria-busy'), 'true', 'resuming is a busy state');

  for (const [code, message] of Object.entries(ZH.errors)) {
    await page.evaluate(code => publish({state: 'yielded', can_resume: true, error_code: code}), code);
    const error = group.locator('.media-output-handoff-error');
    assert.equal(await error.isVisible(), true, `${code} is visible, not hidden in the help bubble`);
    assert.equal(await error.innerText(), message);
    assert.equal(await group.locator('.media-output-handoff-status').innerText(), ZH.yielded, 'playback stays paused');
    const rescan = group.locator('.media-output-rescan');
    assert.equal(await rescan.isVisible(), code === 'purek_authorization', `${code} rescan entry`);
  }
  await page.evaluate(() => publish({state: 'yielded', can_resume: true, error_code: 'purek_authorization'}));
  await group.locator('.media-output-rescan').click();
  await page.locator('#purek-modal').waitFor({state: 'visible'});
  assert.equal(await page.locator('#purek-modal').isVisible(), true, 'rescan opens the device management dialog');
});

test('PUREK-YIELD Host maps request errors and reports the refresh result', {skip, timeout: 180000}, async t => {
  const {page, mock} = await open(t, 'host');
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  await tools(page);
  const yieldButton = card(page).locator('.media-output-yield');
  const toast = page.locator('#app-toast');
  // stale: «refreshed» only once a newer binding was actually accepted; an
  // unreachable state or an unaccepted snapshot says it could not refresh.
  for (const [status, code, message, refresh] of [[409, 'cast_handoff_stale', ZH.requests.cast_handoff_stale, 'publishes'],
    [409, 'cast_handoff_stale', ZH.requests.stale_failed, 'fails'], [409, 'cast_handoff_stale', ZH.requests.stale_failed, 'unaccepted'],
    [409, 'cast_handoff_busy', ZH.requests.cast_handoff_busy], [409, 'cast_yielded', ZH.requests.cast_yielded], [403, 'forbidden', ZH.requests.forbidden]]) {
    const before = await page.evaluate(() => window.refetched);
    await page.evaluate(refresh => { window.refetchFails = refresh === 'fails'; window.refetchPublishes = refresh === 'publishes'; }, refresh || '');
    // A fresh toast per attempt, so an earlier identical message cannot pass.
    await page.evaluate(() => { document.getElementById('app-toast').textContent = ''; });
    mock.fail = {status, code};
    await yieldButton.click();
    await toastIs(page, message);
    assert.equal(await toast.innerText(), message, code);
    await busyFree(page);
    await labelsRestored(page);
    assert.equal(await yieldButton.isEnabled(), true, `${code} restores the action`);
    assert.equal(await page.evaluate(() => window.refetched) > before, code === 'cast_handoff_stale', `${code} refresh`);
  }
  // Resume can refuse at once when the program is no longer ready.
  await page.evaluate(() => { window.refetchFails = false; window.refetchPublishes = false; publish({state: 'yielded', can_resume: true}); });
  mock.fail = {status: 409, code: 'cast_no_media'};
  await card(page).locator('.media-output-resume').click();
  await toastIs(page, ZH.errors.cast_no_media);
  await busyFree(page);
  await labelsRestored(page);
});

test('PUREK-YIELD localized Host labels', {skip, timeout: 180000}, async t => {
  const {page} = await open(t, 'host');
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  await openHostDeviceTools(page);
  const group = card(page);
  for (const [language, text] of Object.entries(LOCALES)) {
    await page.evaluate(language => setLanguage(language), language);
    await page.evaluate(() => publish({state: 'active', can_yield: true}));
    assert.equal(await group.locator('.media-output-yield').innerText(), text.yield, language);
    await page.evaluate(() => publish({state: 'yielded', can_resume: true}));
    assert.equal(await group.locator('.media-output-resume').innerText(), text.resume, language);
    assert.equal(await group.locator('.media-output-handoff-status').innerText(), text.yielded, language);
    await page.evaluate(() => publish({state: 'foreign', can_yield: true, can_resume: true}));
    assert.equal(await group.locator('.media-output-handoff-status').innerText(), text.foreign, language);
    assert.equal(await group.locator('.media-output-yield').innerText(), text.yield, language);
  }
});

test('PUREK-YIELD absent handoff field leaves the group unchanged', {skip, timeout: 180000}, async t => {
  const {page} = await open(t, 'host');
  await page.evaluate(() => publish(undefined));
  await openHostDeviceTools(page);
  const group = card(page);
  assert.equal(await group.locator('.media-output-handoff').isVisible(), false);
  assert.equal(await group.locator('.media-output-yield').isVisible(), false);
  assert.equal(await group.locator('.media-output-toggle').isEnabled(), true);
});

test('PUREK-YIELD Host delay and key shift are held with playback, and desktop Disconnect still works', {skip, timeout: 180000}, async t => {
  const {page, mock} = await open(t, 'host');
  const dsp = () => page.evaluate(() => [...elements.keyShiftPanel.querySelectorAll('input,button:not(.cache-advanced-info-button)'),
    elements.avOffsetInput, ...elements.avSyncPanel.querySelectorAll('button[data-step]')].map(node => node.disabled));
  await page.evaluate(() => publish({state: 'active', can_yield: true}));
  assert.ok((await dsp()).some(disabled => !disabled), 'baseline: L1 delay and key shift are adjustable');
  for (const handoff of [{state: 'yielded', can_resume: true}, {state: 'foreign', can_yield: true, can_resume: true}, {state: 'resuming'}]) {
    await page.evaluate(handoff => publish(handoff), handoff);
    assert.ok((await dsp()).every(Boolean), `${handoff.state} holds delay and key shift`);
    await page.evaluate(() => { void setLocalPlayerKeyShift(2); void dispatchAvDelayAction({type: 'adjust', delta_ms: 50}); });
    await page.waitForTimeout(200);
    assert.deepEqual(mock.others, [], `${handoff.state} sends no playback parameter`);
  }
  // Disconnect stays an explicit, working action.
  await page.evaluate(() => publish({state: 'yielded', can_resume: true}));
  await tools(page);
  const disconnect = page.locator('#purek-open');
  assert.equal(await disconnect.innerText(), await page.evaluate(() => t('purek.disconnect')));
  await disconnect.click();
  await page.waitForTimeout(200);
  assert.deepEqual(mock.others.map(call => call.path), ['/api/cast/disconnect']);
});

test('PUREK-YIELD Host drops queued delay and key-shift writes once the room holds playback', {skip, timeout: 180000}, async t => {
  const {page, mock} = await open(t, 'host');
  for (const resumeBeforeRelease of [false, true]) {
    mock.others.length = 0;
    await page.evaluate(() => publish({state: 'active', can_yield: true}));
    let release; mock.controlGate = new Promise(resolve => { release = resolve; });
    // The first write is in flight; the next two wait in the shared queue.
    await page.evaluate(() => { void setLocalPlayerKeyShift(1); });
    for (let i = 0; i < 200 && !mock.others.length; i++) await new Promise(resolve => setTimeout(resolve, 25));
    assert.deepEqual(mock.others.map(call => call.path), ['/api/player/key-shift']);
    await page.evaluate(() => { void setLocalPlayerKeyShift(2); void dispatchAvDelayAction({type: 'adjust', delta_ms: 50}); });
    await page.waitForTimeout(100);
    await page.evaluate(() => publish({state: 'foreign', can_yield: true, can_resume: true}));
    if (resumeBeforeRelease) await page.evaluate(() => publish({state: 'active', can_yield: true}));
    release(); mock.controlGate = null;
    await page.waitForTimeout(500);
    assert.deepEqual(mock.others.map(call => call.path), ['/api/player/key-shift'], `${resumeBeforeRelease ? 'after resume' : 'while held'}: queued writes never leave`);
    const leftovers = await page.evaluate(() => ({pending: state.pendingPlayerKeyShift, queue: state.playerSettingsWrites.length,
      busy: [...elements.keyShiftPanel.querySelectorAll('[aria-busy="true"]'), ...elements.avSyncPanel.querySelectorAll('[aria-busy="true"]')].length,
      saving: Boolean(state.avOffsetSaving), input: elements.keyShiftInput.value}));
    assert.deepEqual(leftovers, {pending: null, queue: 0, busy: 0, saving: false, input: '0'}, 'waiters, optimistic pitch and busy marks are released');
  }
});

test('PUREK-YIELD phone management dialog: 44px handoff targets in three languages, and Disconnect', {skip, timeout: 180000}, async t => {
  const {page, mock} = await open(t, 'host', {phone: true});
  await page.evaluate(() => publish({state: 'foreign', can_yield: true, can_resume: true}));
  await openHostDeviceTools(page);
  // My keeps the settings entry at the touch size too.
  for (const node of await card(page).locator('.media-output-handoff-actions > button:visible').all())
    assert.equal(Math.round((await node.boundingBox()).height), 44, 'My handoff action');
  await page.locator('#purek-open').click();
  await page.locator('#purek-modal').waitFor({state: 'visible'});
  const group = room(page);
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => setLanguage(language), language);
    await page.evaluate(() => publish({state: 'foreign', can_yield: true, can_resume: true}));
    await group.locator('.media-output-yield').scrollIntoViewIfNeeded();
    const boxes = await group.locator('.media-output-handoff-actions > button:visible').evaluateAll(nodes => nodes.map(node => {
      const r = node.getBoundingClientRect(), card = node.closest('.purek-card') || document.documentElement, c = card.getBoundingClientRect();
      return {height: r.height, inside: r.left >= c.left - 0.5 && r.right <= c.right + 0.5, label: node.textContent};
    }));
    assert.equal(boxes.length, 2, `${language} both choices`);
    for (const box of boxes) {
      assert.equal(Math.round(box.height), 44, `${language} ${box.label} 44px`);
      assert.equal(box.inside, true, `${language} ${box.label} stays inside the dialog`);
    }
  }
  await page.evaluate(() => setLanguage('zh'));
  const disconnect = page.locator('#purek-submit');
  assert.equal(await disconnect.innerText(), await page.evaluate(() => t('purek.disconnect')));
  await disconnect.click();
  await page.waitForTimeout(200);
  assert.deepEqual(mock.others.map(call => call.path), ['/api/cast/disconnect']);
});

test('PUREK-YIELD Remote shows the state read-only and offers no playback, delay or key-shift control while held', {skip, timeout: 180000}, async t => {
  const {page, mock} = await open(t, 'remote');
  const group = page.locator('[data-media-output="remote"]');
  const next = page.locator('#player-control-panel [data-control-action="next-track"]');
  const dsp = () => page.evaluate(() => [...document.querySelectorAll('#remote-key-shift-panel button:not(.remote-info-button), #remote-key-shift-input, #remote-av-sync-panel button[data-av-step], #remote-av-offset-input')]
    .map(node => node.disabled));
  await page.evaluate(() => publish({state: 'active'}));
  assert.equal(await next.isEnabled(), true, 'baseline: Next is available while bilikara plays');
  assert.ok((await dsp()).some(disabled => !disabled), 'baseline: delay and key shift are adjustable');
  for (const [handoff, label] of [[{state: 'yielded'}, ZH.yielded], [{state: 'foreign'}, ZH.foreign]]) {
    await page.evaluate(handoff => publish(handoff), handoff);
    assert.equal(await group.locator('.media-output-handoff-status').textContent(), label);
    assert.equal(await group.locator('.media-output-handoff').evaluate(n => n.hidden), false);
    assert.equal(await group.locator('.media-output-yield, .media-output-resume, .media-output-rescan').count(), 0, 'Remote has no handoff actions');
    assert.equal(await page.evaluate(() => [...document.querySelectorAll('#player-control-panel button[data-control-action], #playback-sheet-seek')]
      .every(node => node.disabled)), true, 'no playback control is available');
    assert.ok((await dsp()).every(Boolean), `${handoff.state} holds delay and key shift`);
    // Late or keyboard-driven writes are refused before they reach the Host.
    await page.evaluate(() => { void setRemoteKeyShift(3); void dispatchRemoteAvDelayAction({type: 'adjust', delta_ms: 50}); void sendPlayerNext(); });
  }
  // Busy states show nothing extra on Remote, and do not offer controls either.
  await page.evaluate(() => publish({state: 'resuming'}));
  assert.equal(await next.isDisabled(), true);
  await page.waitForTimeout(200);
  assert.deepEqual(mock.posts, []);
  assert.deepEqual(mock.others, [], 'no playback, delay or key-shift request left the Remote');
  await page.evaluate(() => publish({state: 'active'}));
  assert.equal(await group.locator('.media-output-handoff').evaluate(n => n.hidden), true);
  assert.equal(await next.isEnabled(), true);
  assert.ok((await dsp()).some(disabled => !disabled));
  // A write that races the hold gets Rust's 409 cast_yielded: say why.
  for (const control of ['#remote-key-shift-inc-button', '#remote-av-sync-panel button[data-av-step]']) {
    await page.evaluate(() => { document.getElementById('remote-toast-message').textContent = ''; });
    await page.locator(control).first().dispatchEvent('click');
    await page.waitForFunction(message => document.getElementById('remote-toast-message').textContent === message, ZH.requests.cast_yielded);
  }
  assert.deepEqual(mock.others.map(call => call.path), ['/api/player/key-shift', '/api/player/av-delay-action']);
});
