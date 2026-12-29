// Pure K "yield to the room / resume bilikara" against the real Rust Host.
// Every room_handoff, handoff_binding and /api/cast/yield|resume result comes
// from the native Host and its cast worker; the test only steers an
// independent KTV receiver (foreign media, unanswered checks). Frontend-only
// orderings that Rust cannot produce on demand (a reply racing its snapshot,
// no progress for 15 s, stale/busy/403 mapping) are covered separately in
// cast_handoff_ui_frontend_browser.test.mjs.
import assert from 'node:assert/strict';
import test, {after, before} from 'node:test';
import {chromium} from 'playwright';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {waitFor} from './native_host_support.mjs';
import {openCastMenu} from './browser/host_tool_navigation.mjs';
import {connectRoom, handoffState, mediaFixtures, receiver, skip, startHost, waitHandoff} from './cast_real_host_support.mjs';

const ZH = {yield: '让给房台', resume: '继续 bilikara', yielded: '已让给房台', foreign: '检测到其他媒体，已暂停', resuming: '正在继续 bilikara…'};
// Playback and cast writes; a Disconnect must be the only one it sends.
const CONTROL_PATHS = ['/api/player/output', '/api/player/control', '/api/player/next', '/api/player/key-shift', '/api/player/av-delay-action',
  '/api/player/restart', '/api/player/audio-variant', '/api/cast/disconnect'];
const LOCALES = {
  en: {yield: 'Yield to receiver', resume: 'Resume bilikara', yielded: 'Yielded to the receiver', foreign: 'Other media detected; paused'},
  ja: {yield: '受信機に譲る', resume: 'bilikara を再開', yielded: '受信機に譲りました', foreign: 'ほかのメディアを検出したため、一時停止しました'},
};
let alpha, media;
before(async () => {
  if (skip) return;
  alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  media = await mediaFixtures();
}, {timeout: 300000});
after(() => media?.remove());

// A real browser page; snapshots arrive through the real event stream.
async function open(t, host, role, {phone = false} = {}) {
  const browser = await chromium.launch({headless: true, args: ['--autoplay-policy=no-user-gesture-required']});
  t.after(() => browser.close());
  const viewport = role === 'remote' ? {width: 390, height: 844} : phone ? {width: 360, height: 740} : {width: 1280, height: 800};
  const context = await browser.newContext({reducedMotion: 'reduce', viewport, hasTouch: phone});
  if (role === 'host') await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  // Network record of every playback or cast write that leaves the page.
  const posts = [];
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (route.request().method() === 'POST' && /^\/api\/(player|cast)\//.test(url.pathname) && url.pathname !== '/api/player/status')
      posts.push({path: url.pathname, body: route.request().postDataJSON()});
    if (role === 'host' && !phone && ['/', '/index.html'].includes(url.pathname)) {
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
    }
    return route.continue();
  });
  const view = await context.newPage(), errors = [];
  view.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await view.goto(host.base + (role === 'remote' ? '/remote' : ''));
  await view.waitForFunction(() => typeof state !== 'undefined' && state.data?.current_item);
  if (role === 'remote') {
    await view.waitForFunction(() => !state.remoteIdentityChecking);
    await view.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Alice', claim: true})));
    await view.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  await view.evaluate(() => setLanguage('zh'));
  return {view, posts};
}
const card = view => view.locator('#cast-settings');
const room = view => view.locator('[data-media-output="room"]');
const until = (view, predicate, label, argument) => view.waitForFunction(predicate, argument, {timeout: 30000})
  .catch(error => { throw new Error(`${label}: ${error.message}`); });
const statusIs = (view, root, text) => until(view, ([root, text]) => document.querySelector(`[data-media-output="${root}"] .media-output-handoff-status`)?.textContent === text,
  `${root} shows ${text}`, [root, text]);
// A stable state: the action finished and no output group keeps a busy mark.
const busyFree = view => view.waitForFunction(() => !BilikaraMediaOutput.busy() && !document.querySelector('[data-media-output] [aria-busy="true"]'));
async function labelsRestored(view) {
  for (const root of ['settings', 'room']) {
    const labels = await view.evaluate(root => [...document.querySelectorAll(`[data-media-output="${root}"] .media-output-yield, [data-media-output="${root}"] .media-output-resume`)]
      .map(node => [node.classList.contains('media-output-yield') ? 'yield' : 'resume', node.textContent, node.getAttribute('aria-busy')]), root);
    for (const [kind, label, busy] of labels) {
      assert.equal(busy, null, `${root} ${kind} keeps no busy mark`);
      assert.equal(label, ZH[kind], `${root} ${kind} label restored`);
    }
  }
}
const playbackControls = view => view.evaluate(() => [elements.presentationHostPlay, elements.presentationHostBack, elements.presentationHostForward,
  elements.presentationHostProgress, elements.presentationHostNext, elements.nextButton].map(node => node.disabled));
const dspControls = view => view.evaluate(() => [...elements.keyShiftPanel.querySelectorAll('input,button:not(.cache-advanced-info-button)'),
  elements.avOffsetInput, ...elements.avSyncPanel.querySelectorAll('button[data-step]')].map(node => node.disabled));
const handoffPosts = posts => posts.filter(post => ['/api/cast/yield', '/api/cast/resume'].includes(post.path));
const controlPaths = posts => posts.filter(post => CONTROL_PATHS.includes(post.path)).map(post => post.path);
// While held, Host pitch and delay are disabled and direct calls send nothing.
async function parametersHeld(view, posts, label) {
  assert.ok((await dspControls(view)).every(Boolean), `${label}: delay and key shift are disabled`);
  const before = posts.length;
  await view.evaluate(() => { void setLocalPlayerKeyShift(2); void dispatchAvDelayAction({type: 'adjust', delta_ms: 50}); });
  await view.waitForTimeout(300);
  assert.deepEqual(posts.slice(before), [], `${label}: no parameter write leaves the Host`);
}
// Click Disconnect and require exactly one disconnect, Rust idle and no handoff.
async function disconnects(view, host, posts, button) {
  const before = posts.length;
  assert.equal(await button.innerText(), await view.evaluate(() => t('cast.disconnect')));
  // Ending the connection wears the danger tint, in the menu and in the row.
  await button.evaluate(node => Promise.all(node.getAnimations().map(motion => motion.finished)));
  const [shown, danger] = await button.evaluate(node => {
    const probe = document.createElement('i');probe.style.cssText = 'background:var(--danger-btn-bg);color:var(--danger-btn-color,var(--red))';
    node.parentElement.append(probe);
    const colors = [node, probe].map(part => {const css = getComputedStyle(part);return [css.backgroundColor, css.color];});
    probe.remove();return colors;
  });
  assert.deepEqual(shown, danger, 'the danger tint');
  await button.click();
  await waitFor(async () => { const s = await host.api('/api/state'); return s.cast.phase === 'idle' && !s.cast.busy && !s.media_output.room_handoff; }, 'Rust disconnects the held room', 20000);
  assert.deepEqual(controlPaths(posts.slice(before)), ['/api/cast/disconnect'], 'Disconnect sends exactly one disconnect');
  assert.equal(await handoffState(host), undefined, 'no handoff without a room');
}
const binding = view => view.evaluate(() => structuredClone(state.data.cast.handoff_binding));

test('CAST-HANDOFF real Host: yield, held controls, read-only Remote, then resume', {skip, timeout: 240000}, async t => {
  const tv = await receiver(t), host = await startHost(t, alpha, media);
  t.after(() => tv.verify());
  const {view, posts} = await open(t, host, 'host');
  // Without a room the field is absent and the group is unchanged.
  await openCastMenu(view);
  assert.equal(await handoffState(host), undefined);
  assert.equal(await card(view).locator('.media-output-handoff').isVisible(), false);
  const remote = await open(t, host, 'remote');

  await connectRoom(host, tv);
  await until(view, () => state.data.media_output?.room_handoff?.state === 'active' && state.data.media_output.room_handoff.can_yield, 'Host sees an active room');
  await view.locator('#cast-settings').scrollIntoViewIfNeeded();
  const group = card(view), yieldButton = group.locator('.media-output-yield'), resume = group.locator('.media-output-resume');
  assert.equal(await yieldButton.isVisible(), true, 'an explicit Yield action lives in the Host cast group');
  assert.equal(await yieldButton.innerText(), ZH.yield);
  assert.equal(await group.locator('.media-output-toggle').isChecked(), true);
  assert.equal(await group.locator('.media-output-toggle').isEnabled(), true);
  assert.equal(await yieldButton.evaluate(n => n.closest('label')), null, 'Yield is never part of the DLNA label');
  assert.ok((await dspControls(view)).some(disabled => !disabled), 'baseline: L1 delay and key shift are adjustable while active');
  for (const [language, text] of Object.entries(LOCALES)) {
    await view.evaluate(language => setLanguage(language), language);
    assert.equal(await yieldButton.innerText(), text.yield, `${language} active`);
  }
  await view.evaluate(() => setLanguage('zh'));
  await until(remote.view, () => state.data.media_output?.room_handoff?.state === 'active', 'Remote sees the room');
  assert.deepEqual(await remote.view.evaluate(() => state.data.media_output.room_handoff), {state: 'active', can_yield: false, can_resume: false, error_code: null},
    'Remote receives a read-only projection');

  // Yield: the binding is the Host snapshot's, unchanged; both entries share the guard.
  const sent = await binding(view);
  assert.deepEqual(sent, (await host.api('/api/state')).cast.handoff_binding);
  await yieldButton.click();
  assert.equal(await yieldButton.isDisabled(), true, 'disabled immediately');
  await yieldButton.dispatchEvent('click');
  await room(view).locator('.media-output-yield').dispatchEvent('click');
  await waitHandoff(host, h => h.state === 'yielded', 'Rust parks the room as yielded');
  assert.deepEqual(handoffPosts(posts), [{path: '/api/cast/yield', body: sent}], 'one POST with the unchanged binding');
  await statusIs(view, 'settings', ZH.yielded);
  await busyFree(view);
  await labelsRestored(view);
  assert.equal(await yieldButton.isVisible(), false);
  assert.equal(await resume.isEnabled(), true);
  assert.equal(await group.locator('.media-output-toggle').isDisabled(), true, 'the DLNA switch is disabled while yielded');
  assert.ok((await playbackControls(view)).every(Boolean), 'ordinary playback controls are disabled');
  assert.ok((await dspControls(view)).every(Boolean), 'delay and key shift are held too');
  const before = posts.length;
  await view.evaluate(() => { void requestNextTrack().catch(() => {}); void setLocalPlayerKeyShift(2); void dispatchAvDelayAction({type: 'adjust', delta_ms: 50}); });
  await view.waitForTimeout(300);
  assert.deepEqual(posts.slice(before), [], 'no playback command leaves a held Host');
  // Disconnect stays reachable, in the dialog that this opens.
  assert.equal(await view.locator('#cast-open').isEnabled(), true);
  assert.equal(await view.locator('#cast-open').innerText(), await view.evaluate(() => t('cast.menuManage')));

  // Remote: the state only, no handoff action and no playback control.
  await statusIs(remote.view, 'remote', ZH.yielded);
  assert.equal(await remote.view.locator('[data-media-output="remote"] .media-output-yield, [data-media-output="remote"] .media-output-resume').count(), 0);
  assert.ok(await remote.view.evaluate(() => [...document.querySelectorAll('#player-control-panel button[data-control-action], #playback-sheet-seek, #remote-key-shift-panel button:not(.remote-info-button), #remote-av-sync-panel button[data-av-step]')]
    .every(node => node.disabled)), 'Remote offers no playback, delay or key-shift control');
  assert.deepEqual(remote.posts, []);

  // Localized labels from the real snapshot.
  for (const [language, text] of Object.entries(LOCALES)) {
    await view.evaluate(language => setLanguage(language), language);
    assert.equal(await resume.innerText(), text.resume, language);
    assert.equal(await group.locator('.media-output-handoff-status').innerText(), text.yielded, language);
  }
  await view.evaluate(() => setLanguage('zh'));

  // Resume: hold the room's answers so the real resuming state can be seen,
  // then Rust restarts the program on the receiver and returns to active.
  const resumeBinding = await binding(view);
  assert.notDeepEqual(resumeBinding, sent, 'the yield advanced the binding');
  let openRoom; tv.gate = new Promise(resolve => { openRoom = resolve; });
  const actionsBefore = tv.actions.length;
  await resume.click();
  await waitHandoff(host, h => h.state === 'resuming', 'Rust is resuming');
  await statusIs(view, 'settings', ZH.resuming);
  await until(view, () => !BilikaraMediaOutput.busy() && document.querySelector('#cast-settings .media-output-resume')?.getAttribute('aria-busy') === 'true',
    'resuming itself stays busy after the request settles');
  assert.equal(await resume.isDisabled(), true);
  assert.ok((await playbackControls(view)).every(Boolean), 'resuming: playback controls stay disabled');
  await parametersHeld(view, posts, 'resuming');
  tv.gate = null; openRoom();
  await waitHandoff(host, h => h.state === 'active' && h.can_yield, 'Rust resumes bilikara', 40000);
  assert.deepEqual(handoffPosts(posts).at(-1), {path: '/api/cast/resume', body: resumeBinding});
  // The receiver really starts again: a new URI and Play after the resume.
  const after = tv.actions.slice(actionsBefore), setUri = after.indexOf('SetAVTransportURI');
  assert.ok(setUri >= 0 && after.indexOf('Play', setUri) > setUri, `new SetAVTransportURI then Play after Resume (${after.join(',')})`);
  await waitFor(() => tv.transport === 'PLAYING' && tv.foreign === null, 'the receiver ends up playing bilikara, with no foreign media');
  // The page follows by snapshots: an earlier one is already active, but its output still starts.
  await until(view, () => state.data.media_output.room_handoff?.state === 'active' && state.data.media_output.room_handoff.can_yield, 'Host back to active');
  await busyFree(view);
  await labelsRestored(view);
  const canYield = await yieldButton.isEnabled();
  assert.equal(canYield, true, JSON.stringify(await view.evaluate(() => {
    const {status, busy, last_error, room_handoff} = state.data.media_output;
    return {status, busy, last_error, room_handoff};
  })));
  assert.equal(await group.locator('.media-output-toggle').isEnabled(), true);
  assert.equal(await view.evaluate(() => elements.nextButton.disabled), false);
  await until(remote.view, () => document.querySelector('[data-media-output="remote"] .media-output-handoff')?.hidden === true, 'Remote clears the state');
});

test('CAST-HANDOFF real Host: foreign media pauses with both choices; a failed resume stays paused; yield from foreign', {skip, timeout: 240000}, async t => {
  const tv = await receiver(t), host = await startHost(t, alpha, media);
  t.after(() => tv.verify());
  const {view, posts} = await open(t, host, 'host');
  await openCastMenu(view);
  await connectRoom(host, tv);
  await view.locator('#cast-settings').scrollIntoViewIfNeeded();
  const group = card(view), yieldButton = group.locator('.media-output-yield'), resume = group.locator('.media-output-resume');
  const remote = await open(t, host, 'remote');

  // The room starts its own media: a protective pause, never a yield.
  tv.playForeign();
  await waitHandoff(host, h => h.state === 'foreign', 'Rust detects foreign media', 30000);
  await statusIs(view, 'settings', ZH.foreign);
  await busyFree(view);
  const real = await handoffState(host);
  assert.equal(real.can_yield, true);
  assert.equal(await yieldButton.isVisible(), true, 'foreign offers Yield');
  assert.equal(await resume.isVisible(), true, 'foreign offers Resume');
  assert.equal(await yieldButton.isEnabled(), true);
  assert.equal(await resume.isEnabled(), real.can_resume);
  assert.equal(await group.locator('.media-output-toggle').isDisabled(), true);
  assert.deepEqual(handoffPosts(posts), [], 'foreign never yields by itself');
  assert.ok((await playbackControls(view)).every(Boolean), 'foreign: playback controls are disabled');
  await parametersHeld(view, posts, 'foreign');
  await statusIs(remote.view, 'remote', ZH.foreign);
  for (const [language, text] of Object.entries(LOCALES)) {
    await view.evaluate(language => setLanguage(language), language);
    assert.equal(await group.locator('.media-output-handoff-status').innerText(), text.foreign, language);
    assert.equal(await yieldButton.innerText(), text.yield, language);
  }
  await view.evaluate(() => setLanguage('zh'));

  // Resume while the receiver does not answer: Rust reports the failure and
  // playback stays paused; the action settles without a stale busy mark.
  await waitHandoff(host, h => h.can_resume, 'resume available');
  await until(view, () => !document.querySelector('#cast-settings .media-output-resume')?.disabled, 'Resume enabled');
  tv.refuse = true;
  await resume.click();
  const failed = await waitHandoff(host, h => h.error_code && h.state !== 'resuming', 'Rust reports the failed resume', 40000);
  assert.equal(failed.error_code, 'cast_network');
  assert.equal(failed.state, 'foreign', 'a failed resume keeps the protective pause');
  await until(view, () => document.querySelector('#cast-settings .media-output-handoff-error')?.textContent === t('cast.handoff.error.cast_network'), 'failure reason');
  await busyFree(view);
  await labelsRestored(view);
  assert.equal(await group.locator('.media-output-handoff-status').innerText(), ZH.foreign, 'playback stays paused');
  tv.refuse = false;

  // Confirming the yield turns the protective pause into a yield.
  await waitHandoff(host, h => h.can_yield, 'yield available');
  const sent = await binding(view);
  await yieldButton.click();
  await waitHandoff(host, h => h.state === 'yielded', 'Rust records the explicit yield');
  assert.deepEqual(handoffPosts(posts).at(-1), {path: '/api/cast/yield', body: sent});
  await statusIs(view, 'settings', ZH.yielded);
  await statusIs(remote.view, 'remote', ZH.yielded);
  await busyFree(view);
  await labelsRestored(view);
  // Disconnect still works while held.
  await view.locator('#cast-settings').scrollIntoViewIfNeeded();
  await view.locator('#cast-open').click();
  await view.locator('#cast-modal').waitFor({state: 'visible'});
  await disconnects(view, host, posts, view.locator('#cast-modal button:visible', {hasText: await view.evaluate(() => t('cast.disconnect'))}));
});

test('CAST-HANDOFF real Host: keyboard focus follows the replacing action', {skip, timeout: 240000}, async t => {
  const tv = await receiver(t), host = await startHost(t, alpha, media);
  t.after(() => tv.verify());
  const {view} = await open(t, host, 'host');
  await openCastMenu(view);
  await connectRoom(host, tv);
  await view.locator('#cast-settings').scrollIntoViewIfNeeded();
  const group = card(view);
  await until(view, () => state.data.media_output?.room_handoff?.can_yield, 'yieldable');
  await group.locator('.media-output-yield').focus();
  await view.keyboard.press('Enter');
  await waitHandoff(host, h => h.state === 'yielded' && h.can_resume, 'yielded');
  await until(view, () => document.activeElement?.classList.contains('media-output-resume')
    && document.activeElement.closest('[data-media-output]').dataset.mediaOutput === 'settings', 'focus moves to Resume');
  await view.keyboard.press('Enter');
  await waitHandoff(host, h => h.state === 'active' && h.can_yield, 'active', 40000);
  await until(view, () => document.activeElement?.classList.contains('media-output-yield'), 'focus moves back to Yield');
  // A deliberate move elsewhere is never pulled back.
  await view.locator('#cast-open').focus();
  await group.locator('.media-output-yield').evaluate(node => node.click());
  await waitHandoff(host, h => h.state === 'yielded', 'yielded again');
  await busyFree(view);
  assert.equal(await view.evaluate(() => document.activeElement?.id), 'cast-open');
});

test('CAST-HANDOFF real Host: queued delay and key-shift writes never leave once the room holds playback', {skip, timeout: 300000}, async t => {
  const tv = await receiver(t), host = await startHost(t, alpha, media);
  t.after(() => tv.verify());
  const {view, posts} = await open(t, host, 'host');
  await openCastMenu(view);
  await connectRoom(host, tv);
  await until(view, () => state.data.media_output?.room_handoff?.state === 'active', 'active');
  const writes = from => posts.slice(from).filter(post => ['/api/player/key-shift', '/api/player/av-delay-action'].includes(post.path)).map(post => post.path);
  // Hold the first write in the browser so the next two wait in the shared queue.
  // A page route runs before the context's recorder, so it records the write itself.
  let gate = null;
  await view.route('**/api/player/key-shift', async route => { posts.push({path: '/api/player/key-shift', body: route.request().postDataJSON()}); await gate; await route.continue(); });
  const resumeNow = async () => {
    await waitHandoff(host, h => h.can_resume, 'resume available');
    await until(view, () => !document.querySelector('#cast-settings .media-output-resume')?.disabled, 'Resume enabled');
    await view.locator('#cast-settings .media-output-resume').evaluate(node => node.click());
    await waitHandoff(host, h => h.state === 'active', 'resumed', 40000);
    await until(view, () => state.data.media_output?.room_handoff?.state === 'active', 'page back to active');
  };
  for (const releaseAfterResume of [false, true]) {
    const label = releaseAfterResume ? 'released after Resume' : 'released while held';
    const from = posts.length;
    let release; gate = new Promise(resolve => { release = resolve; });
    await view.evaluate(() => { void setLocalPlayerKeyShift(Number(state.data.player_settings?.key_shift || 0) + 1); });
    await waitFor(() => writes(from).length === 1, `${label}: first write in flight`);
    await view.evaluate(() => { void setLocalPlayerKeyShift(5); void dispatchAvDelayAction({type: 'adjust', delta_ms: 50}); });
    await until(view, () => state.playerSettingsWrites.length === 2, `${label}: two writes queued`);
    // The room starts its own media while the writes wait.
    tv.playForeign();
    await until(view, () => state.data.media_output?.room_handoff?.state === 'foreign', `${label}: foreign observed by the page`);
    if (releaseAfterResume) await resumeNow();
    release();
    await until(view, () => !state.playerSettingsWriteActive && !state.playerSettingsWrites.length && !state.avOffsetSaving, `${label}: queue drained`);
    assert.deepEqual(writes(from), ['/api/player/key-shift'], `${label}: writes queued before the hold never leave`);
    // The page rolls back to the Host's own key shift: nothing optimistic remains.
    const authoritative = (await host.api('/api/state')).player_settings.key_shift;
    const leftovers = await view.evaluate(() => ({pending: state.pendingPlayerKeyShift, input: elements.keyShiftInput.value, page: state.data.player_settings.key_shift,
      busy: [...elements.keyShiftPanel.querySelectorAll('[aria-busy="true"]'), ...elements.avSyncPanel.querySelectorAll('[aria-busy="true"]')].length}));
    assert.deepEqual(leftovers, {pending: null, input: String(authoritative), page: authoritative, busy: 0}, `${label}: waiters, optimistic pitch and busy marks are released`);
    if (!releaseAfterResume) {
      // Rust refused the in-flight write during the hold, so nothing changed.
      assert.equal(authoritative, 0, 'the held Host kept its key shift');
      await resumeNow();
    }
  }
});

test('CAST-HANDOFF real Host phone: 44px handoff targets in the management dialog, and Disconnect', {skip, timeout: 240000}, async t => {
  const tv = await receiver(t), host = await startHost(t, alpha, media);
  t.after(() => tv.verify());
  const {view, posts} = await open(t, host, 'host', {phone: true});
  await connectRoom(host, tv);
  tv.playForeign();
  await waitHandoff(host, h => h.state === 'foreign' && h.can_yield && h.can_resume, 'foreign with both choices', 30000);
  await openCastMenu(view);
  await until(view, () => state.data.media_output?.room_handoff?.can_resume, 'page has both choices');
  for (const node of await card(view).locator('.media-output-handoff-actions > button:visible').all())
    assert.deepEqual(await node.evaluate(n => [Math.round(n.getBoundingClientRect().height), getComputedStyle(n, '::after').height]), [32, '44px'], 'My handoff action');
  await view.locator('#cast-open').click();
  await view.locator('#cast-modal').waitFor({state: 'visible'});
  for (const language of ['zh', 'en', 'ja']) {
    await view.evaluate(language => setLanguage(language), language);
    await room(view).locator('.media-output-yield').scrollIntoViewIfNeeded();
    const boxes = await room(view).locator('.media-output-handoff-actions > button:visible').evaluateAll(nodes => nodes.map(node => {
      const r = node.getBoundingClientRect(), c = (node.closest('.cast-card') || document.documentElement).getBoundingClientRect();
      return {height: r.height, target: getComputedStyle(node, '::after').height, inside: r.left >= c.left - 0.5 && r.right <= c.right + 0.5, label: node.textContent};
    }));
    assert.equal(boxes.length, 2, `${language} both choices`);
    for (const box of boxes) {
      assert.deepEqual([Math.round(box.height), box.target], [32, '44px'], `${language} ${box.label} 32px shape, 44px target`);
      assert.equal(box.inside, true, `${language} ${box.label} stays inside the dialog`);
    }
  }
  await view.evaluate(() => setLanguage('zh'));
  // The dialog's Disconnect.
  await disconnects(view, host, posts, view.locator('#cast-modal [data-cast-connect]'));
});
