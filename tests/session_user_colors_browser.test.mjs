// Session members take requester tones in the order they joined the session:
// the Host's join_order per stable member ID picks from a distinct-first tone
// sequence, so a colour survives renames, roster reordering, page refreshes and
// Host restarts. Tags, queue pills, the stage singer and the LAN Remote all
// agree; Multicolor off keeps the unified session palette. Checked on the real
// desktop Host, the native alpha phone Host and its LAN Remote in every theme,
// including contrast and editing-state paint.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, readFileSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha, buildNativeHost} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {publicRemoteProjectionSource} from './frontend_contract_support.mjs';

const hostBinary = process.env.BILIKARA_TEST_NATIVE_HOST_BINARY;
const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !(hostBinary && alphaBinary)
  && 'Set BILIKARA_TEST_NATIVE_HOST_BINARY and BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';
let desktop, alpha;
before(async () => {
  if (skip) return;
  desktop = hostBinary || await buildNativeHost();
  alpha = alphaBinary || await buildNativeAlpha();
}, {timeout: 300000});

// Members join in this order. Under name hashing VZRXS and kevin shared a tone;
// by join order all five differ.
const NAMES = ['VZRXS', 'kevin', 'kevinx96', '小夏', '北岛'];
const THEMES = ['light', 'dark', 'blue'];
// media-list.js JOIN_TONES: the tone for join_order n is JOIN_TONES[n % 8].
const JOIN_TONES = ['0', '5', '2', '3', '6', '4', '1', '7'];
const expectedTone = entry => JOIN_TONES[entry.join_order % JOIN_TONES.length];
// media-list.js toneForName: the label tone of requesters outside the roster.
const labelTone = name => {
  let value = 0;
  for (const char of name.normalize('NFC')) value = (value * 31 + char.codePointAt(0)) % 2147483647;
  return String(value % 8);
};

function hostArgs(kind, home) {
  return kind === 'desktop'
    ? ['--headless', '--port', '0', '--data-dir', path.join(home, 'data'), '--static-dir', path.join(root, 'static')]
    : [home, path.join(root, 'static')];
}

async function startHost(t, kind) {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Session colors '));
  const session = {home, host: null, browser: null};
  t.after(async () => {
    try { await session.browser?.close(); } finally {
      try { await session.host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  session.host = await RunningHost.start(kind === 'desktop' ? desktop : alpha, home, hostArgs(kind, home),
    isolatedEnvironment(home), kind !== 'desktop');
  for (const name of NAMES) await session.host.api('/api/session-users/add', {name});
  session.browser = await chromium.launch({headless: true});
  return session;
}

// Restart the Host on the same checkpoint and continue the same session.
async function restartHost(session, kind) {
  await session.host.close();
  session.host = await RunningHost.start(kind === 'desktop' ? desktop : alpha, session.home, hostArgs(kind, session.home),
    isolatedEnvironment(session.home), kind !== 'desktop');
  if ((await session.host.api('/api/state')).session_flags?.startup_choice_pending) {
    await session.host.api('/api/session/startup-choice', {choice: 'continue'});
  }
}

async function openPage(t, session, kind, {width, height}) {
  const phone = kind === 'phone', remote = kind === 'remote';
  const context = await session.browser.newContext({viewport: {width, height}, hasTouch: phone || remote, reducedMotion: 'reduce'});
  if (!remote) await context.addCookies([...session.host.cookies].map(([name, value]) => ({name, value, url: session.host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  if (phone) await context.addInitScript(() => {
    window.BilikaraHostWindow = {postMessage(raw) {
      if (['enter', 'exit'].includes(raw)) return;
      const {id} = JSON.parse(raw);
      queueMicrotask(() => this.onmessage({data: JSON.stringify({id, ok: true, data: {layout: 'auto', orientation: 'system'}})}));
    }};
  });
  await context.route('**/*', route => new URL(route.request().url()).origin === session.host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await page.goto(session.host.base + (remote ? '/remote' : ''));
  await load(page, kind);
  return page;
}

// Freeze the live snapshot and add queue rows whose requesters are the
// roster's members (by ID), so every member has a queue pill to compare.
async function load(page, kind) {
  await page.waitForFunction(count => typeof state !== 'undefined' && state.data?.session_user_entries?.length >= count, NAMES.length);
  if (kind === 'remote') {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: '小夏', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  await page.evaluate(remote => {
    if (!remote) fetchState = async () => false;
    state.eventSource?.close();
    setLanguage('zh');
    const entries = state.data.session_user_entries;
    const song = (id, title, user, label = user.name) => ({id, item_incarnation_id: id, display_title: title,
      requester_name: label, requester_user_id: user.id, selected_durations: [90], cache_status: 'ready'});
    state.data.current_item = song('now', '当前歌曲', entries[2]);
    state.data.playlist = entries.filter((_, index) => index !== 2).map((user, index) => song(`q${index}`, `第${index + 1}首`, user));
    render();
  }, kind === 'remote');
  if (kind === 'phone') await page.locator('[data-android-page="users"]').click();
  else if (kind === 'desktop') await page.locator('[data-host-workspace="users"]').click();
  if (kind !== 'remote') await page.locator('.session-user-badge').first().waitFor({state: 'visible'});
}

// Computed paint for each tag and for the queue pill of the same member.
const paint = page => page.evaluate(() => {
  const rgb = value => (value.match(/[\d.]+/g) || []).slice(0, 3).map(Number);
  const luminance = color => {
    const [r, g, b] = rgb(color).map(v => v / 255).map(v => v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const contrast = (a, b) => { const [x, y] = [luminance(a), luminance(b)].sort((m, n) => n - m); return (x + 0.05) / (y + 0.05); };
  const pills = new Map([...document.querySelectorAll('.requester-meta, #queue-current-requester')]
    .filter(node => node.querySelector('.requester-name'))
    .map(node => [node.querySelector('.requester-name').textContent, node]));
  const entries = state.data.session_user_entries;
  return [...document.querySelectorAll('.session-user-badge')].map(badge => {
    const style = getComputedStyle(badge), dot = getComputedStyle(badge.querySelector('.session-user-order-number'));
    const name = badge.dataset.name, entry = entries.find(user => user.name === name), pill = pills.get(name), pillStyle = pill && getComputedStyle(pill);
    return {name, id: entry?.id, joinOrder: entry?.join_order, tone: badge.dataset.requesterTone,
      background: style.backgroundColor, color: style.color,
      nameColor: getComputedStyle(badge.querySelector('.session-user-name')).color,
      font: [style.fontSize, style.fontWeight], dot: dot.backgroundColor,
      text: contrast(style.color, style.backgroundColor), dotText: contrast(dot.color, dot.backgroundColor),
      pill: pill ? {tone: pill.dataset.requesterTone, background: pillStyle.backgroundColor, color: pillStyle.color} : null};
  });
});

const setMulticolor = (page, on) => page.evaluate(on => {
  const toggle = document.getElementById('requester-multicolor');
  toggle.checked = on;
  toggle.dispatchEvent(new Event('change', {bubbles: true}));
}, on);

const tonesById = async page => Object.fromEntries((await paint(page)).map(tag => [tag.id, tag.tone]));

test('desktop session tags take distinct tones in join order in every theme and fall back with Multicolor off', {skip, timeout: 120000}, async t => {
  const session = await startHost(t, 'desktop');
  const page = await openPage(t, session, 'desktop', {width: 1440, height: 900});
  for (const theme of THEMES) {
    await page.evaluate(theme => applyTheme(theme), theme);
    await setMulticolor(page, true);
    let tags = await paint(page);
    const detail = JSON.stringify({theme, tags});
    assert.deepEqual(tags.map(tag => tag.name), NAMES, detail);
    // Join order 0..4 picks the first five tones of the sequence.
    assert.deepEqual(tags.map(tag => tag.joinOrder), [0, 1, 2, 3, 4], detail);
    assert.deepEqual(tags.map(tag => tag.tone), JOIN_TONES.slice(0, 5), detail);
    assert.equal(new Set(tags.map(tag => tag.background)).size, NAMES.length, detail);
    for (const tag of tags) {
      // The same member keeps the same tone and paint in the queue.
      assert.ok(tag.pill, `${tag.name} has a queue pill ${detail}`);
      assert.deepEqual([tag.tone, tag.background, tag.color], [tag.pill.tone, tag.pill.background, tag.pill.color], detail);
      assert.equal(tag.nameColor, tag.color, detail);
      assert.deepEqual(tag.font, ['14px', '400'], 'fonts unchanged');
      assert.ok(tag.text >= 4.5 && tag.dotText >= 4.5, `${theme} ${tag.name} contrast ${tag.text.toFixed(2)} / ${tag.dotText.toFixed(2)}`);
    }
    // None of the eight looks like the neutral buttons beside it.
    const apart = await page.evaluate(() => {
      const row = document.querySelector('#playlist .song-item .requester-meta').parentElement;
      const color = (name, tone) => {
        const node = document.createElement('span'); node.className = name; if (tone != null) node.dataset.requesterTone = tone; else node.style.background = 'var(--media-row-control-bg)';
        row.append(node); const value = getComputedStyle(node).backgroundColor.match(/[\d.]+/g).slice(0, 3).map(Number); node.remove(); return value;
      };
      const neutral = color('');
      return Array.from({length: 8}, (_, tone) => color('requester-meta', tone).reduce((sum, value, index) => sum + Math.abs(value - neutral[index]), 0));
    });
    assert.ok(apart.every(value => value >= 15), `${theme} ${apart.map(Math.round)}`);
    // The stage names the current singer in that member's tone.
    assert.equal(await page.locator('#stage-context-singer').evaluate(node => node.dataset.requesterTone), tags[2].tone);
    // Multicolor off: the unified session palette for every tag.
    await setMulticolor(page, false);
    tags = await paint(page);
    const unified = await page.evaluate(() => {
      const probe = document.createElement('div');
      probe.className = 'session-user-badge';
      document.querySelector('.session-user-badge').parentElement.append(probe);
      const style = getComputedStyle(probe), dot = document.createElement('span');
      dot.className = 'session-user-order-number';
      probe.append(dot);
      const result = {background: style.backgroundColor, color: style.color, dot: getComputedStyle(dot).backgroundColor};
      probe.remove();
      return result;
    });
    for (const tag of tags) {
      assert.deepEqual([tag.background, tag.color, tag.dot], [unified.background, unified.color, unified.dot], JSON.stringify({theme, tag, unified}));
    }
  }
});

test('member tones survive renames, reordering, refreshes and Host restarts', {skip, timeout: 180000}, async t => {
  const session = await startHost(t, 'desktop');
  let page = await openPage(t, session, 'desktop', {width: 1440, height: 900});
  await setMulticolor(page, true);
  const original = await tonesById(page);
  const kevin = (await session.host.api('/api/state')).session_user_entries.find(user => user.name === 'kevin');
  // Rename kevin and drag 北岛 to the front of the roster.
  const version = (await session.host.api('/api/state')).session_users_version;
  await session.host.api('/api/session-users/edit', {expected_version: version, edit: {action: 'rename', user_id: kevin.id, name: '凯文'}});
  await session.host.api('/api/session-users/reorder', {name: '北岛', index: 0});
  await page.reload();
  await load(page, 'desktop');
  const renamed = await paint(page);
  assert.deepEqual(renamed.map(tag => tag.name), ['北岛', 'VZRXS', '凯文', 'kevinx96', '小夏'], JSON.stringify(renamed));
  assert.deepEqual(await tonesById(page), original, 'rename, reorder and refresh keep every member tone');
  // A queue item still labelled with the old name follows its member's ID.
  await page.evaluate(id => {
    state.data.playlist.push({id: 'old-label', item_incarnation_id: 'old-label', display_title: '改名前点的歌',
      requester_name: 'kevin', requester_user_id: id, selected_durations: [90], cache_status: 'ready'});
    render();
  }, kevin.id);
  const oldLabel = await page.evaluate(() => [...document.querySelectorAll('.requester-meta')]
    .find(node => node.querySelector('.requester-name')?.textContent === 'kevin')?.dataset.requesterTone);
  assert.equal(oldLabel, original[kevin.id]);
  // A Host restart on the same checkpoint keeps the join order.
  await restartHost(session, 'desktop');
  await page.context().clearCookies();
  await page.context().addCookies([...session.host.cookies].map(([name, value]) => ({name, value, url: session.host.base})));
  await page.goto(session.host.base);
  await load(page, 'desktop');
  assert.deepEqual(await tonesById(page), original, 'a restarted Host keeps every member tone');
  // A newcomer takes the next tone in the sequence, not a reused one.
  await session.host.api('/api/session-users/add', {name: '新来的'});
  await page.reload();
  await load(page, 'desktop');
  const newcomer = (await paint(page)).find(tag => tag.name === '新来的');
  assert.equal(newcomer.joinOrder, NAMES.length);
  assert.equal(newcomer.tone, JOIN_TONES[NAMES.length]);
});

test('desktop session tag editing states keep their own paint over identity tones', {skip, timeout: 120000}, async t => {
  const session = await startHost(t, 'desktop');
  const page = await openPage(t, session, 'desktop', {width: 1440, height: 900});
  await setMulticolor(page, true);
  await page.locator('.session-user-mode-button[data-mode="select"]').click();
  await page.locator('.session-user-badge[data-name="kevinx96"] .session-user-checkbox').check();
  const states = await page.evaluate(async () => {
    const badge = name => document.querySelector(`.session-user-badge[data-name="${name}"]`);
    const accent = getComputedStyle(document.documentElement).getPropertyValue('--accent').trim();
    const probe = document.createElement('span');
    probe.style.color = accent;
    document.body.append(probe);
    const accentColor = getComputedStyle(probe).color;
    probe.remove();
    const selected = badge('kevinx96'), other = badge('小夏');
    other.classList.add('dragging', 'drop-before');
    // The badge fades over its 0.2 s opacity transition.
    await new Promise(resolve => setTimeout(resolve, 350));
    const result = {
      selected: selected.classList.contains('is-selected'), border: getComputedStyle(selected).borderTopColor, accentColor,
      slot: getComputedStyle(selected.querySelector('.session-user-order-number')).backgroundColor,
      toned: getComputedStyle(selected).backgroundColor !== getComputedStyle(other).backgroundColor,
      dragging: getComputedStyle(other).opacity, mark: getComputedStyle(other, '::before').backgroundColor,
    };
    other.classList.remove('dragging', 'drop-before');
    return result;
  });
  assert.deepEqual(states, {selected: true, border: states.accentColor, accentColor: states.accentColor,
    slot: 'rgba(0, 0, 0, 0)', toned: true, dragging: '0.5', mark: states.accentColor}, JSON.stringify(states));
});

test('phone Host tags and its LAN Remote queue use the same join-order tones', {skip, timeout: 150000}, async t => {
  const session = await startHost(t, 'phone');
  const phone = await openPage(t, session, 'phone', {width: 390, height: 844});
  for (const theme of THEMES) {
    await phone.evaluate(theme => applyTheme(theme), theme);
    const tags = await paint(phone);
    const detail = JSON.stringify({theme, tags});
    assert.deepEqual(tags.map(tag => tag.tone), JOIN_TONES.slice(0, 5), detail);
    assert.equal(new Set(tags.map(tag => tag.background)).size, NAMES.length, detail);
    for (const tag of tags) assert.ok(tag.text >= 4.5 && tag.dotText >= 4.5, detail);
  }
  const host = await tonesById(phone);
  const remote = await openPage(t, session, 'remote', {width: 390, height: 844});
  const pills = await remote.evaluate(() => {
    const entries = state.data.session_user_entries;
    return [...document.querySelectorAll('.queue-requester, #current-requester')]
      .filter(node => node.querySelector('.requester-name'))
      .map(node => ({id: entries.find(user => user.name === node.querySelector('.requester-name').textContent)?.id,
        tone: node.dataset.requesterTone}));
  });
  assert.ok(pills.length >= NAMES.length, JSON.stringify(pills));
  for (const pill of pills) assert.equal(pill.tone, host[pill.id], JSON.stringify({pill, host}));
  const roster = await remote.evaluate(() => state.data.session_user_entries);
  for (const entry of roster) assert.equal(host[entry.id], expectedTone(entry));
});

test('the Host stage, current row and queue re-tone when only the requester ID changes', {skip, timeout: 120000}, async t => {
  const session = await startHost(t, 'desktop');
  const page = await openPage(t, session, 'desktop', {width: 1440, height: 900});
  // Same label, same next-song text: only the member behind "kevin" changes.
  const steps = await page.evaluate(() => {
    const kevin = state.data.session_user_entries.find(user => user.name === 'kevin');
    const song = (id, userId) => ({id, item_incarnation_id: id, display_title: '同名歌', requester_name: 'kevin',
      requester_user_id: userId, selected_durations: [90], cache_status: 'ready'});
    return [null, kevin.id, null].map((userId, index) => {
      state.data.current_item = song(`now-${index}`, userId);
      state.data.playlist = [song('same-row', userId)];
      render();
      return {
        stage: document.getElementById('stage-context-singer').dataset.requesterTone,
        current: document.getElementById('queue-current-requester').dataset.requesterTone,
        queue: document.querySelector('#playlist [data-id="same-row"] .requester-meta')?.dataset.requesterTone,
      };
    });
  });
  const member = JOIN_TONES[1], label = labelTone('kevin');
  assert.notEqual(member, label);
  assert.deepEqual(steps, [
    {stage: label, current: label, queue: label},
    {stage: member, current: member, queue: member},
    {stage: label, current: label, queue: label},
  ], JSON.stringify(steps));
});

test('LAN and public Remote queues follow requester IDs through the real queue renderer', {skip, timeout: 150000}, async t => {
  const session = await startHost(t, 'phone');
  const snapshot = await session.host.api('/api/state');
  const kevin = snapshot.session_user_entries.find(user => user.name === 'kevin');
  await session.host.api('/api/session-users/edit', {expected_version: snapshot.session_users_version,
    edit: {action: 'rename', user_id: kevin.id, name: '凯文'}});
  const remote = await openPage(t, session, 'remote', {width: 390, height: 844});
  const projection = publicRemoteProjectionSource(readFileSync(path.join(root, 'static/remote-transport-client.js'), 'utf8'));
  for (const mode of ['lan', 'public']) {
    const result = await remote.evaluate(({mode, projection}) => {
      const entries = state.data.session_user_entries, renamed = entries.find(user => user.name === '凯文');
      const song = (id, name, userId) => {
        const item = {id, item_incarnation_id: id, display_title: id, requester_name: name, selected_durations: [90], cache_status: 'ready'};
        if (userId !== undefined) item.requester_user_id = userId;
        return item;
      };
      // An old label of a present member, a departed owner sharing a present
      // name, and an item without the field (older Host).
      let playlist = [song('old-label', 'kevin', renamed.id), song('departed', '小夏', null), song('legacy', '北岛')];
      if (mode === 'public') {
        const localState = new Function('window', 'state', 'identitySessionId', 't', projection + '\nreturn localState;')({}, {}, () => '', key => key);
        const projected = localState({session_users: state.data.session_users, session_user_entries: entries, current_item: null, playlist});
        playlist = projected.playlist;
        state.data.session_user_entries = projected.session_user_entries;
      }
      state.data.current_item = null;
      state.data.playlist = playlist;
      render();
      const row = id => document.querySelector(`#queue-list [data-id="${id}"]`);
      const tone = id => row(id)?.querySelector('.queue-requester')?.dataset.requesterTone;
      const first = {old: tone('old-label'), departed: tone('departed'), legacy: tone('legacy')};
      // The owner leaves: only the ID changes, and the row and its buttons stay.
      const node = row('old-label'), button = node.querySelector('button');
      state.data.playlist = playlist.map(item => item.id === 'old-label' ? {...item, requester_user_id: null} : item);
      render();
      return {first, after: {tone: tone('old-label'), sameRow: row('old-label') === node, sameButton: node.querySelector('button') === button}};
    }, {mode, projection});
    assert.deepEqual(result.first, {old: JOIN_TONES[1], departed: labelTone('小夏'), legacy: JOIN_TONES[4]}, `${mode} ${JSON.stringify(result)}`);
    assert.deepEqual(result.after, {tone: labelTone('kevin'), sameRow: true, sameButton: true}, `${mode} ${JSON.stringify(result)}`);
  }
  // The current song and the playback dock follow the member when the label stays.
  const current = await remote.evaluate(() => {
    const renamed = state.data.session_user_entries.find(user => user.name === '凯文');
    return [null, renamed.id, null].map(userId => {
      // One song whose owner changes (for example, the owner leaves): only the ID differs.
      state.data.current_item = {id: 'now', item_incarnation_id: 'now', display_title: '同名歌', requester_name: 'kevin',
        requester_user_id: userId, selected_durations: [90], cache_status: 'ready'};
      state.data.playlist = [];
      render();
      return [document.getElementById('current-requester'), document.querySelector('#playback-dock-requester .playback-dock-marquee-text')]
        .map(node => node.dataset.requesterTone);
    });
  });
  const member = JOIN_TONES[1], label = labelTone('kevin');
  assert.deepEqual(current, [[label, label], [member, member], [label, label]], JSON.stringify(current));
});
