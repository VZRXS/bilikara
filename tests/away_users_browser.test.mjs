// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Marking somebody as away, by the tool of the Host and by the button of the
// person's own phone, against a real Host. The order of the queue itself is
// tested in rust-runtime (session_user_tests.rs).
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeHost} from './native_runtime_artifacts.mjs';
import {outputTransportFixture} from './media_output_transport_support.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const binary = process.env.BILIKARA_TEST_NATIVE_HOST_BINARY;
const skip = process.platform !== 'linux' && !binary && 'Set BILIKARA_TEST_NATIVE_HOST_BINARY outside Linux';
const NAMES = ['小林', '阿哲', 'Momo'];
let executable;
before(async () => { if (!skip) executable = binary || await buildNativeHost(); }, {timeout: 300000});

async function start(t, engine) {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Away users '));
  const session = {};
  t.after(async () => {
    try { await session.browser?.close(); } finally {
      try { await session.host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  session.host = await RunningHost.start(executable, home,
    ['--headless', '--port', '0', '--data-dir', path.join(home, 'data'), '--static-dir', path.join(root, 'static')],
    isolatedEnvironment(home), false);
  for (const name of NAMES) await session.host.api('/api/session-users/add', {name});
  session.browser = await engine.launch({headless: true});
  return session;
}

async function open(t, {host, browser}, kind, width = 390) {
  const remote = kind === true, phone = kind === 'phone';
  const context = await browser.newContext(remote || phone
    ? {viewport: {width, height: 844}, hasTouch: true, reducedMotion: 'reduce'}
    : {viewport: {width: 1280, height: 800}, reducedMotion: 'reduce'});
  if (!remote) await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  if (phone) {
    await context.addInitScript(() => {
      window.BilikaraHostWindow = {postMessage(raw) {
        if (['enter', 'exit'].includes(raw)) return;
        const {id} = JSON.parse(raw);
        queueMicrotask(() => this.onmessage({data: JSON.stringify({id, ok: true, data: {layout: 'auto', orientation: 'system'}})}));
      }};
    });
    await context.route(url => url.pathname === '/' && !url.search, async route => {
      const response = await route.fetch();
      await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[a-z]+"/, 'data-host-platform="android"')});
    });
  }
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await page.goto(host.base + (remote ? '/remote' : ''));
  await page.waitForFunction(count => typeof state !== 'undefined' && state.data?.session_user_entries?.length >= count, NAMES.length);
  await page.evaluate(() => setLanguage('zh'));
  if (remote) {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: '阿哲', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  return page;
}

const away = async host => (await host.api('/api/state')).session_user_entries.filter(user => user.away).map(user => user.name);
const message = page => page.evaluate(() => (elements.appMessageText || elements.appMessage || document.querySelector('.app-toast')).textContent.trim());

// A waiting song of each member, drawn by the page's own code. The Host knows
// nothing of them, so that its own state comes back at once.
const queue = page => page.evaluate(() => {
  const entries = state.data.session_user_entries;
  const song = (id, user) => ({id, item_incarnation_id: id, display_title: id, requester_name: user.name,
    requester_user_id: user.id, selected_durations: [90], cache_status: 'ready'});
  const {current_item, playlist} = state.data;
  state.data.current_item = song('now', entries[0]);
  state.data.playlist = entries.map((user, index) => song(`q${index}`, user));
  render();
  const drawn = [...document.querySelectorAll('#playlist .requester-meta, #queue-list .queue-requester')].map(node => node.innerText.trim());
  Object.assign(state.data, {current_item, playlist});
  render();
  return drawn;
});

test('the tool of the Host marks people by a press on their names', {skip, timeout: 120000}, async t => {
  const session = await start(t, chromium), page = await open(t, session, false);
  await page.locator('[data-host-workspace="users"]').click();
  const badge = name => page.locator(`.session-user-badge[data-name="${name}"]`);
  const tool = page.locator('.session-user-mode-button[data-mode="away"]');
  // Without the tool a press on a name changes nothing, and nobody is called away.
  await badge('阿哲').locator('.session-user-name').click();
  assert.deepEqual(await away(session.host), []);
  assert.equal(await page.locator('.session-user-away:visible').count(), 0);

  await tool.click();
  assert.equal(await tool.getAttribute('aria-pressed'), 'true');
  assert.equal(await badge('阿哲').evaluate(node => node.draggable), false, 'a press answers the tool');
  await badge('阿哲').click();
  await page.waitForFunction(() => document.querySelector('.session-user-badge[data-name="阿哲"] .session-user-away').textContent === '暂离');
  assert.deepEqual(await away(session.host), ['阿哲']);
  assert.match(await message(page), /阿哲 已暂离/);
  assert.equal(await page.locator('.session-user-away:visible').count(), 1, 'only whoever is away says so');
  const queued = await queue(page);
  assert.deepEqual(queued.map(text => text.includes('暂离')), [false, true, false], JSON.stringify(queued));

  // By the keyboard, and back again.
  await badge('阿哲').locator('.session-user-name').focus();
  await page.keyboard.press('Enter');
  await page.waitForFunction(() => !state.data.session_user_entries.some(user => user.away));
  assert.match(await message(page), /阿哲 已回来/);
  assert.ok((await queue(page)).every(text => !text.includes('暂离')));
  await page.keyboard.press('Escape');
  assert.equal(await tool.getAttribute('aria-pressed'), 'false');

  // While people are selected it makes room, and no other tool moves.
  const places = () => page.evaluate(() => [...document.querySelectorAll('.session-user-tools button')]
    .filter(node => node.offsetWidth && !node.matches('.session-user-select-all, [data-mode="away"]')).map(node => node.getBoundingClientRect().left));
  const before = await places();
  await page.locator('[data-mode="select"]').click();
  assert.equal(await tool.isVisible(), false);
  assert.deepEqual(await places(), before);
  await page.locator('[data-mode="select"]').click();
  assert.equal(await badge('阿哲').evaluate(node => node.draggable), true);
});

test('the tools of a narrow phone Host stay on the screen', {skip, timeout: 120000}, async t => {
  const session = await start(t, chromium), page = await open(t, session, 'phone', 320);
  await page.locator('[data-android-page="users"]').click();
  await page.locator('.session-user-mode-button[data-mode="away"]').click();
  await page.locator('.session-user-badge[data-name="Momo"]').click();
  await page.waitForFunction(() => document.querySelector('.session-user-badge[data-name="Momo"] .session-user-away').textContent);
  assert.deepEqual(await away(session.host), ['Momo']);
  await page.locator('[data-mode="select"]').click();
  for (const language of ['zh', 'en', 'ja']) {
    const row = await page.evaluate(language => {
      setLanguage(language);
      const boxes = [...document.querySelectorAll('.session-user-tools button')].filter(node => node.offsetWidth)
        .map(node => node.getBoundingClientRect());
      return {left: Math.min(...boxes.map(box => box.left)), right: Math.max(...boxes.map(box => box.right)), width: innerWidth};
    }, language);
    assert.ok(row.left >= 14 && row.right <= row.width - 14, `${language} ${JSON.stringify(row)}`);
  }
});

for (const [name, engine] of Object.entries({chromium, webkit})) {
  test(`${name}: a phone marks its own singer, and the pencil alone changes the name`, {skip, timeout: 120000}, async t => {
    const session = await start(t, engine), page = await open(t, session, true);
    const button = page.locator('#remote-identity-away');
    assert.equal(await button.innerText(), '暂离');
    await button.click();
    await page.waitForFunction(() => document.getElementById('remote-identity-away').textContent === '回来');
    assert.deepEqual(await away(session.host), ['阿哲']);
    assert.match(await message(page), /你的歌会排到其他人后面/);
    const queued = await queue(page);
    assert.deepEqual(queued.map(text => text.includes('暂离')), [false, true, false], JSON.stringify(queued));

    // The last one who leaves is told that the song stops.
    for (const user of (await session.host.api('/api/state')).session_user_entries.filter(user => !user.away)) {
      await session.host.api('/api/session-users/away', {user_id: user.id, away: true});
    }
    await session.host.api('/api/session-users/away', {
      user_id: (await session.host.api('/api/state')).session_user_entries[1].id, away: false});
    await page.waitForFunction(() => document.getElementById('remote-identity-away').textContent === '暂离');
    await button.click();
    await page.waitForFunction(() => document.getElementById('remote-identity-away').textContent === '回来');
    assert.match(await message(page), /播放已暂停/);

    // The field is no button; the pencil in it is one, and as large as a finger.
    await page.locator('#remote-identity-name').click();
    assert.equal(await page.locator('#remote-identity-modal').isVisible(), false);
    const size = await page.locator('#remote-identity-rename').evaluate(node => {
      const box = node.getBoundingClientRect(), hit = [[1, box.height / 2], [box.width - 1, box.height / 2], [box.width / 2, 1], [box.width / 2, box.height - 1]]
        .every(([x, y]) => document.elementFromPoint(box.left + x, box.top + y)?.closest('button') === node);
      return {hit, width: box.width, height: box.height, name: node.getAttribute('aria-label')};
    });
    assert.ok(size.hit && size.width >= 42 && size.height >= 42, JSON.stringify(size));
    assert.equal(size.name, '重命名');
    await page.locator('#remote-identity-rename').click();
    await page.locator('#remote-identity-modal').waitFor({state: 'visible'});
  });
}

test('the name keeps its room beside the button in every language, and an older Host shows no button', {skip, timeout: 120000}, async t => {
  const session = await start(t, chromium), page = await open(t, session, true, 320);
  for (const isAway of [false, true]) {
    for (const language of ['zh', 'en', 'ja']) {
      const row = await page.evaluate(([language, isAway]) => {
        setLanguage(language);
        state.data.session_user_entries.find(user => user.name === '阿哲').away = isAway;
        renderRemoteIdentity();
        const box = id => document.getElementById(id).getBoundingClientRect();
        const name = document.getElementById('remote-identity-name'), field = name.parentElement.getBoundingClientRect();
        const at = name.getBoundingClientRect();
        return {shown: at.top >= field.top - 1 && at.bottom <= field.bottom + 1 && name.scrollWidth <= name.clientWidth,
          level: box('remote-identity-away').top - name.closest('.remote-identity-summary').getBoundingClientRect().top,
          end: box('remote-identity-away').right - box('url-input').right, width: document.documentElement.scrollWidth};
      }, [language, isAway]);
      const detail = `${language} ${isAway} ${JSON.stringify(row)}`;
      assert.ok(row.shown, detail);
      assert.ok(Math.abs(row.level) < 1 && Math.abs(row.end) < 1 && row.width <= 320, detail);
    }
  }
  // An older Host does not say who is away, in a public room neither.
  await page.evaluate(() => { for (const user of state.data.session_user_entries) delete user.away; renderRemoteIdentity(); });
  assert.equal(await page.locator('#remote-identity-away').isVisible(), false);
});

test('a public room asks only a Host that says who is away', async () => {
  const id = 'a'.repeat(64), calls = [];
  const roster = (revision, away) => ({state_epoch: 'e', revision, session_user_edit_version: 1, player_settings: {},
    session_users: ['Alice'], session_user_entries: [{id, name: 'Alice', join_order: 0, ...away}]});
  const room = outputTransportFixture();
  room.stub(async (kind, body) => { calls.push({kind, body}); return {data: roster(calls.length + 1, {away: body.away})}; });
  Object.assign(room.state, {authorized: true, identity: 'Alice', identityUserId: id});
  const press = async away => (await room.fetchInternet('/api/session-users/away', {method: 'POST', body: JSON.stringify({away})})).json();

  room.publishState(roster(1, {}));
  assert.equal(room.localState(room.state.remoteState).session_user_entries[0].away, undefined, 'the page shows no button');
  assert.equal((await press(true)).ok, false);
  assert.deepEqual(calls, []);

  room.publishState(roster(1.5, {away: false}));
  for (const away of [true, false]) {
    const reply = await press(away);
    assert.equal(reply.ok, true, JSON.stringify(reply));
    assert.equal(reply.data.session_user_entries[0].away, away);
  }
  assert.deepEqual(JSON.parse(JSON.stringify(calls)), [true, false].map(away => ({kind: 'session.set_away', body: {away}})));
});
