// The shared scoped statistics sheet against the frozen v2 payloads. The Host is
// real; only the summary replies and the stats_v2 capability are fixtures, because
// a Host that has not enabled scoped statistics advertises neither.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, waitFor} from './native_host_support.mjs';
import access from './fixtures/account_stats_v2/access.json' with {type: 'json'};
import legacyCases from './fixtures/account_stats_v2/legacy.json' with {type: 'json'};
import states from './fixtures/account_stats_v2/states.json' with {type: 'json'};
import summaries from './fixtures/account_stats_v2/summaries.json' with {type: 'json'};
import i18n from '../static/i18n.json' with {type: 'json'};

const skip = process.platform !== 'linux' && !process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY
  && 'Linux Chromium fixtures, or an explicit BILIKARA_TEST_NATIVE_ALPHA_BINARY';
// Chromium unless the environment asks for the engine of iOS.
const ENGINE = process.env.BILIKARA_ACCOUNT_STATS_ENGINE;
assert.ok(!ENGINE || ['chromium', 'webkit'].includes(ENGINE));
const LANGS = ['zh', 'en', 'ja'];
const say = (lang, key) => i18n.languages[lang][key];
// The Host names what it shows instead of its account, and why.
const fell = (lang, why = 'account.unavailable') => say(lang, 'stats.account.fallback') + ' · ' + say(lang, 'stats.' + why);
const LONG = ['ウルトラロングなプロフィール名前テストです甲乙', 'W'.repeat(24)];
const DESKTOP = {width: 1280, height: 800}, PHONE = {width: 360, height: 760};
let alpha;

// The device report of a Host without scoped statistics.
const legacy = range => ({scope: 'device', range, generated_at: 1765400000, from: 1765000000, to: 1765400000,
  timezone: 'Asia/Tokyo', utc_offset_minutes: 540,
  totals: {plays: 15, distinct_songs: 12, sessions: 3, distinct_singers: 2, unnamed_plays: 0},
  top_songs: [{rank: 1, bvid: 'BV1234567890', title: 'Device song', cover_url: '', owner_name: 'Owner', count: 2, last_played_at: 1765300000, top_singer: 'Singer'}],
  top_tags: [], tag_coverage: 0, tag_unavailable: true, night_owl: null,
  karaoke_king: [{rank: 1, singer: 'King', count: 7, distinct_songs: 5, favorite_song: null, share: 0.6}]});

async function open(t, role, viewport, {motion = 'reduce', phoneHost = false, ...input} = {}) {
  alpha ||= process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/scoped stats 中文 '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true}); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Alice'});
  browser = await (ENGINE === 'webkit' ? webkit : chromium).launch({headless: true});
  const context = await browser.newContext({reducedMotion: motion, viewport, ...input});
  if (role === 'host') await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  // status answers the next reads of its scope (or of any) with an error code.
  const requests = [], hold = {gate: null, status: null, patch: null, state: null, stream: false};
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (role === 'remote' && url.pathname === '/api/events' && !hold.stream) return route.abort();
    if (url.pathname === '/api/stats/summary') {
      requests.push(url.search);
      const q = url.searchParams, gate = hold.gate, status = hold.status, patch = hold.patch;
      if (gate) await gate;
      // An aborted request may already be gone when its reply arrives.
      if (status && (!status.scope || status.scope === q.get('scope'))) {
        if (status.once) hold.status = null;
        return route.fulfill({status: status.status, json: {ok: false, error: 'fixture', code: status.code}}).catch(() => {});
      }
      if (!q.get('scope')) return route.fulfill({json: {ok: true, data: legacy(q.get('range'))}}).catch(() => {});
      const data = structuredClone(q.get('scope') === 'session' ? summaries.session : summaries[q.get('range')]);
      if (q.get('singer') === 'profile-b') data.totals.plays = 4;
      if (data.profiles) data.profiles = [...data.profiles, ...LONG.map((label, i) => ({handle: 'long-' + i, label}))];
      patch?.(data, q);
      return route.fulfill({json: {ok: true, data}}).catch(() => {});
    }
    // The Host refuses the marks made up here; the names have tests of their own.
    if (url.pathname === '/api/stats/song-display') return route.fulfill({status: 404, json: {ok: false, error: 'fixture'}}).catch(() => {});
    if (hold.state && url.pathname === '/api/state') {
      const response = await route.fetch(), reply = await response.json();
      hold.state(reply.data);
      return route.fulfill({response, json: reply});
    }
    if (role === 'host' && !phoneHost && ['/', '/index.html'].includes(url.pathname)) {
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base + (role === 'remote' ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.session_user_entries?.length === 1);
  if (role === 'remote') {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Alice', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  // The tests commit their own snapshots; start from Chinese whatever the browser locale.
  await page.evaluate(() => { state.eventSource?.close(); window.readState = fetchState; fetchState = async () => false; setLanguage('zh'); });
  // The blocked event stream must not end the connection behind a test's back.
  if (role === 'remote') await page.evaluate(() => {
    closeEventStream(); window.realStateStream = connectStateStream; connectStateStream = () => {}; clearTimeout(state.remoteConnectionOfflineTimer); setRemoteConnectionPhase('connected');
  });
  await page.waitForFunction(() => !state.statePollInFlight);
  if (phoneHost) {
    await page.locator('[data-android-page="queue"]').click();
    await page.locator('[data-android-workspace="history"]').click();
  } else await page.locator(role === 'host' ? '#work-rail-history' : '#history-view-button').click();
  t.after(() => assert.deepEqual(errors, []));
  return {page, requests, hold, panel: page.locator('#play-stats'), entry: page.locator('#history-stats-button')};
}

const shared = (access_revision = '2') => ({session: true, account: true, access_revision});
const sessionOnly = (access_revision = '2') => ({session: true, account: false, access_revision});
// A Host that marks its data: opaque, unordered, and without the account's mark when that may not be read.
const marked = (session_revision, account_revision, access_revision = '2') => ({session: true, account: account_revision !== undefined,
  access_revision, session_revision, ...(account_revision === undefined ? {} : {account_revision})});

// Commit a snapshot the way both clients do: report it, then store it.
// records is the Host's own word on the account's scoped statistics.
const commit = (page, snapshot = {}) => commitAll(page, [snapshot]);
// Several snapshots right after each other, each in a task of its own, however slow the way to the page is.
function commitAll(page, snapshots) {
  return page.evaluate(async snapshots => { for (const {v2, status = 'ready', records, rows, extra = {}} of snapshots) {
    if (snapshots.length > 1) await new Promise(done => setTimeout(done));
    const previous = state.data, next = {...previous, ...extra};
    if (v2 !== undefined) {
      next.capabilities = {...previous.capabilities, stats_v2: v2};
      if (!v2) delete next.capabilities.stats_v2;
      if (previous.user_sync) next.user_sync = {...next.user_sync, status, stats_v2_status: records};
    }
    if (rows) next.session_played = rows;
    BilikaraPlayStats.sync(previous, next);
    state.data = next;
  } }, snapshots);
}

async function view(panel) {
  await panel.locator('.stats-body:not([aria-busy])').waitFor();
  return panel.evaluate(el => {
    const shown = n => Boolean(n && n.getClientRects().length);
    const pressed = name => [...el.querySelectorAll(`[data-${name}][aria-pressed=true]`)].filter(shown).map(b => b.dataset[name])[0] ?? null;
    return {
      scope: pressed('scope') ?? (shown(el.querySelector('.scope-chip')) ? 'session-only' : null),
      range: pressed('range'),
      profiles: shown(el.querySelector('.stats-profile')) ? [...el.querySelector('.stats-profile').options].map(o => o.value) : null,
      plays: el.querySelector('.sc--intro [data-to]')?.dataset.to ?? null,
      notes: [...el.querySelectorAll('.stats-note')].map(n => n.textContent),
      cards: [...el.querySelectorAll('.sc')].map(c => c.dataset.card),
      help: shown(el.querySelector('.stats-title-line button')) ? [...el.querySelectorAll('#stats-info > .help-item')].map(n => n.textContent) : null,
    };
  });
}
const shownView = view;
// The Host opens on its device report when no account may be shown.
const toSession = async (panel, role) => { await view(panel); if (role === 'host') { await panel.locator('[data-scope=session]').click(); await view(panel); } };
const shut = async panel => { await panel.locator('[data-act=close]').click(); await panel.waitFor({state: 'detached'}); };
const noteIs = (page, text) => page.waitForFunction(text => [...document.querySelectorAll('#play-stats .stats-note')].map(n => n.textContent).join('|') === text, text);
function gate(hold) { let release; hold.gate = new Promise(resolve => { release = resolve; }); return () => { hold.gate = null; release(); }; }

test('LAN device statistics follow all visible plays through the rating window and fall back for older Hosts', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, requests, hold} = await open(t, 'remote', PHONE);
  const rows = Array.from({length: 5}, (_, i) => ({item_id: String(i), threshold_reached: i > 0}));
  const show = (mark, restricted) => commit(page, {v2: null, rows: restricted ? rows.slice(-2) : rows,
    extra: {played_stats_revision: mark, played_export_preview: restricted ? {count: 5, titles: []} : undefined}});
  await show('before', false);
  await entry.click();
  await view(panel);
  requests.length = 0;
  for (const closed of [true, false, true]) await show('before', closed);
  // Playing a hidden song may also remove both rating candidates.
  await commit(page, {rows: []});
  await page.waitForTimeout(250);
  assert.deepEqual(requests, [], 'a network-only grant change or a hidden local play does not refresh');
  rows[0].threshold_reached = true;
  await commit(page, {rows: [], extra: {played_stats_revision: 'counted'}});
  await waitFor(() => requests.length === 1, 'a counted play outside the window refreshes');
  await view(panel);
  const release = gate(hold);
  await show('visible-local', false);
  await waitFor(() => requests.length === 2, 'grant reveals local statistics');
  await show('counted', true);
  await waitFor(() => requests.length === 3, 'closing the library replaces an in-flight read');
  assert.equal(await panel.locator('.sc--intro').count(), 0, 'old cards are gone before the new reply');
  release();
  await view(panel);
  await show(undefined, false);
  await waitFor(() => requests.length === 4, 'an older Host supplies its full play list');
  await view(panel);
  rows[0].threshold_reached = false;
  await show(undefined, false);
  await waitFor(() => requests.length === 5, 'an older Host still refreshes on threshold changes');
  await view(panel);
  rows[0].ended_at = 10;
  await show(undefined, false);
  await page.waitForTimeout(250);
  assert.deepEqual(requests, Array(5).fill('?range=all'));
});

test('LAN session statistics retire visible local rankings even if the session revision coincides', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, requests, hold} = await open(t, 'remote', PHONE);
  const v2 = marked('same');
  await commit(page, {v2, extra: {played_stats_revision: 'visible'}});
  await entry.click();
  await view(panel);
  const release = gate(hold);
  await commit(page, {v2, extra: {played_stats_revision: 'network-only', played_export_preview: {count: 0, titles: []}}});
  assert.equal(await panel.locator('.sc--intro').count(), 0, 'drop the former session before the next read');
  await waitFor(() => requests.length === 2, 'restricted session reread');
  release();
  await view(panel);
  await commit(page, {v2, rows: [{item_id: '1'}]});
  await page.waitForTimeout(350);
  assert.deepEqual(requests, ['?scope=session', '?scope=session']);
});

test('without the capability the device report and its requests stay as they were', {skip, timeout: 180000}, async t => {
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry, requests} = await open(t, role, viewport);
    // Without scoped statistics the Host may still offer the account's history, which has tests of its own.
    await page.evaluate(() => { delete state.data.capabilities.account_history; });
    // Absent, incomplete and malformed access all mean "not enabled".
    for (const v2 of [undefined, {account: true, access_revision: '2'}, {session: 'yes', account: true, access_revision: '2'}, {session: true, account: true, access_revision: 2}]) {
      if (v2) await commit(page, {v2, records: 'deleting'});
      requests.length = 0;
      await entry.click();
      const first = await view(panel);
      assert.deepEqual(first, {scope: 'session-only', range: 'all', profiles: null, plays: '15', notes: [], cards: ['intro', 'song', 'king', 'summary'], help: null}, role);
      const shape = await panel.evaluate(el => ({scoped: el.hasAttribute('data-scoped'),
        head: [...el.querySelector('.stats-head').children].map(n => n.className), extra: el.querySelectorAll('.stats-controls,.stats-notes,.stats-profile,[data-scope]').length,
        chip: el.querySelector('.scope-chip').textContent, tip: el.querySelector('.scope-chip').title, busy: el.querySelectorAll('[aria-disabled]').length}));
      assert.deepEqual(shape, {scoped: false, head: ['stats-title-row selection-modal-head', 'seg'], extra: 0,
        chip: say('zh', 'stats.scopeDevice'), tip: say('zh', 'stats.scopeStaticTip'), busy: 0}, role);
      await panel.locator('[data-range="30d"]').click();
      assert.equal((await view(panel)).range, '30d');
      assert.deepEqual(requests, ['?range=all', '?range=30d'], role);
      // The end of a performance is not part of the device report.
      await commit(page, {rows: [{item_id: 'one', threshold_reached: true}]});
      await waitFor(() => requests.length === 3, 'a counted play refreshes the device report');
      await commit(page, {rows: [{item_id: 'one', threshold_reached: true, ended_at: 1}]});
      await page.waitForTimeout(100);
      assert.deepEqual(requests.slice(2), ['?range=30d'], role);
      await shut(panel);
      await commit(page, {rows: []});
    }
  }
});

test('every admitted access row opens with its contract scope and period', {skip, timeout: 180000}, async t => {
  for (const role of ['host', 'remote']) {
    const {page, panel, entry, requests} = await open(t, role, role === 'host' ? DESKTOP : PHONE);
    // The public Remote ("peer") runs the same component over another transport.
    for (const [actor, ready, share, , , , scope, range] of access.rows.filter(([actor]) => ['host', 'lan', 'peer'].includes(actor))) {
      if ((actor === 'host') !== (role === 'host')) continue;
      const visible = actor === 'host' ? ready : ready && share;
      await commit(page, {v2: visible ? shared() : sessionOnly(), status: ready ? 'ready' : 'signedOut'});
      requests.length = 0;
      await entry.click();
      const v = await view(panel), detail = JSON.stringify({actor, ready, share, v, requests});
      const device = scope === 'device';
      assert.equal(v.scope, device ? 'device' : visible ? scope : 'session-only', detail);
      assert.equal(v.range, range, detail);
      assert.deepEqual(requests, [device ? '?range=all' : scope === 'account' ? '?scope=account&range=all' : '?scope=session'], detail);
      assert.equal(v.plays, device ? '15' : String((scope === 'account' ? summaries.all : summaries.session).totals.plays), detail);
      // Nobody is signed in: there is no account to choose or to excuse, only a word of help.
      if (device) assert.deepEqual([v.notes, v.help, await panel.locator('[data-scope]:visible').evaluateAll(all => all.map(b => b.dataset.scope))],
        [[], [say('zh', 'stats.account.signIn')], ['session', 'device']], detail);
      else assert.ok(!v.notes.some(n => n.includes(say('zh', 'stats.v2.fallback')) || n.includes(say('zh', 'stats.account.fallback'))), detail);
      await shut(panel);
    }
  }
});

test('Remote shows a shared account exactly as the Host does', {skip, timeout: 180000}, async t => {
  const seen = {};
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry, requests} = await open(t, role, viewport);
    // The desktop writes under the controls what the phone keeps behind the title.
    const view = async panel => { const {notes, help, ...v} = await shownView(panel); assert.deepEqual(role === 'host' ? help : notes, role === 'host' ? null : []);
      return {...v, facts: role === 'host' ? notes.flatMap(n => n.split(' · ')) : [...(v.scope === 'account' ? [say('zh', 'stats.account.only')] : []), ...help.slice(2)]}; };
    await commit(page, {v2: shared()});
    await entry.click();
    await view(panel);
    if (role === 'remote') await panel.locator('[data-scope=account]').click();
    const steps = seen[role] = {all: await view(panel)};
    // The day of the last sync is never cut in two at the end of a line.
    if (role === 'host') assert.deepEqual(await panel.evaluate(el => {
      const note = [...el.querySelectorAll('.stats-note')].find(n => /\d年/.test(n.textContent)), cut = [];
      const text = note.firstChild, day = /\d+年\d+月\d+日/.exec(text.data), range = document.createRange();
      range.setStart(text, day.index); range.setEnd(text, day.index + day[0].length);
      for (let width = 160; width <= 480; width += 4) {
        note.style.width = width + 'px';
        if (new Set([...range.getClientRects()].map(r => Math.round(r.top))).size > 1) cut.push(width);
      }
      note.style.width = '';
      return cut;
    }), []);
    await panel.locator('[data-range="30d"]').click();
    steps['30d'] = await view(panel);
    await panel.locator('.stats-profile').selectOption('profile-b');
    steps.profile = await view(panel);
    assert.equal(requests.at(-1), '?scope=account&range=30d&singer=profile-b');
    await panel.locator('[data-scope=session]').click();
    steps.session = await view(panel);
    assert.equal(await panel.locator('.stats-profile option').count(), 0, 'profile names leave with the account view');
    await panel.locator('[data-scope=account]').click();
    const again = await view(panel);
    assert.deepEqual([again.range, requests.at(-1)], ['all', '?scope=account&range=all'], 'the account opens on all time and all profiles');
    // Neither identifiers nor opaque handles are shown.
    const text = await panel.evaluate(el => el.innerText + [...el.querySelectorAll('[aria-label],[title]')].map(n => n.ariaLabel + n.title).join());
    assert.ok(!/profile-[ab]|uid|grant|access_revision/i.test(text), text);
  }
  assert.deepEqual(seen.remote, seen.host);
  assert.deepEqual(Object.values(seen.host).map(v => v.plays), ['6', '5', '4', '3']);
  assert.match(seen.host.all.facts.join('|'), /^只含登录后记到本账号的演唱[|]上次同步 [^|]*[|]已同步累计 6 次$/);
});

// Record whether private text is in the sheet at any moment from now on.
const watch = (page, words) => page.evaluate(words => {
  const panel = document.querySelector('#play-stats'), seen = window.leaks = [];
  const check = () => { for (const word of words) if (panel.textContent.includes(word)) seen.push(word); };
  new MutationObserver(check).observe(panel, {childList: true, subtree: true, characterData: true});
}, words);

test('revocation and an account switch clear at once and outrun late replies', {skip, timeout: 180000}, async t => {
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry, hold, requests} = await open(t, role, viewport);
    const priv = data => { if (data.scope === 'account') { data.top_songs[0].title = 'PRIVATE-OLD'; data.totals.plays = 77; } };
    hold.patch = priv;
    await commit(page, {v2: shared('2')});
    await entry.click();
    await view(panel);
    if (role === 'remote') { await panel.locator('[data-scope=account]').click(); await view(panel); }
    assert.ok((await panel.textContent()).includes('PRIVATE-OLD'));

    // Another account: old cards, names and filter go before the new read answers.
    await panel.locator('.stats-profile').selectOption('profile-b');
    await view(panel);
    let release = gate(hold);
    await panel.locator('[data-range="30d"]').click();
    await panel.locator('.stats-skeleton').waitFor();
    hold.patch = (data, q) => { priv(data); if (q.get('singer') === '') throw new Error('no empty filter'); };
    await commit(page, {v2: shared('3')});
    assert.equal(await panel.evaluate(el => /PRIVATE-OLD|Test B|テスト甲/.test(el.textContent)), false, role);
    assert.equal(await panel.locator('.stats-body').innerText(), say('zh', 'stats.account.changing'));
    await watch(page, ['PRIVATE-OLD']);
    hold.patch = data => { data.access_revision = '3'; if (data.scope === 'account') data.totals.plays = 8; };
    release();
    // The request made for revision 3 was routed with the old patch: its reply
    // still names revision 2, so it is refused and read again.
    await page.waitForFunction(() => document.querySelector('#play-stats .sc--intro [data-to]')?.dataset.to === '8');
    assert.equal(requests.at(-1), '?scope=account&range=30d', 'the old filter is not sent for the new account');
    assert.deepEqual(await page.evaluate(() => window.leaks), []);

    // Revoked while a reply is still on its way.
    hold.patch = data => { priv(data); data.access_revision = '3'; };
    release = gate(hold);
    await panel.locator('[data-range="all"]').click();
    await panel.locator('.stats-skeleton').waitFor();
    await commit(page, {v2: sessionOnly('4'), status: 'disabled'});
    release();
    const after = await view(panel);
    const host = role === 'host';
    assert.deepEqual([after.scope, after.range, after.profiles, after.plays], host ? ['device', 'all', null, '15'] : ['session-only', null, null, '3']);
    assert.deepEqual(after.notes, [host ? fell('zh', 'account.whyOff') : say('zh', 'stats.v2.fallback')], 'only the Host learns the reason');
    assert.equal(await panel.locator('.stats-profile option').count(), 0);
    await page.waitForTimeout(100);
    assert.deepEqual(await page.evaluate(() => window.leaks), []);

    // Account access that returns does not move the view.
    await commit(page, {v2: shared('5')});
    await noteIs(page, '');
    assert.equal((await view(panel)).scope, host ? 'device' : 'session');
  }
});

test('leaving the account view, a slower earlier read never replaces the newer one', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', DESKTOP);
  await commit(page, {v2: shared()});
  const release = gate(hold);
  await entry.click();
  await panel.locator('.stats-skeleton').waitFor();
  hold.gate = null;
  await panel.locator('[data-scope=session]').click();
  assert.equal((await view(panel)).plays, '3');
  release();
  await page.waitForTimeout(150);
  const v = await view(panel);
  assert.deepEqual([v.scope, v.plays, v.profiles], ['session', '3', null]);
});

test('an account that may no longer be read is not shown when its reply comes before the snapshot task', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', DESKTOP);
  await commit(page, {v2: shared()});
  const release = gate(hold);
  await entry.click();
  await panel.locator('.stats-skeleton').waitFor();
  // The page has the new state, with the same mark, and has not told the sheet yet.
  await page.evaluate(v2 => { state.data = {...state.data, capabilities: {...state.data.capabilities, stats_v2: v2}}; }, sessionOnly());
  release();
  await panel.locator('.stats-skeleton').waitFor({state: 'detached'});
  const v = await view(panel);
  assert.notEqual(v.scope, 'account');
  assert.equal(v.profiles, null);
});

test('a new session or Host clears the previous session and refuses its late reply', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, hold, requests} = await open(t, 'remote', PHONE);
  const titled = title => data => { data.top_songs[0].title = title; };
  await commit(page, {v2: sessionOnly()});
  for (const [name, value] of [['session_generation', 9001], ['state_epoch', 'another-host']]) {
    hold.patch = titled('OLD-SESSION');
    await entry.click();
    await view(panel);
    assert.ok((await panel.textContent()).includes('OLD-SESSION'));
    // The previous session is being read once more when the next one begins.
    requests.length = 0;
    const late = gate(hold);
    await commit(page, {rows: [{item_id: name, threshold_reached: true, ended_at: 1}]});
    await waitFor(() => requests.length === 1, 'the previous session refreshes');
    const release = gate(hold);
    hold.patch = titled('NEW-SESSION');
    await commit(page, {rows: [], extra: {[name]: value}});
    assert.equal(await panel.locator('.stats-body').innerText(), say('zh', 'stats.account.changing'), name);
    assert.equal(await panel.evaluate(el => el.textContent.includes('OLD-SESSION')), false, name);
    await watch(page, ['OLD-SESSION']);
    await waitFor(() => requests.length === 2, 'the new session is read');
    late();
    await page.waitForTimeout(100);
    release();
    await view(panel);
    assert.ok((await panel.textContent()).includes('NEW-SESSION'), name);
    assert.deepEqual([await page.evaluate(() => window.leaks), requests.length], [[], 2], name);
    await shut(panel);
  }
});

test('data revisions alone decide when an open sheet reads again', {skip, timeout: 180000}, async t => {
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry, hold, requests} = await open(t, role, viewport);
    const row = ended_at => ({item_id: 'one', threshold_reached: true, ended_at});
    let plays = 3;
    hold.patch = data => { data.totals.plays = plays; };
    await commit(page, {v2: marked('s-9', 'a-9')});
    // A closed sheet never reads.
    await commit(page, {v2: marked('s-1', 'a-1'), rows: [row(null)]});
    await page.waitForTimeout(350);
    assert.deepEqual(requests, [], role);
    await entry.click();
    await view(panel);
    if (role === 'host') await panel.locator('[data-scope=session]').click();
    assert.equal((await view(panel)).plays, '3');
    requests.length = 0;
    // Played rows and the other scope's mark are not this view's data.
    await commit(page, {v2: marked('s-1', 'a-1'), rows: [row(1)]});
    await commit(page, {v2: marked('s-1', 'a-2')});
    await page.waitForTimeout(350);
    assert.deepEqual(requests, [], role);
    // Several marks close together make one read; the cards stay meanwhile.
    plays = 4;
    await commitAll(page, ['s-7', 's-3', 's-5'].map(mark => ({v2: marked(mark, 'a-2')})));
    assert.equal(await panel.locator('.sc--intro').count(), 1);
    await page.waitForFunction(() => document.querySelector('#play-stats .sc--intro [data-to]')?.dataset.to === '4');
    await page.waitForTimeout(350);
    assert.deepEqual(requests, ['?scope=session'], role);
    // Marks that arrive during a read are followed by exactly one more.
    const release = gate(hold);
    await commit(page, {v2: marked('s-2', 'a-2')});
    await waitFor(() => requests.length === 2, 'the read starts');
    plays = 6;
    for (const mark of ['s-4', 's-6']) await commit(page, {v2: marked(mark, 'a-2')});
    await page.waitForTimeout(350);
    assert.equal(requests.length, 2, role);
    release();
    // The answer that was held may show the new number already.
    await waitFor(() => requests.length === 3, 'one more read');
    await page.waitForFunction(() => document.querySelector('#play-stats .sc--intro [data-to]')?.dataset.to === '6');
    await page.waitForTimeout(350);
    assert.equal(requests.length, 3, role);
    // The account view follows its own mark.
    await panel.locator('[data-scope=account]').click();
    await view(panel);
    requests.length = 0;
    await commit(page, {v2: marked('s-8', 'a-2')});
    await page.waitForTimeout(350);
    assert.deepEqual(requests, [], role);
    await commit(page, {v2: marked('s-8', 'a-1')});
    await waitFor(() => requests.length === 1, 'the account is read again');
    assert.deepEqual(requests, ['?scope=account&range=all'], role);
    await view(panel);
    // A read still waiting for its turn ends with the sheet.
    // Pressed at once: a pointer of WebKit takes longer than the read waits.
    await commit(page, {v2: marked('s-8', 'a-3')});
    await panel.locator('[data-act=close]').evaluate(el => el.click()); await panel.waitFor({state: 'detached'});
    await page.waitForTimeout(350);
    assert.equal(requests.length, 1, role);
  }
});

test('an account without its revision is gone at once, whatever its grant says', {skip, timeout: 120000}, async t => {
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry} = await open(t, role, viewport);
    await commit(page, {v2: marked('s-1', 'a-1')});
    await entry.click();
    await view(panel);
    if (role === 'remote') await panel.locator('[data-scope=account]').click();
    assert.equal((await view(panel)).scope, 'account');
    await commit(page, {v2: {session: true, account: true, access_revision: '2', session_revision: 's-1'}});
    assert.deepEqual(await panel.evaluate(el => [el.querySelectorAll('option').length, el.textContent.includes('Test B')]), [0, false], role);
    const v = await view(panel);
    const [scope, plays, note] = role === 'host' ? ['device', '15', 'stats.account.fallback'] : ['session-only', '3', 'stats.v2.fallback'];
    assert.deepEqual([v.scope, v.plays, v.notes[0]?.startsWith(say('zh', note))], [scope, plays, true], role);
  }
});

test('a snapshot that only moves the data revisions redraws nothing but the sheet', {skip, timeout: 120000}, async t => {
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry, hold, requests} = await open(t, role, viewport);
    // The clients' own acceptance path: a newer Host snapshot whose marks moved.
    let step = 0;
    const base = await page.evaluate(() => state.data);
    const next = async v2 => {
      const change = data => Object.assign(data, structuredClone(base), {state_revision: base.state_revision + ++step, capabilities: {...base.capabilities, stats_v2: v2}});
      if (role === 'host') { hold.state = change; await page.evaluate(() => readState()); hold.state = null; }
      else await page.evaluate(data => { applyStateSnapshot(data); }, change({}));
    };
    await next(marked('s-1', 'a-1'));
    await entry.click();
    await view(panel);
    if (role === 'remote') await page.waitForTimeout(100);
    await page.evaluate(() => {
      window.renders = 0; window.outside = [];
      const draw = render, panel = document.querySelector('#play-stats');
      render = (...args) => { renders++; return draw(...args); };
      window.kept = [...document.querySelectorAll('video,audio,#history-list > *,#playlist > *')];
      window.seen = new MutationObserver(records => outside.push(...records.filter(r => !panel.contains(r.target)).map(r => r.target.id || r.target.className || r.target.nodeName)));
      for (const list of document.querySelectorAll('#history-list,#playlist,.queue-panel')) seen.observe(list, {childList: true, subtree: true});
    });
    requests.length = 0;
    await next(marked('s-2', 'a-2'));
    assert.equal(await page.evaluate(() => state.data.capabilities.stats_v2.session_revision), 's-2', role);
    await waitFor(() => requests.length === 1, 'the sheet reads again');
    await view(panel);
    await page.waitForTimeout(150);
    assert.deepEqual(await page.evaluate(() => [renders, outside, kept.every(n => n.isConnected)]), [0, [], true], role);
  }
});

test('the frozen states share, update and withdraw the account through both clients', {skip, timeout: 120000}, async t => {
  for (const [role, viewport, first] of [['host', DESKTOP, 'host'], ['remote', PHONE, 'remote']]) {
    const {page, panel, entry, hold, requests} = await open(t, role, viewport);
    const base = await page.evaluate(() => state.data);
    let revision;
    hold.patch = data => { if (data.scope === 'account') data.access_revision = revision; };
    const go = async name => {
      const step = states[name];
      revision = step.capabilities.stats_v2.access_revision;
      const change = data => Object.assign(data, structuredClone(base), {state_revision: base.state_revision + step.state_revision, capabilities: {...base.capabilities, ...step.capabilities}});
      if (role === 'host') { hold.state = change; await page.evaluate(() => readState()); hold.state = null; }
      else await page.evaluate(data => { applyStateSnapshot(data); }, change({}));
    };
    await go(first);
    await entry.click();
    assert.equal((await view(panel)).scope, role === 'host' ? 'account' : 'session-only');
    requests.length = 0;
    await go('shared');
    if (role === 'host') await waitFor(() => requests.length === 1, 'a new grant reads the account again');
    else {
      await page.waitForTimeout(350);
      assert.deepEqual(requests, [], 'sharing alone does not move the reader');
      await panel.locator('[data-scope=account]').click();
    }
    assert.equal((await view(panel)).scope, 'account');
    const text = await panel.textContent();
    for (const part of ['Song 1', 'Artist 1', 'BV0000000003']) assert.ok(text.includes(part), role + part);
    assert.ok(!/undefined|null/.test(text), text);
    requests.length = 0;
    await go('pulled');
    await waitFor(() => requests.length === 1, 'the pull is read');
    await page.waitForTimeout(350);
    assert.deepEqual(requests, ['?scope=account&range=all'], role);
    if (role === 'host') continue;
    await go('revoked');
    assert.deepEqual(await panel.evaluate(el => [el.querySelectorAll('option').length, el.textContent.includes('Artist 1')]), [0, false]);
    assert.equal((await view(panel)).scope, 'session-only');
  }
});

test('songs are named by title, or by their BV id when the Host knows none', {skip, timeout: 120000}, async t => {
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry, hold} = await open(t, role, viewport);
    const covers = [];
    page.on('request', request => { if (request.url().includes('i0.hdslb.com')) covers.push(request.url()); });
    const songs = data => [...data.top_songs, ...data.karaoke_king.map(k => k.favorite_song), data.night_owl.song];
    const texts = () => panel.evaluate(el => ({text: el.textContent, owners: [...el.querySelectorAll('.sc--song .owner')].map(n => n.textContent)}));
    await commit(page, {v2: marked('s-1', 'a-1')});
    hold.patch = data => { for (const song of songs(data)) { delete song.title; delete song.owner_name; delete song.cover_url; } };
    await entry.click();
    await view(panel);
    if (role === 'remote') await panel.locator('[data-scope=account]').click();
    await view(panel);
    let seen = await texts();
    assert.ok(!/undefined|null|NaN/.test(seen.text), seen.text);
    assert.deepEqual(seen.owners, [], role);
    for (const [card, id] of [['song', 'BV0000000001'], ['king', 'BV0000000002'], ['night', 'BV0000000001'], ['summary', 'BV0000000001']]) {
      assert.ok((await panel.locator(`[data-card=${card}]`).textContent()).includes(id), role + card);
    }
    hold.patch = data => songs(data).forEach((song, i) => { song.title = 'TITLE-' + song.bvid.slice(-1); song.owner_name = 'UP-' + i; song.cover_url = 'https://i0.hdslb.com/bfs/archive/x.jpg'; });
    await commit(page, {v2: marked('s-1', 'a-2')});
    await page.waitForFunction(() => document.querySelector('#play-stats').textContent.includes('TITLE-1'));
    seen = await texts();
    assert.ok(!seen.text.includes('BV0'), seen.text);
    assert.ok(seen.owners[0].includes('UP-0'), role);
    // The poster's own ink, not the page's: its red ground stays the same in every theme.
    for (const theme of ['light', 'dark', 'blue']) {
      const ink = await page.evaluate(theme => { document.documentElement.dataset.theme = theme;
        return ['.song-title', '.sc-inner'].map(part => getComputedStyle(document.querySelector('#play-stats .sc--song ' + part)).color); }, theme);
      assert.equal(ink[0], ink[1], role + theme);
    }
    await waitFor(() => covers.some(url => url.includes('/bfs/archive/x.jpg')), 'the cover is requested');
  }
});

const removed = (lang, records) => records === 'deleting' ? say(lang, 'stats.account.whyClearing')
  : say(lang, 'stats.v2.deleteBlocked').replace('{section}', say(lang, 'userSync.title')).replace('{action}', say(lang, 'userSync.restore'));

test('records that are being deleted leave at once, with what the reader can do', {skip, timeout: 120000}, async t => {
  const {page, panel, requests} = await openAccount(t, 'host');
  await panel.locator('.stats-profile').selectOption('profile-b'); await view(panel);
  requests.length = 0;
  const signature = await page.evaluate(() => renderSignatureForData(state.data));
  await commit(page, {v2: marked('s-1', undefined, '3'), records: 'deleting'});
  assert.deepEqual(await accountGone(panel), [0, false]);
  const why = (lang, reason) => say(lang, 'stats.account.fallback') + ' · ' + reason;
  for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang);
    for (const records of ['deleting', 'blocked']) {
      await commit(page, {v2: marked('s-1', undefined, '3'), records});
      await noteIs(page, why(lang, removed(lang, records)));
    }
  }
  await page.evaluate(() => setLanguage('zh'));
  const offered = () => panel.locator('[data-scope]:visible').evaluateAll(all => all.map(el => el.dataset.scope));
  // Who is signed in comes first; other states add nothing to guess from.
  for (const [status, reason] of [['conflict', 'whyConflict'], ['disabled', 'whyOff'], ['pending', 'whyRestoring']]) {
    await commit(page, {v2: marked('s-1', undefined, '3'), status, records: status === 'pending' ? 'unavailable' : 'blocked'});
    await noteIs(page, fell('zh', 'account.' + reason));
  }
  await commit(page, {v2: marked('s-1', undefined, '3'), status: 'signedOut', records: 'blocked'});
  await noteIs(page, '');
  assert.deepEqual(await offered(), ['session', 'device']);
  // The account sync calls an expired sign-in signed out; the account keeps its place all the same.
  await commit(page, {v2: marked('s-1', undefined, '3'), status: 'signedOut', records: 'expired'});
  await noteIs(page, fell('zh', 'account.whyExpired'));
  assert.deepEqual(await offered(), ['account', 'session', 'device']);
  for (const records of ['unavailable', 'later', undefined]) {
    await commit(page, {v2: marked('s-1', undefined, '3'), records});
    await noteIs(page, fell('zh'));
  }
  // Chosen by name, the account says the same in its own place and is not read.
  await panel.locator('[data-scope=account]').click();
  await panel.locator('.stats-state').getByText(say('zh', 'stats.account.unavailable'), {exact: true}).waitFor();
  assert.deepEqual([(await view(panel)).scope, await panel.locator('[data-range]:visible').count()], ['account', 0]);
  await panel.locator('[data-scope=device]').click(); await view(panel); assert.equal(requests.pop(), '?range=all');
  assert.deepEqual([requests, (await view(panel)).scope], [['?range=all'], 'device'], 'only the device report was read');
  assert.equal(await page.evaluate(() => renderSignatureForData(state.data)), signature, 'the workspace is not redrawn');
  // The sign-in was lost meanwhile: nothing returns by itself.
  await commit(page, {v2: marked('s-1', 'a-2'), records: 'ready'});
  await staysAway(page, panel, requests);
});

// An account sheet of one sign-in, and the snapshots around a deletion.
async function deletion(t) {
  const opened = await openAccount(t, 'host'), {page, panel, requests} = opened;
  const sync = (over = {}) => page.evaluate(over => ({state_epoch: over.epoch ?? state.data.state_epoch,
    user_sync: {...state.data.user_sync, generation: over.generation ?? state.data.user_sync.generation}}), over);
  const say2 = async (v2, records, over = {}) => commit(page, {v2, records, status: over.status ?? 'ready', extra: await sync(over)});
  // What the Host answers carries the revision of its latest snapshot.
  const reply = {revision: '2', change: () => {}};
  opened.hold.patch = data => { if (data.access_revision) data.access_revision = reply.revision; if (data.scope === 'account') reply.change(data); };
  return {...opened, reply,
    gone: async (over) => { await say2(marked('s-1', undefined, '3'), 'deleting', over); await accountGone(panel); await view(panel); requests.length = 0; },
    away: over => say2(marked('s-1', undefined, '4'), 'unavailable', over),
    done: (mark, over, revision = '5') => { reply.revision = revision; return say2(marked('s-1', mark, revision), 'ready', over); }};
}
const returned = async panel => { await panel.locator('[data-scope=account][aria-pressed=true]').waitFor({timeout: 5000}); return view(panel); };
async function staysAway(page, panel, requests) {
  requests.length = 0;
  await page.waitForTimeout(400);
  assert.equal((await view(panel)).scope, 'device');
  assert.deepEqual(requests.filter(q => q.includes('scope=account')), [], 'no account was read');
}

test('the account returns by itself once its records are deleted, unless the reader has moved on', {skip, timeout: 120000}, async t => {
  const {page, panel, requests, reply, gone, away, done} = await deletion(t), said = panel.locator('[data-arrival]');
  assert.equal(await said.textContent(), '');
  await panel.locator('.stats-profile').selectOption('profile-b');
  assert.equal((await view(panel)).plays, '4');
  await gone();
  // The deleted profile and its plays are missing from what the Host says now.
  reply.change = data => { data.totals.plays = 2; data.profiles = data.profiles.filter(p => p.handle !== 'profile-b'); };
  await done('a-2');
  const now = await returned(panel);
  assert.deepEqual([now.scope, now.plays, now.profiles.includes('profile-b'), now.profiles.length > 1], ['account', '2', false, true]);
  assert.equal(await panel.locator('.stats-profile').inputValue(), '', 'no filter is left');
  assert.deepEqual([requests, await said.textContent()], [['?scope=account&range=all'], say('zh', 'stats.v2.arrived')]);
  // A deletion that was blocked first ends alike.
  await gone(); assert.equal(await said.textContent(), '');
  await commit(page, {v2: marked('s-1', undefined, '3'), records: 'blocked'}); await staysAway(page, panel, requests);
  await done('a-3'); await returned(panel); assert.equal(requests.length, 1);
  // Not after the reader has chosen something else, nor after any other loss.
  await gone(); await panel.locator('[data-scope=session]').click(); await view(panel);
  await done('a-4'); await noteIs(page, ''); await page.waitForTimeout(300);
  assert.equal((await view(panel)).scope, 'session');
  await panel.locator('[data-scope=account]').click(); await view(panel);
  await away(); await accountGone(panel); await done('a-5'); await noteIs(page, '');
  await staysAway(page, panel, requests);
});

test('writes that are used up for today are named beside the account and change nothing else', {skip, timeout: 60000}, async t => {
  for (const viewport of [DESKTOP, PHONE]) {
    const {page, panel, entry, requests} = await open(t, 'host', viewport);
    let paused = '';
    const time = at => page.evaluate(([at, today]) => { const day = new Date(Math.ceil(at / 60000) * 60000); return day.toLocaleString('zh-CN', {hour: '2-digit', minute: '2-digit', ...(day.toDateString() === new Date().toDateString() ? {} : {month: 'short', day: 'numeric'})}); }, [at]);
    const pause = (until, full = false) => page.evaluate(([until, full]) => {
      const previous = state.data;
      state.data = {...previous, user_sync: {...previous.user_sync, stats_v2_paused_until: until, stats_v2_storage_full: full, enabled: true}};
      BilikaraPlayStats.sync(previous, state.data); BilikaraUserSync.followStats();
    }, [until, full]);
    const lines = () => panel.locator('.stats-note').allTextContents();
    await commit(page, {v2: marked('s-1', 'a-1'), records: 'ready'}); await pause(null); await entry.click();
    const before = await shownView(panel), plain = await page.evaluate(() => renderSignatureForData(state.data));
    requests.length = 0;
    await page.evaluate(() => { window.card = document.querySelector('#play-stats .sc'); });
    const until = Date.now() + 1500; paused = say('zh', 'stats.v2.paused').replace('{time}', await time(until));
    await pause(until);
    await page.waitForFunction(text => [...document.querySelectorAll('#play-stats .stats-note')].some(n => n.textContent === text), paused);
    const during = await shownView(panel);
    assert.deepEqual([during.plays, during.scope, during.notes.filter(n => n !== paused), requests.length], [before.plays, 'account', before.notes, 0]);
    assert.ok(await page.evaluate(() => window.card.isConnected && document.querySelector('#play-stats .sc') === window.card), 'the cards stay');
    assert.equal(await page.evaluate(() => renderSignatureForData(state.data)), plain, 'the workspace is not redrawn');
    // It goes at that time without another snapshot.
    await page.waitForFunction(text => !document.querySelector('#play-stats .stats-notes').textContent.includes(text), paused, {timeout: 5000});
    assert.deepEqual([await lines(), requests.length], [before.notes, 0]);
    // A full service takes the same place and comes first.
    const full = say('zh', 'stats.v2.storageFull');
    await pause(Date.now() + 3600000, true);
    await page.waitForFunction(text => [...document.querySelectorAll('#play-stats .stats-note')].some(n => n.textContent === text), full);
    assert.deepEqual([(await lines()).filter(n => n !== full), requests.length], [before.notes, 0]);
    assert.equal(await page.evaluate(() => renderSignatureForData(state.data)), plain, 'the workspace is not redrawn');
    // This device alone knows nothing of it.
    await panel.locator('[data-scope=device]').click();
    await page.waitForFunction(() => document.querySelector('#play-stats [data-scope=device]').getAttribute('aria-pressed') === 'true');
    assert.ok(!(await lines()).some(n => [paused, full].includes(n)));
  }
});

test('a deletion that waits for the next day says that it was taken, and when it goes on', {skip, timeout: 120000}, async t => {
  for (const [viewport, options] of [[DESKTOP, {}], [{width: 320, height: 568}, {phoneHost: true}]]) {
    const {page, panel, entry} = await open(t, 'host', viewport, options);
    const wait = (until, full = false) => page.evaluate(([until, full]) => {
      const previous = state.data;
      state.data = {...previous, user_sync: {...previous.user_sync, enabled: true, stats_v2_paused_until: until, stats_v2_storage_full: full}};
      BilikaraPlayStats.sync(previous, state.data); BilikaraUserSync.followStats();
    }, [until, full]);
    const until = await page.evaluate(() => { const at = new Date(); at.setDate(at.getDate() + 1); at.setHours(9, 6, 20, 0); return at.getTime(); });
    await commit(page, {v2: marked('s-1', 'a-1'), records: 'ready'}); await entry.click(); await view(panel);
    await commit(page, {v2: marked('s-1', undefined, '3'), records: 'deleting'}); await accountGone(panel);
    const seen = text => page.waitForFunction(text => [...document.querySelectorAll('#play-stats .stats-note')].filter(n => n.textContent.includes(text)).length === 1, text);
    await wait(until, true);
    for (const [lang, locale] of [['en', 'en-US'], ['ja', 'ja-JP'], ['zh', 'zh-CN']]) {
      await page.evaluate(lang => setLanguage(lang), lang);
      const time = await page.evaluate(([until, locale]) => new Date(Math.ceil(until / 60000) * 60000).toLocaleString(locale, {month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit'}), [until, locale]);
      const text = say(lang, 'stats.v2.pausedDeleting').replace('{time}', time);
      await seen(text);
      const notes = await panel.locator('.stats-note').allTextContents(), fallback = options.phoneHost ? '' : say(lang, 'stats.account.fallback') + ' · ';
      assert.deepEqual(notes, [fallback + text], 'said once, without the other reasons');
      assert.ok(await panel.evaluate(el => el.scrollWidth <= el.clientWidth && [...el.querySelectorAll('.stats-note')].every(n => n.scrollWidth <= n.clientWidth)), lang);
    }
    // The account's own place says it as well.
    await panel.locator('[data-scope=account]').click();
    await panel.locator('.stats-state').getByText(/09:07/).waitFor();
    assert.match(await panel.locator('.stats-state').textContent(), /删除已收到，最迟 .*月\d+日 09:07 继续/);
    // At that time the deletion runs again, with the ordinary words.
    await panel.locator('[data-scope=device]').click(); await view(panel);
    await wait(Date.now() + 700);
    await page.waitForFunction(() => /删除已收到/.test(document.querySelector('#play-stats').textContent));
    await page.waitForFunction(() => !/删除已收到|额度/.test(document.querySelector('#play-stats').textContent), null, {timeout: 5000});
  }
});

test('a deletion the service refused returns the same numbers and claims no success', {skip, timeout: 60000}, async t => {
  const {page, panel, requests, gone, done} = await deletion(t), before = await view(panel);
  await gone(); await done('a-2');
  const after = await returned(panel);
  assert.deepEqual([after.scope, after.plays, after.profiles, requests.length], ['account', before.plays, before.profiles, 1]);
  assert.equal(await panel.locator('[data-arrival]').textContent(), say('zh', 'stats.v2.arrived'));
  assert.doesNotMatch(await panel.locator('.stats-notes').textContent(), /删/);
  assert.equal(await page.evaluate(() => /删除成功|已删除/.test(document.getElementById('play-stats').textContent)), false);
});

for (const [name, steps] of [
  ['signing out and another account', async x => { await x.away({generation: 902, status: 'signedOut'}); await x.done('b-1', {generation: 903}, '9'); }],
  ['another account at once', x => x.done('b-1', {generation: 902}, '9')],
  ['another Host with equal marks', x => x.done('a-2', {epoch: 'another-epoch'}, '3')],
  ['a conflict of the same sign-in', async x => { await x.away({status: 'conflict'}); await x.done('a-2'); }],
  ['another account that is deleting as well', async x => { await x.gone({generation: 902}); await x.done('b-1', {generation: 902}, '9'); }],
]) test('after a deletion the sheet does not turn to the account by itself: ' + name, {skip, timeout: 60000}, async t => {
  const x = await deletion(t);
  await x.gone(); await steps(x); await noteIs(x.page, '');
  await staysAway(x.page, x.panel, x.requests);
  // It can still be chosen.
  await x.panel.locator('[data-scope=account]').click();
  assert.equal((await view(x.panel)).scope, 'account');
});

test('an account replaced by another one that is deleting is not waited for', {skip, timeout: 60000}, async t => {
  const {page, panel, requests, gone, done} = await deletion(t);
  await gone({generation: 902}); await done('b-1', {generation: 902}, '9'); await noteIs(page, '');
  await staysAway(page, panel, requests);
});

for (const first of ['scoped records', 'the page\'s own request']) test(`two deletions end with one return, ${first} first`, {skip, timeout: 60000}, async t => {
  const {page, panel, requests, gone, done} = await deletion(t), own = active => page.evaluate(active => BilikaraPlayStats.deleting(active), active);
  await own(true); await own(true); await gone();
  if (first === 'scoped records') {
    await done('a-2'); await staysAway(page, panel, requests);
    await own(false); await staysAway(page, panel, requests);
    await own(false);
  } else {
    await own(false); await own(false); await staysAway(page, panel, requests);
    await done('a-2');
  }
  assert.equal((await returned(panel)).scope, 'account');
  await page.waitForTimeout(400);
  assert.deepEqual(requests, ['?scope=account&range=all'], 'read once');
  // Once is all: the next loss without a deletion does not bring it back.
  await commit(page, {v2: marked('s-1', undefined, '6'), records: 'unavailable'}); await accountGone(panel);
  await done('a-3', {}, '7'); await noteIs(page, ''); await staysAway(page, panel, requests);
});

test('a choice made while the page still deletes is kept when it ends', {skip, timeout: 60000}, async t => {
  const {page, panel, requests, gone, done} = await deletion(t), own = active => page.evaluate(active => BilikaraPlayStats.deleting(active), active);
  await own(true); await gone(); await done('a-2'); await noteIs(page, '');
  await panel.locator('[data-range="30d"]').click(); await view(panel);
  await own(false); await staysAway(page, panel, requests);
  assert.equal((await view(panel)).range, '30d');
});

test('this page hides scoped account records while it deletes from them', {skip, timeout: 60000}, async t => {
  const {page, panel, requests} = await openAccount(t, 'host');
  await panel.locator('.stats-profile').selectOption('profile-b'); await view(panel);
  requests.length = 0;
  await page.evaluate(() => BilikaraPlayStats.deleting(true));
  assert.deepEqual(await accountGone(panel), [0, false]);
  assert.equal(await panel.locator('.sc').count(), 0);
  await commit(page, {v2: marked('s-1', 'a-2'), records: 'ready'}); await page.waitForTimeout(400);
  assert.deepEqual([requests, await panel.locator('.sc').count()], [[], 0]);
  await page.evaluate(() => BilikaraPlayStats.deleting(false));
  assert.deepEqual([(await view(panel)).plays, requests], ['6', ['?scope=account&range=all']]);
});

test('an outdated account read is followed by the Host\'s snapshot, then by its new mark', {skip, timeout: 60000}, async t => {
  const {page, panel, hold, requests} = await openAccount(t, 'host');
  const refuse = async () => { requests.length = 0; await panel.locator(`[data-range="${(await view(panel)).range === 'all' ? '30d' : 'all'}"]`).click(); };
  // The snapshot brings the next mark: one more read, without a word.
  await page.evaluate(next => { window.fetched = 0; window.said = [];
    state.statePollInFlight = true; // the page's own polling stays out of the count
    new MutationObserver(() => { const n = document.querySelector('#play-stats .stats-state > p'); if (n) said.push(n.textContent); }).observe(document.body, {childList: true, subtree: true});
    fetchState = async () => { fetched++; if (window.broken) throw new Error('offline'); if (!next) return false;
      const previous = state.data, data = {...previous, capabilities: {...previous.capabilities, stats_v2: next}}; next = null;
      BilikaraPlayStats.sync(previous, data); state.data = data; return true; }; }, marked('s-1', 'a-1', '3'));
  hold.patch = data => { if (data.scope === 'account') data.access_revision = '3'; };
  hold.status = {status: 409, code: 'access_changed', once: true};
  await refuse();
  assert.equal((await view(panel)).range, '30d');
  await page.waitForTimeout(600);
  assert.deepEqual([requests.length, await page.evaluate(() => [fetched, [...new Set(said)]])], [2, [1, [say('zh', 'stats.loading')]]]);
  // The Host confirms the same marks: what no mark shows has passed by then.
  hold.status = {status: 409, code: 'access_changed', once: true};
  await refuse();
  assert.equal((await view(panel)).range, 'all');
  assert.deepEqual([requests.length, await page.evaluate(() => fetched)], [2, 2]);
  // Without a snapshot nothing confirms the refused mark, and it is not sent again.
  await page.evaluate(() => { broken = true; });
  hold.status = {status: 409, code: 'access_changed', once: true};
  await refuse();
  await panel.getByText(say('zh', 'stats.account.changed'), {exact: true}).waitFor();
  await page.waitForTimeout(1200);
  assert.deepEqual([requests.length, await panel.locator('.sc').count()], [1, 0]);
  await commit(page, {v2: marked('s-1', 'a-2', '3')});
  assert.equal((await view(panel)).range, '30d', 'the next change is read');
});

test('refused account reads are counted, come one at a time and end with their view', {skip, timeout: 120000}, async t => {
  for (const role of ['host', 'remote']) {
    const {page, panel, entry, hold, requests} = await openAccount(t, role);
    const account = () => requests.filter(q => q.includes('scope=account')).length;
    // Waits are a tenth as long. A snapshot takes a while and brings no new mark.
    await page.evaluate(() => {
      const later = setTimeout, real = fetch; window.running = window.most = 0; window.order = '';
      window.setTimeout = (run, ms, ...args) => later(run, ms / 10, ...args);
      window.fetch = async (url, init) => {
        if (!String(url).includes('/api/stats/summary')) return real(url, init);
        // An aborted read is over at once, before its promise says so.
        let over = false;
        const end = () => { if (!over) { over = true; running--; } };
        init.signal.addEventListener('abort', end);
        most = Math.max(most, ++running); order += 'r';
        try { return await real(url, init); } finally { end(); }
      };
      state.statePollInFlight = true; // the page's own polling stays out of the count
      fetchState = async () => { order += 's'; await new Promise(done => later(done, 150)); return false; };
    });
    const other = role === 'host' ? 'device' : 'session';
    const refuse = async () => {
      hold.status = {status: 409, code: 'access_changed', scope: 'account'};
      requests.length = 0;
      await panel.locator('[data-range="30d"]').click();
    };
    const back = async () => {
      hold.status = null;
      if (!await panel.count()) await entry.click();
      await view(panel);
      if ((await view(panel)).scope !== 'account') { await panel.locator('[data-scope=account]').click(); await view(panel); }
    };
    // Left during the first snapshot, and later between two reads.
    for (const reads of [1, 3]) for (const [own, leave] of [[0, () => shut(panel)], [1, () => panel.locator(`[data-scope=${other}]`).click()]]) {
      await refuse();
      await waitFor(() => account() === reads, `${role}: ${reads} reads`);
      await leave();
      const count = account();
      await page.waitForTimeout(1200);
      // The next view reads once for itself.
      assert.deepEqual([account(), requests.length - account()], [count, own], `${role} after ${reads}: nothing is read for a view that is gone`);
      await back();
    }
    // A reader who stays gets a word after seven reads.
    await page.evaluate(() => { order = ''; });
    await refuse();
    await panel.getByText(say('zh', 'stats.account.changed'), {exact: true}).waitFor();
    await page.waitForTimeout(1200);
    assert.deepEqual([account(), await page.evaluate(() => most)], [7, 1], role);
    if (role === 'host') assert.match(await page.evaluate(() => order), /^(rs+){7}$/, 'each refusal asks for the snapshot first');
  }
});

test('a view that keeps changing stops retrying and says so', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, hold, requests} = await open(t, 'host', DESKTOP);
  await commit(page, {v2: marked('s-1', 'a-1')});
  await page.evaluate(() => { const later = setTimeout; window.setTimeout = (run, ms, ...args) => later(run, Math.min(ms, 20), ...args); });
  hold.status = {status: 409, code: 'access_changed'};
  await entry.click();
  await panel.getByText(say('zh', 'stats.account.changed')).waitFor();
  assert.equal(requests.length, 7);
  await page.waitForTimeout(150);
  assert.equal(requests.length, 7, 'only the reader starts another round');
  hold.status = null;
  await panel.locator('[data-act=retry]').click();
  assert.equal((await view(panel)).plays, '6');
});

const accountGone = (panel, words = ['Test B']) => panel.evaluate((el, words) => [el.querySelectorAll('option').length, words.some(word => el.textContent.includes(word))], words);
async function openAccount(t, role, v2 = marked('s-1', 'a-1')) {
  const view1 = await open(t, role, role === 'host' ? DESKTOP : PHONE);
  await commit(view1.page, {v2});
  await view1.entry.click();
  await view(view1.panel);
  if (role === 'remote') { await view1.panel.locator('[data-scope=account]').click(); await view(view1.panel); }
  assert.equal((await view(view1.panel)).scope, 'account');
  return view1;
}

test('once a Host has marked its data, missing or malformed marks grant no account', {skip, timeout: 180000}, async t => {
  const unmarked = {session: true, account: true, access_revision: '2'};
  for (const role of ['host', 'remote']) {
    // Both marks vanish while the grant and its revision stay as they were.
    let s = await openAccount(t, role);
    await commit(s.page, {v2: unmarked});
    assert.deepEqual(await accountGone(s.panel), [0, false], role);
    assert.notEqual((await view(s.panel)).scope, 'account', role);
    await shut(s.panel);
    await s.entry.click();
    assert.notEqual((await view(s.panel)).scope, 'account', role + ' reopened');
    // A Host that never marked its data keeps its account.
    s = await openAccount(t, role, unmarked);
    // A present but malformed mark counts as a missing one, even as the first.
    for (const bad of [{session_revision: '', account_revision: ''}, {session_revision: 's', account_revision: ''}, {session_revision: '', account_revision: 'a'},
      {session_revision: 7, account_revision: 7}, {session_revision: 's', account_revision: null}]) {
      await commit(s.page, {v2: unmarked});
      await commit(s.page, {v2: {...unmarked, ...bad}});
      assert.deepEqual(await accountGone(s.panel), [0, false], role + JSON.stringify(bad));
      assert.notEqual((await view(s.panel)).scope, 'account', role + JSON.stringify(bad));
    }
  }
});

test('a new Host epoch drops the account view and its filter under the same access revision', {skip, timeout: 120000}, async t => {
  for (const role of ['host', 'remote']) {
    const {page, panel, hold, requests} = await openAccount(t, role);
    await panel.locator('.stats-profile').selectOption('profile-b');
    await view(panel);
    const release = gate(hold);
    requests.length = 0;
    await commit(page, {v2: marked('s-1', 'a-1'), extra: {state_epoch: 'another-host'}});
    assert.deepEqual(await accountGone(panel), [0, false], role);
    assert.equal(await panel.locator('.stats-body').innerText(), say('zh', 'stats.account.changing'), role);
    await waitFor(() => requests.length === 1, 'the new Host is read');
    assert.deepEqual(requests, ['?scope=account&range=all'], role);
    release();
    assert.equal((await view(panel)).plays, '6', role);
  }
});

test('few plays, tag coverage and partial clocks are stated together', {skip, timeout: 120000}, async t => {
  for (const [role, viewport] of [['host', DESKTOP], ['remote', {width: 320, height: 568}]]) {
    const {page, panel, entry, hold} = await open(t, role, viewport);
    hold.patch = data => {
      Object.assign(data, {tag_unavailable: false, tag_coverage: 2 / 3, availability: {top_tags: 'partial', night_owl: 'partial'}, top_tags: [{rank: 1, tag: 'J-POP', count: 2}]});
      data.totals.plays = 3;
    };
    await commit(page, {v2: sessionOnly()});
    await entry.click();
    await toSession(panel, role);
    for (const lang of LANGS) {
      await page.evaluate(lang => setLanguage(lang), lang);
      const few = say(lang, 'stats.few'), chips = card => panel.locator(`.sc--${card}`).evaluate(el => {
        const frame = el.getBoundingClientRect(), all = [...el.querySelectorAll('.chip-few')], box = all.map(n => n.getBoundingClientRect());
        return {text: all.map(n => n.textContent), fits: all.every(n => n.scrollWidth <= n.clientWidth + 1) && box.every(r => r.left >= frame.left && r.right <= frame.right + .5),
          apart: box.every((r, i) => !i || r.top >= box[i - 1].bottom)};
      });
      for (const [card, text] of [['tag', say(lang, 'stats.v2.tagCoverage').replace('{percent}', '66')], ['night', say(lang, 'stats.v2.partialClock')]]) {
        assert.deepEqual(await chips(card), {text: [few, text], fits: true, apart: true}, role + lang + card);
      }
    }
  }
});

test('leaving the page closes the sheet completely, however often', {skip, timeout: 120000}, async t => {
  const {page, panel, entry} = await open(t, 'remote', {width: 1000, height: 760}, {hasTouch: true});
  await commit(page, {v2: marked('s-1', 'a-1')});
  await page.evaluate(() => {
    // Net listeners and observers left behind by the sheet.
    window.live = 0;
    const {addEventListener: add, removeEventListener: remove} = EventTarget.prototype, shared = target => target === window || target === document || target.classList?.contains('stats-body');
    const seen = new Map(), key = (target, type, handler, options) => { const k = `${type}|${Boolean(options?.capture ?? options)}`; const m = seen.get(target) || seen.set(target, new Map()).get(target); return [m, k, handler]; };
    EventTarget.prototype.addEventListener = function (type, handler, options) {
      if (shared(this) && !options?.once && !options?.signal) { const [m, k] = key(this, type, handler, options), set = m.get(k) || m.set(k, new Set()).get(k); if (!set.has(handler)) { set.add(handler); live++; } }
      return add.call(this, type, handler, options);
    };
    EventTarget.prototype.removeEventListener = function (type, handler, options) {
      const m = seen.get(this), set = m?.get(`${type}|${Boolean(options?.capture ?? options)}`);
      if (set?.delete(handler)) live--;
      return remove.call(this, type, handler, options);
    };
    const observe = MutationObserver.prototype.observe, disconnect = MutationObserver.prototype.disconnect, active = new Set();
    MutationObserver.prototype.observe = function (...args) { if (!active.has(this)) { active.add(this); live++; } return observe.apply(this, args); };
    MutationObserver.prototype.disconnect = function () { if (active.delete(this)) live--; return disconnect.call(this); };
  });
  const counts = [];
  for (let i = 0; i < 20; i++) {
    await entry.click();
    await panel.locator('.sc--intro').waitFor();
    await page.evaluate(() => BilikaraPlayStats.dispose());
    assert.equal(await panel.count(), 0);
    assert.equal(await entry.getAttribute('aria-expanded'), 'false');
    counts.push(await page.evaluate(() => live));
  }
  assert.equal(new Set(counts).size, 1, JSON.stringify(counts));
});

test('a reply from before an account change is never shown, and constant changes neither hang nor flood', {skip, timeout: 120000}, async t => {
  const {page, panel, hold, requests} = await openAccount(t, 'host');
  const named = title => data => { if (data.scope === 'account') data.top_songs[0].title = title; };
  await watch(page, ['WITHDRAWN']);
  // A profile was removed while the read was under way.
  hold.patch = named('WITHDRAWN');
  const release = gate(hold);
  await panel.locator('[data-range="30d"]').click();
  await waitFor(() => requests.at(-1) === '?scope=account&range=30d', 'the read starts');
  const start = requests.length;
  await page.evaluate(() => { window.arrived = 0; const parse = Response.prototype.json; Response.prototype.json = async function () { const value = await parse.call(this); if (value?.data?.scope === 'account') arrived++; return value; }; });
  for (const mark of ['a-2', 'a-3']) await commit(page, {v2: marked('s-1', mark)});
  // The first answer was made before the removal; the next one is current.
  const old = page.waitForFunction(() => arrived === 1);
  release();
  await old;
  hold.patch = named('CURRENT');
  await page.waitForFunction(() => document.querySelector('#play-stats').textContent.includes('CURRENT'));
  await page.waitForTimeout(500);
  assert.deepEqual([requests.length - start, await page.evaluate(() => window.leaks)], [1, []], 'one more read');
  // Every answer is out of date before it arrives.
  await page.evaluate(() => { const real = fetch; let n = 0; window.fetch = async (url, init) => {
    const answer = await real(url, init);
    if (String(url).includes('scope=account') && !window.calm) { const next = {...state.data, capabilities: {...state.data.capabilities, stats_v2: {...state.data.capabilities.stats_v2, account_revision: 'n-' + ++n}}}; BilikaraPlayStats.sync(state.data, next); state.data = next; }
    return answer; }; });
  requests.length = 0;
  const began = Date.now();
  await panel.locator('[data-range="all"]').click();
  await panel.getByText(say('zh', 'stats.account.changed')).waitFor({timeout: 30000});
  assert.ok(requests.length <= 6, `${requests.length} reads in ${Date.now() - began} ms`);
  assert.equal(await panel.locator('.sc').count(), 0);
  // It settles by the reader's hand or by itself.
  await page.evaluate(() => { window.calm = true; });
  await panel.locator('[data-act=retry]').click();
  assert.equal((await view(panel)).plays, '6');
});

test('clearing the account releases an unfinished or suppressed swipe', {skip: skip || ENGINE === 'webkit' && 'Real touch input needs Chromium', timeout: 120000}, async t => {
  const {page, panel, entry} = await open(t, 'host', DESKTOP, {hasTouch: true});
  await page.evaluate(() => { const bind = BilikaraSubTabSwipe.bind; window.cancelled = 0;
    BilikaraSubTabSwipe.bind = (root, options) => { const handle = bind(root, options); if (!root.classList.contains('stats-body')) return handle; const cancel = handle.cancel; return {...handle, cancel() { cancelled++; cancel(); }}; }; });
  await commit(page, {v2: marked('s-1', 'a-1')});
  await entry.click();
  await view(panel);
  const cdp = await page.context().newCDPSession(page), box = await panel.locator('.sc--intro').boundingBox(), x = box.x + box.width / 2, y = box.y + 60;
  await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x, y}]});
  await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{x: x - 12, y}]});
  await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{x: x - 19, y}]});
  await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
  assert.equal((await view(panel)).range, 'all', 'the drag was too short to turn');
  await page.evaluate(() => { cancelled = 0; });
  await commit(page, {v2: marked('s-1')});
  assert.ok(await page.evaluate(() => cancelled) >= 1);
});

test('a reconnected Remote offers the account only with a snapshot from this connection', {skip, timeout: 120000}, async t => {
  const {page, panel, requests} = await openAccount(t, 'remote');
  // The page's own stream code over a scripted source.
  await page.evaluate(() => {
    window.EventSource = class { constructor() { window.stream = this; this.on = {}; this.readyState = 1; } addEventListener(type, run) { (this.on[type] ||= []).push(run); } close() {}
      emit(type, data, more = {}) { for (const run of this.on[type] || []) run({type, data: JSON.stringify(data), ...more}); } };
    clearTimeout(state.eventStreamReconnectTimer);
  });
  const reconnect = () => page.evaluate(() => { (0, eval)(window.streamCode); connectStateStream(); });
  await page.evaluate(code => { window.streamCode = code; }, 'window.connectStateStream = window.realStateStream');
  await reconnect();
  assert.deepEqual(await accountGone(panel), [0, false], 'a lost connection locks the account');
  const shown = () => panel.locator('[data-scope=account]').isVisible();
  // The public transport repeats what the previous connection knew.
  await page.evaluate(() => stream.emit('state', state.data, {replayed: true}));
  assert.equal(await page.evaluate(() => state.remoteConnectionPhase), 'connected', 'the queue and playback behave as before');
  await view(panel);
  assert.equal(await shown(), false);
  // An older frame of a LAN Host does not count either.
  await page.evaluate(() => stream.emit('state', {...state.data, state_revision: state.data.state_revision - 1}));
  assert.equal(await shown(), false);
  requests.length = 0;
  await page.evaluate(() => stream.emit('state', state.data));
  await page.waitForFunction(() => document.querySelector('#play-stats [data-scope=account]')?.getClientRects().length);
  assert.deepEqual(requests, [], 'this session stays as it was read');
  await panel.locator('[data-scope=account]').click();
  assert.equal((await view(panel)).plays, '6');
});

test('a LAN Remote unlocks the account with the first frame of its new stream', {skip, timeout: 120000}, async t => {
  const {page, panel, hold} = await openAccount(t, 'remote');
  hold.stream = true;
  // The Host's real stream; only its capability is a fixture.
  await page.evaluate(v2 => {
    const Stream = EventSource;
    window.frames = 0;
    window.EventSource = function (url) {
      const source = window.stream = new Stream(url), add = source.addEventListener.bind(source);
      source.addEventListener = (type, run) => add(type, type !== 'state' ? run : event => {
        const data = JSON.parse(event.data); data.capabilities = {...data.capabilities, stats_v2: v2}; frames++;
        run({type, data: JSON.stringify(data)});
      });
      return source;
    };
    connectStateStream = realStateStream;
    connectStateStream();
  }, marked('s-1', 'a-1'));
  const offered = () => page.waitForFunction(() => frames > 0 && document.querySelector('#play-stats [data-scope=account]')?.getClientRects().length);
  await offered();
  await panel.locator('[data-scope=account]').click();
  await view(panel);
  await page.evaluate(() => { frames = 0; stream.dispatchEvent(new Event('error')); });
  assert.deepEqual(await accountGone(panel), [0, false]);
  assert.equal(await panel.locator('[data-scope=account]').isVisible(), false);
  await offered();
});

test('a sheet opened while disconnected waits for the Host and then reads once', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, requests} = await open(t, 'remote', PHONE);
  await commit(page, {v2: marked('s-1', 'a-1')});
  await page.evaluate(() => setRemoteConnectionPhase('reconnecting'));
  for (let i = 0; i < 2; i++) {
    await entry.click();
    assert.equal(await panel.locator('.stats-body:not([aria-busy]) [role=status]').innerText(), say('zh', 'stats.v2.disconnected'));
    if (!i) await shut(panel);
  }
  await commit(page, {v2: marked('s-2', 'a-2')});
  await page.waitForTimeout(350);
  assert.deepEqual(requests, []);
  await page.evaluate(() => { setRemoteConnectionPhase('connected'); BilikaraPlayStats.confirm(true); });
  assert.equal((await view(panel)).plays, '3');
  await page.waitForTimeout(350);
  assert.deepEqual(requests, ['?scope=session']);
});

test('a revoked sheet that is still closing drops its account cards immediately', {skip, timeout: 120000}, async t => {
  const {page, panel, entry} = await open(t, 'host', DESKTOP, {motion: 'no-preference'});
  await commit(page, {v2: shared()});
  await entry.click();
  await view(panel);
  const left = await page.evaluate(() => new Promise(resolve => {
    const panel = document.querySelector('#play-stats');
    panel.querySelector('[data-act=close]').click();
    const closing = panel.classList.contains('is-leaving') && panel.querySelectorAll('.sc').length > 0;
    const next = {...state.data, capabilities: {...state.data.capabilities, stats_v2: {session: true, account: false, access_revision: '9'}}};
    BilikaraPlayStats.sync(state.data, next);
    state.data = next;
    queueMicrotask(() => queueMicrotask(() => resolve({closing, connected: panel.isConnected, cards: panel.querySelectorAll('.sc,option').length, focus: document.activeElement?.id})));
  }));
  assert.deepEqual(left, {closing: true, connected: false, cards: 0, focus: 'history-stats-button'});
});

test('losing the Host connection ends the account view and keeps this session, marked as earlier', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, requests} = await open(t, 'remote', PHONE);
  const phase = name => page.evaluate(name => setRemoteConnectionPhase(name), name);
  await commit(page, {v2: shared()});
  await entry.click();
  await panel.locator('[data-scope=account]').click();
  await view(panel);
  await phase('reconnecting');
  assert.equal(await panel.locator('.stats-body').innerText(), say('zh', 'stats.v2.disconnected'));
  assert.equal(await panel.locator('.sc, .stats-profile option').count(), 0);
  assert.equal(await panel.evaluate(el => el.contains(document.activeElement)), true, 'focus stays inside the sheet');
  await phase('connected');
  let v = await view(panel);
  assert.deepEqual([v.scope, v.plays], ['session-only', '3'], 'no snapshot of this connection yet');
  requests.length = 0;
  await page.evaluate(() => BilikaraPlayStats.confirm(true));
  assert.equal((await view(panel)).scope, 'session');
  await phase('reconnecting');
  v = await view(panel);
  assert.deepEqual([v.plays, v.scope, v.notes], ['3', 'session-only', [say('zh', 'stats.v2.disconnectedNote')]]);
  await phase('connected');
  await noteIs(page, '');
  assert.deepEqual(requests, ['?scope=session'], 'one read after reconnecting');
  await page.evaluate(() => BilikaraPlayStats.dispose());
  await panel.waitFor({state: 'detached'});
});

test('each refusal names its own state, without a number, in three languages', {skip, timeout: 180000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', DESKTOP);
  for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang);
    for (const [v2, status, code, key, retry] of [
      [shared(), 426, 'stats_upgrade_required', 'stats.v2.upgrade', 0],
      [sessionOnly(), 403, 'stats_forbidden', 'stats.v2.forbidden', 1],
      [shared(), 503, 'account_unavailable', 'stats.account.unavailable', 1],
      [sessionOnly(), 503, 'stats_unavailable', 'stats.v2.statsUnavailable', 1],
      // A status without a known code is a failed request, not a guessed cause.
      [sessionOnly(), 400, 'invalid_stats_query', 'stats.v2.invalidQuery', 1],
      [sessionOnly(), 503, 'other', 'error.requestFailed', 1],
      [sessionOnly(), 403, undefined, 'error.requestFailed', 1],
      [shared(), 500, 'internal', 'error.requestFailed', 1],
    ]) {
      await commit(page, {v2});
      hold.status = {status, code};
      await entry.click();
      if (v2.account) await view(panel); else await toSession(panel, 'host');
      const body = await panel.locator('.stats-body').evaluate(el => ({text: el.querySelector('p').innerText, role: el.querySelector('p').getAttribute('role'), all: el.innerText,
        retry: el.querySelectorAll('[data-act=retry]').length, cards: el.querySelectorAll('.sc,[data-to]').length}));
      const detail = JSON.stringify({lang, status, code, body});
      assert.equal(body.text, say(lang, key), detail);
      assert.equal(body.role, key === 'error.requestFailed' ? 'alert' : 'status', detail);
      assert.deepEqual([body.retry, body.cards, /\d/.test(body.all)], [retry, 0, false], detail);
      hold.status = null;
      if (retry) {
        await panel.locator('[data-act=retry]').click();
        assert.ok((await view(panel)).cards.includes('intro'), detail);
      }
      await shut(panel);
    }
  }
});

test('an account the Host refuses falls back; a busy one comes back by itself', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, hold, requests} = await open(t, 'remote', PHONE);
  await commit(page, {v2: shared()});
  await entry.click();
  await view(panel);
  hold.status = {status: 403, code: 'stats_forbidden', scope: 'account'};
  await panel.locator('[data-scope=account]').click();
  await noteIs(page, say('zh', 'stats.v2.fallback'));
  let v = await view(panel);
  assert.deepEqual([v.scope, v.plays], ['session-only', '3'], 'the refused account is not offered again');
  hold.status = null;
  await commit(page, {v2: shared('3')});
  await noteIs(page, '');
  assert.equal((await view(panel)).scope, 'session', 'new access offers it again');

  hold.patch = data => { data.access_revision = '3'; };
  hold.status = {status: 503, code: 'account_unavailable', scope: 'account', once: true};
  await panel.locator('[data-scope=account]').click();
  await panel.getByText(say('zh', 'stats.account.unavailable')).waitFor();
  await page.waitForFunction(() => document.querySelector('#play-stats .sc--intro [data-to]')?.dataset.to === '6', null, {timeout: 8000});

  // An ordinary concurrent change answers 409; this session keeps its cards.
  await panel.locator('[data-scope=session]').click();
  await view(panel);
  requests.length = 0;
  hold.status = {status: 409, code: 'access_changed', once: true};
  await commit(page, {rows: [{item_id: 'one', threshold_reached: true, ended_at: 5}]});
  await waitFor(() => requests.length === 1, 'the refresh starts');
  assert.equal(await panel.locator('.sc--intro').count(), 1);
  await waitFor(() => requests.length === 2, 'and is read again');
  v = await view(panel);
  assert.deepEqual([v.plays, v.notes], ['3', []]);

  // A filter whose profile is gone returns to all profiles.
  await panel.locator('[data-scope=account]').click();
  await view(panel);
  hold.status = {status: 400, code: 'invalid_stats_query', once: true};
  await panel.locator('.stats-profile').selectOption('long-0');
  await waitFor(() => requests.at(-1) === '?scope=account&range=all' && requests.at(-2).endsWith('singer=long-0'), 'the filter is dropped');
  assert.equal((await view(panel)).plays, '6');
  assert.equal(await panel.locator('.stats-profile').inputValue(), '');
});

test('metrics the Host could not compute say so and never show zero', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', DESKTOP);
  await commit(page, {v2: sessionOnly()});
  const tiles = () => panel.locator('.sum-tile.t-none').evaluateAll(all => all.map(el => [el.querySelector('.v').textContent, el.querySelector('.m').textContent]));
  for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang);
    const missing = say(lang, 'stats.v2.unavailable');
    for (const [patch, expected, chips] of [
      [{night_owl: null, availability: {top_tags: 'no_catalog', night_owl: 'missing_clock'}}, [[missing, say(lang, 'stats.v2.noCatalog')], [missing, say(lang, 'stats.v2.missingClock')]], []],
      [{night_owl: null, availability: {top_tags: 'partial', night_owl: 'partial'}, tag_unavailable: true, tag_coverage: .3}, [[missing, say(lang, 'stats.v2.lowTagCoverage')], [missing, say(lang, 'stats.v2.partialClock')]], []],
      [{availability: {top_tags: 'partial', night_owl: 'partial'}, tag_unavailable: false, tag_coverage: .67, top_tags: [{rank: 1, tag: 'J-POP', count: 2}]}, [],
        [say(lang, 'stats.v2.tagCoverage').replace('{percent}', '67'), say(lang, 'stats.v2.partialClock')]],
      [{night_owl: null, availability: {}, tag_unavailable: false, tag_coverage: 1}, [[say(lang, 'stats.none'), '—'], [say(lang, 'stats.none'), '—']], []],
    ]) {
      hold.patch = data => { Object.assign(data, patch); data.totals.plays = 9; };
      await entry.click();
      await toSession(panel, 'host');
      assert.deepEqual(await tiles(), expected, lang);
      assert.deepEqual(await panel.locator('.chip-few').allTextContents(), chips, lang);
      assert.equal(await panel.locator('.sum-stats > div').count(), 3, 'a session has no session count');
      assert.ok(!/undefined|null|NaN/.test(await panel.textContent()));
      await shut(panel);
    }
  }
});

test('never synced, offline, empty and partial records stay distinct in three languages', {skip, timeout: 180000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', DESKTOP);
  await commit(page, {v2: shared()});
  const none = {plays: 0, distinct_songs: 0, distinct_singers: 0, unnamed_plays: 0, sessions: 0};
  const whole = {trimmed: false, partial_30d: false, partial_since_upgrade: false};
  for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang);
    const s = (key, n) => say(lang, 'stats.v2.' + key).replace('{n}', n), a = (key, n) => say(lang, 'stats.account.' + key).replace('{n}', n);
    const cases = [
      // [plays, sync, coverage, lifetime, title, note endings]
      [0, {as_of: null, pending: 2, offline: true}, whole, 0, s('waitT'), [s('neverSynced') + ' · ' + a('pending', 2), a('cannotSync')]],
      [0, {as_of: null, pending: 0, offline: false}, whole, 0, s('waitT'), [s('neverSynced')]],
      [0, {as_of: 1793491200, pending: 0, offline: false}, whole, 0, s('noPlays'), [s('confirmed', 0)]],
      [0, {as_of: 1793491200, pending: 0, offline: false}, {...whole, trimmed: true}, 12000, s('emptyKept'), [s('confirmed', '12,000'), s('window')]],
      [6, {as_of: 1793491200, pending: 3, offline: true}, {...whole, trimmed: true}, 12000, null, [a('pending', 3), s('offline'), s('window')]],
    ];
    for (const [plays, sync, coverage, confirmed_plays, title, notes] of cases) {
      hold.patch = data => {
        Object.assign(data, {sync, coverage, lifetime: {confirmed_plays}});
        if (!plays) Object.assign(data, {totals: none, top_songs: [], karaoke_king: [], night_owl: null});
      };
      await entry.click();
      const v = await view(panel), detail = JSON.stringify({lang, sync, v});
      if (title) assert.equal(await panel.locator('.sc--empty .sc-h').textContent(), title, detail);
      else assert.equal(v.plays, String(plays), detail);
      if (sync.as_of == null) assert.equal(await panel.locator('.stats-sub').textContent(), '', 'no period before the first sync');
      assert.equal(v.notes.length, notes.length, detail);
      notes.forEach((end, i) => assert.ok(v.notes[i].endsWith(end), detail + end));
      await shut(panel);
    }
    // An empty month still offers the whole period while it has plays.
    hold.patch = (data, q) => {
      if (q.get('range') !== '30d') return;
      Object.assign(data, {totals: none, top_songs: [], karaoke_king: [], night_owl: null, coverage: {...whole}});
    };
    await entry.click();
    await view(panel);
    await panel.locator('[data-range="30d"]').click();
    await panel.locator('.sc--empty [data-act=to-all]').click();
    assert.deepEqual([(await view(panel)).range, (await view(panel)).plays], ['all', '6']);
    hold.patch = data => { if (data.range === '30d') data.coverage = {...whole, partial_30d: true}; };
    await panel.locator('[data-range="30d"]').click();
    assert.equal((await view(panel)).notes.at(-1), s('incomplete') + ' · ' + s('window'));
    hold.patch = data => { data.coverage = {...whole, partial_since_upgrade: true}; };
    await panel.locator('[data-range="all"]').click();
    assert.equal((await view(panel)).notes.at(-1), s('partialAccount'));
    await panel.locator('[data-scope=session]').click();
    assert.deepEqual((await view(panel)).notes, [s('partialSession')]);
    await shut(panel);
  }
});

test('the Host shows its device report as it was, beside the account and this session', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, hold, requests} = await open(t, 'host', DESKTOP);
  const row = ended_at => ({item_id: 'one', threshold_reached: true, ended_at});
  // The device report without scoped statistics is the reference.
  await entry.click();
  await view(panel);
  // The cards in view have entered: WebKit tells that a frame later.
  const deck = async () => { await panel.locator('.sc--song.play').waitFor(); return panel.evaluate(el => ({sub: el.querySelector('.stats-sub').textContent, body: el.querySelector('.stats-body').innerHTML})); };
  const reference = await deck();
  await shut(panel);
  await commit(page, {v2: marked('s-1', 'a-1')});
  await entry.click();
  assert.equal((await view(panel)).scope, 'account');
  await panel.locator('.stats-profile').selectOption('profile-b');
  await view(panel);
  requests.length = 0;
  await panel.locator('[data-scope=device]').click();
  let v = await view(panel);
  assert.deepEqual([v.scope, v.range, v.profiles, v.notes, requests], ['device', 'all', null, [], ['?range=all']]);
  assert.deepEqual(await deck(), reference);
  // An empty month leads back to the whole device report.
  await page.route('**/api/stats/summary?range=30d', route => { requests.push('?range=30d');
    return route.fulfill({json: {ok: true, data: {...legacy('30d'), totals: {plays: 0, distinct_songs: 0, sessions: 0, distinct_singers: 0, unnamed_plays: 0}, top_songs: [], karaoke_king: []}}}); });
  await panel.locator('[data-range="30d"]').click();
  await panel.locator('.sc--empty [data-act=to-all]').click();
  v = await view(panel);
  assert.deepEqual([v.scope, v.range, requests], ['device', 'all', ['?range=all', '?range=30d', '?range=all']]);
  // It follows counted plays, not the marks of the other scopes or a song's end.
  requests.length = 0;
  await commit(page, {v2: marked('s-2', 'a-2')});
  await page.waitForTimeout(350);
  assert.deepEqual(requests, []);
  await commit(page, {rows: [row(null)]});
  await waitFor(() => requests.length === 1, 'a counted play is read');
  await view(panel);
  await commit(page, {rows: [row(1)]});
  await page.waitForTimeout(350);
  assert.deepEqual(requests, ['?range=all']);
  // The next session is part of the same report: its cards stay while it reads.
  const release = gate(hold);
  await commit(page, {rows: [], extra: {session_generation: 9001}});
  await waitFor(() => requests.length === 2, 'the next session is read');
  assert.equal(await panel.locator('.sc--intro').count(), 1);
  release();
  // Losing the account leaves the device report alone.
  await commit(page, {v2: marked('s-2'), status: 'signedOut'});
  await panel.locator('[data-scope=account]').waitFor({state: 'hidden'});
  v = await view(panel);
  assert.deepEqual([v.scope, v.plays, v.notes, v.help], ['device', '15', [], [say('zh', 'stats.account.signIn')]]);
  assert.deepEqual(await panel.locator('[data-scope]:visible').evaluateAll(all => all.map(b => b.dataset.scope)), ['session', 'device']);
  // A Remote never offers it.
  const remote = await open(t, 'remote', PHONE);
  await commit(remote.page, {v2: marked('s-1', 'a-1')});
  await remote.entry.click();
  await view(remote.panel);
  assert.equal(await remote.panel.locator('[data-scope=device]').count(), 0);
});

// Replace a scoped reply with one of the contract's old-record cases.
const legacyReply = (hold, name, change) => { hold.patch = (data, q) => {
  for (const key of Object.keys(data)) delete data[key];
  Object.assign(data, structuredClone(legacyCases[name]), {range: q.get('range')});
  change?.(data);
}; };

test('old records are counted, marked and hidden as the contract says, in three languages at 320px', {skip, timeout: 180000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', {width: 320, height: 568}, {phoneHost: true});
  await commit(page, {v2: states.shared.capabilities.stats_v2});
  const none = {totals: {plays: 0, distinct_songs: 0, distinct_singers: 0, unnamed_plays: 0, sessions: 0}, availability: {}, top_songs: [], karaoke_king: []};
  for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang);
    const s = (key, n) => say(lang, 'stats.v2.' + key).replace('{n}', n), a = key => say(lang, 'stats.account.' + key), sessions = say(lang, 'stats.stSessions');
    const scopes = [['stats.account.scope', 'stats.account.only'], ['stats.v2.session', 'stats.v2.sessionOnly'], ['stats.scopeDevice', 'stats.scopeStaticTip']]
      .map(pair => pair.map(key => say(lang, key)).join(lang === 'en' ? ': ' : '：'));
    const partly = text => s('partialCount').replace('{text}', text);
    const read = async (name, range, change) => {
      legacyReply(hold, name, change);
      // The help button can appear where the pointer rests, and its bubble covers the periods.
      await entry.click(); await page.mouse.move(1, 1); await view(panel);
      if (range === '30d') { await panel.locator('[data-range="30d"]').click(); await view(panel); }
      const result = await panel.evaluate(el => {
        const metric = el.querySelector('.sum-stats > div:last-child'), frame = el.getBoundingClientRect();
        return {notes: [...el.querySelectorAll('.stats-note')].map(n => n.textContent), help: [...el.querySelectorAll('#stats-info > .help-item')].map(n => n.textContent),
          sessions: metric && [metric.querySelector('b').textContent, metric.lastElementChild.textContent], intro: el.querySelector('.sc--intro .sc-inner')?.textContent ?? '',
          empty: [...el.querySelectorAll('.sc--empty :is(.sc-h, .sc-p)')].map(n => n.textContent),
          fits: [...el.querySelectorAll('.stats-note, .sum-stats > div, .sum-stats > div > *')].every(n => { const r = n.getBoundingClientRect(); return n.classList.contains('sr-only') || (n.scrollWidth <= n.clientWidth + 1 || !n.clientWidth) && (n.closest('.deck') || (r.left >= frame.left && r.right <= frame.right)); })};
      });
      // What each scope holds, when it was synced, and then the facts of this account.
      assert.deepEqual(result.help.splice(0, 3), scopes, lang); result.first = result.help.shift();
      assert.ok(result.fits, lang + name); assert.ok(!/undefined|null|NaN/.test(await panel.textContent()), lang + name);
      await shut(panel);
      return result;
    };
    let v = await read('only', 'all');
    assert.deepEqual([v.notes, v.help, v.first.startsWith(a('asOf').split('{')[0])], [[], [s('total', 2), s('legacy', 2)], true], lang);
    assert.deepEqual(v.sessions, [a('noCount'), sessions], 'never zero');
    assert.ok(v.intro.includes(a('noSessions')), v.intro);
    v = await read('mixed', '30d');
    assert.deepEqual([v.notes, v.help], [[], [s('total', 6), s('legacyMonth', 1)]], lang);
    assert.deepEqual(v.sessions, ['1', partly(sessions)], lang);
    assert.ok(v.intro.includes(partly('1 ' + say(lang, 'stats.sessionsOne'))), v.intro);
    v = await read('mixed', '30d', data => { data.legacy.songs_in_range = 0; });
    assert.deepEqual(v.help, [s('total', 6)], 'none in this period is not annotated');
    v = await read('filtered', '30d');
    assert.deepEqual(v.help, [s('total', 1), s('legacyMonth', 1)], lang);
    // A capped mirror without a visible old play is not "no old records".
    v = await read('capped', 'all');
    assert.deepEqual(v.help, [s('confirmed', 4), s('legacyCapped')], lang);
    v = await read('mixed', 'all', data => { data.legacy.capped = true; });
    assert.equal(v.help[1], s('legacy', 2) + ' · ' + s('legacyCapped'), lang);
    v = await read('pending', 'all');
    assert.deepEqual([v.notes, v.help], [[a('deleting')], [s('confirmed', 4)]], lang);
    for (const name of ['none', 'remote']) assert.deepEqual((await read(name, 'all')).help, [s('confirmed', 4)], lang + name);
    // Nothing to show is not "nothing sung" while records are hidden, cut or older.
    v = await read('pending', '30d', data => Object.assign(data, none));
    assert.deepEqual(v.empty, [s('emptyHidden'), a('deleting')], lang);
    v = await read('capped', 'all', data => Object.assign(data, none));
    assert.equal(v.empty[0], s('emptyKept'), lang);
    v = await read('only', '30d', data => { Object.assign(data, none); data.legacy.songs_in_range = 0; data.sync.as_of = null; });
    assert.equal(v.empty[0], say(lang, 'stats.emptyMT'), 'the old records are in the whole period');
    assert.deepEqual([v.first, v.help], [s('neverSynced'), [s('total', 2)]], lang);
  }
});

test('centred cards start at their heading when notes leave them little room', {skip, timeout: 60000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', {width: 320, height: 420}, {phoneHost: true});
  const fit = card => panel.locator(card).evaluate(card => {
    const inner = card.querySelector('.sc-inner'), frame = card.getBoundingClientRect(), top = inner.querySelector('.head-block, svg').getBoundingClientRect().top;
    inner.scrollTop = 1e5;
    const last = Math.max(...[...inner.querySelectorAll('.rise')].map(n => n.getBoundingClientRect().bottom));
    return {above: frame.top - top, below: last - frame.bottom, overflows: inner.scrollHeight > inner.clientHeight};
  });
  await commit(page, {v2: states.shared.capabilities.stats_v2});
  for (const empty of [false, true]) for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang);
    legacyReply(hold, 'mixed', data => {
      data.legacy.capped = true; data.sync.pending = 3; data.sync.offline = true;
      if (empty) { Object.assign(data, {top_songs: [], karaoke_king: []}); data.totals.plays = 0; data.legacy.capped = false; }
    });
    await entry.click(); await view(panel);
    if (empty) { await panel.locator('[data-range="30d"]').click(); await view(panel); }
    // The empty card is short: even here it only overflows in a lower frame.
    if (empty) await panel.evaluate(el => { el.style.gridTemplateRows = 'auto 200px'; });
    const m = await fit(empty ? '.sc--empty' : '.sc--intro');
    assert.ok(m.overflows && m.above <= 0 && m.below <= 0, JSON.stringify({lang, empty, m}));
    await panel.evaluate(el => { el.style.gridTemplateRows = ''; }); await shut(panel);
  }
  // The device card beside the longest reason.
  await commit(page, {v2: marked('s-1'), records: 'blocked'});
  let overflows = false;
  for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang);
    await entry.click(); await view(panel);
    const m = await fit('.sc--intro');
    overflows ||= m.overflows;
    assert.ok(m.above <= 0 && m.below <= 0, JSON.stringify({lang, device: true, m}));
    await shut(panel);
  }
  assert.ok(overflows);
});

test('a pending deletion of old records reaches an open Host sheet and never a Remote', {skip, timeout: 60000}, async t => {
  const on = key => states[key].capabilities.stats_v2;
  for (const [role, after, first, reads] of [['host', 'hostPending', 'mixed', 2], ['remote', 'sharedPending', 'remote', 1]]) {
    const {page, panel, entry, requests, hold} = await open(t, role, role === 'host' ? DESKTOP : PHONE);
    legacyReply(hold, first);
    await commit(page, {v2: on('shared')});
    await entry.click(); await view(panel);
    if (role === 'remote') { await panel.locator('[data-scope=account]').click(); await view(panel); }
    requests.length = 1;
    legacyReply(hold, role === 'host' ? 'pending' : 'remote');
    await commit(page, {v2: on(after)});
    if (role === 'host') await noteIs(page, (await panel.locator('.stats-note').first().textContent()).split(' · ').slice(0, 2).join(' · ') + ' · ' + say('zh', 'stats.v2.confirmed').replace('{n}', 4) + '|' + say('zh', 'stats.account.deleting'));
    else await page.waitForTimeout(500);
    assert.equal(requests.length, reads, role);
    assert.ok(!(await panel.textContent()).includes(say('zh', 'stats.v2.legacy').split('{n}')[0]), role);
  }
});

test('a finished song refreshes the open sheet once and nothing around it', {skip, timeout: 120000}, async t => {
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry, requests, hold} = await open(t, role, viewport);
    let ended = 0;
    hold.patch = data => { data.totals.plays = 3 + ended; };
    await commit(page, {v2: sessionOnly()});
    const one = ended_at => ({item_id: 'one', threshold_reached: true, ended_at}), two = ended_at => ({item_id: 'two', threshold_reached: true, ended_at});
    await commit(page, {rows: [one(null)]});
    await entry.click();
    await toSession(panel, role);
    assert.equal((await view(panel)).plays, '3');
    await page.evaluate(() => {
      window.outside = 0; window.media = [...document.querySelectorAll('video,audio')];
      const panel = document.querySelector('#play-stats');
      new MutationObserver(records => { outside += records.filter(r => !panel.contains(r.target)).length; })
        .observe(document.querySelector('#history-list') || document.querySelector('.queue-panel'), {childList: true, subtree: true, attributes: true});
    });
    const before = requests.length;
    await commit(page, {rows: [one(null)], extra: {playback_position: 42}});
    await page.waitForTimeout(150);
    assert.equal(requests.length, before, 'progress does not read');
    ended = 1;
    await commit(page, {rows: [one(1793491200)]});
    await page.waitForFunction(() => document.querySelector('#play-stats .sc--intro [data-to]')?.dataset.to === '4');
    assert.equal(requests.length, before + 1);
    // The next end arrives while a refresh is still in flight.
    const release = gate(hold);
    await commit(page, {rows: [one(1793491200), two(null)]});
    await waitFor(() => requests.length === before + 2, 'the new row reads');
    ended = 2;
    await commit(page, {rows: [one(1793491200), two(1793491260)]});
    release();
    await page.waitForFunction(() => document.querySelector('#play-stats .sc--intro [data-to]')?.dataset.to === '5');
    await page.waitForTimeout(100);
    assert.equal(requests.length, before + 3, 'one more read follows the one in flight');
    assert.deepEqual(await page.evaluate(() => [outside, media.length === document.querySelectorAll('video,audio').length && media.every(n => n.isConnected)]), [0, true]);
  }
});

test('one scope alone keeps a landscape phone on one heading line, and a choice of scopes keeps its rows', {skip, timeout: 60000}, async t => {
  const {page, panel, entry} = await open(t, 'remote', {width: 844, height: 390});
  await commit(page, {v2: sessionOnly()});
  await entry.click();
  const read = () => panel.evaluate(el => {
    const at = name => { const n = el.querySelector(name), r = n.getBoundingClientRect(); return n.getClientRects().length ? {l: r.left, r: r.right, m: (r.top + r.bottom) / 2, t: r.top, b: r.bottom} : null; };
    return {phone: el.classList.contains('phone-mode'), slack: el.scrollHeight - el.clientHeight, title: at('.stats-title'), meta: at('.stats-meta'), sub: at('.stats-sub'), controls: at('.stats-controls'), close: at('.icon-close'), poster: at('.sc.is-active')};
  });
  for (const [width, height] of [[844, 390], [667, 375], [580, 360]]) for (const lang of LANGS) {
    await page.setViewportSize({width, height});
    await page.evaluate(lang => setLanguage(lang), lang);
    await view(panel);
    const m = await read(), detail = JSON.stringify({width, lang, m});
    assert.ok(m.phone && !m.controls && Math.abs(m.title.m - m.close.m) <= 1 && Math.abs(m.meta.m - m.close.m) <= 1, 'one line: ' + detail);
    assert.ok(m.title.r <= m.meta.l && m.sub.r <= m.meta.r + .5 && m.meta.r <= m.close.l, 'apart: ' + detail);
    assert.ok((m.poster.b - m.poster.t) / height >= .7 && m.slack <= 12, 'a poster: ' + detail);
  }
  await commit(page, {v2: shared()});
  await view(panel);
  const m = await read();
  assert.ok(m.phone && m.controls && m.controls.t >= m.title.b, JSON.stringify(m));
});

for (const [layout, role, viewport] of [
  ['320px Remote', 'remote', {width: 320, height: 568}], ['360px Remote', 'remote', PHONE], ['short landscape Remote', 'remote', {width: 667, height: 375}],
  ['320px phone Host', 'host', {width: 320, height: 568}], ['360px phone Host', 'host', PHONE],
  ['tablet Host', 'host', {width: 1024, height: 768}], ['desktop Host', 'host', {width: 1920, height: 1080}],
]) {
  test(`${layout}: controls, long names, keyboard and touch in three languages`, {skip, timeout: 180000}, async t => {
    const {page, panel, entry, hold} = await open(t, role, viewport, {hasTouch: true, phoneHost: layout.includes('phone Host')});
    hold.patch = data => { if (data.sync) { data.sync = {...data.sync, pending: 12, offline: true}; data.coverage = {...data.coverage, trimmed: true, partial_30d: true}; } };
    await commit(page, {v2: shared()});
    await entry.click();
    if (role === 'remote') await panel.locator('[data-scope=account]').click();
    await view(panel);
    for (const lang of LANGS) {
      await page.evaluate(lang => setLanguage(lang), lang);
      for (const handle of ['', 'long-0', 'long-1']) {
        await panel.locator('.stats-profile').selectOption(handle);
        await view(panel);
        const m = await panel.evaluate(el => {
          const box = n => { const r = n.getBoundingClientRect(); return {l: r.left, r: r.right, t: r.top, b: r.bottom, w: r.width, h: r.height}; };
          const head = el.querySelector('.stats-head'), controls = el.querySelector('.stats-controls'), deck = el.querySelector('.deck');
          return {phone: el.classList.contains('phone-mode'), panel: box(el), controls: box(controls), segs: [...controls.querySelectorAll('.seg')].map(box),
            select: box(controls.querySelector('select')), labels: [...controls.querySelectorAll('button')].map(b => [b.textContent, b.scrollWidth <= b.clientWidth + 1, box(b).h]),
            overflow: [el, head, controls].some(n => n.scrollWidth > n.clientWidth + 1), notes: [...el.querySelectorAll('.stats-note')].every(n => n.scrollWidth <= n.clientWidth + 1),
            close: box(el.querySelector('.icon-close')), deck: deck && box(deck).h, page: document.documentElement.scrollWidth <= innerWidth};
        });
        const detail = JSON.stringify({lang, handle, m});
        assert.ok(!m.overflow && m.notes && m.page, detail);
        for (const s of m.segs) assert.ok(Math.abs(s.h - 48) < .5 && s.l >= m.panel.l && s.r <= m.panel.r, detail);
        assert.ok(Math.abs(m.select.h - 44) < .5 && m.select.l >= m.controls.l - .5 && m.select.r <= m.controls.r + .5, detail);
        for (const [text, fits] of m.labels) assert.ok(text && fits, detail);
        if (m.phone) assert.ok(m.segs[0].b <= m.segs[1].t && m.select.l >= m.segs[1].r && Math.abs((m.select.t + m.select.b) - (m.segs[1].t + m.segs[1].b)) < 1 && m.select.w >= 64 && m.controls.h <= 106, 'two rows: ' + detail);
        else if (m.controls.w < 488) assert.ok(m.segs[0].b <= m.segs[1].t && m.segs[1].b <= m.select.t, 'one control per row: ' + detail);
        else assert.ok(Math.abs(m.segs[0].t - m.segs[1].t) < .5, 'side by side: ' + detail);
        if (m.phone) assert.ok(m.deck >= 200, 'a readable poster: ' + detail);
        assert.deepEqual(await panel.locator('[data-scope]').allTextContents(),
          (role === 'host' ? ['v2.scopeAccount', 'v2.scopeSession', 'v2.scopeDevice'] : ['v2.session', 'account.scope']).map(key => say(lang, 'stats.' + key)));
      }
    }
    await panel.locator('.stats-profile').selectOption('');
    await view(panel);
    await panel.locator('[data-act=close]').focus();
    const order = [];
    const stops = role === 'host' ? ['account', 'session', 'device', 'all', '30d', 'stats-profile'] : ['session', 'account', 'all', '30d', 'stats-profile'];
    for (let i = 0; i < stops.length; i++) {
      await page.keyboard.press('Tab');
      order.push(await page.evaluate(() => { const n = document.activeElement, s = n.matches('.phone-mode .stats-profile') ? getComputedStyle(n.parentElement, '::before') : getComputedStyle(n); return [n.dataset.scope || n.dataset.range || n.className, s.outlineStyle, s.outlineWidth]; }));
    }
    assert.deepEqual(order, stops.map(name => [name, 'solid', '1px']));
    await panel.locator('[data-range="30d"]').focus();
    await page.keyboard.press('Enter');
    assert.equal((await view(panel)).range, '30d');
    assert.equal(await page.evaluate(() => document.activeElement?.dataset.range), '30d', 'focus stays on the activated segment');
    // Arrow keys on the filter change the filter, not the poster.
    await panel.locator('.stats-profile').focus();
    const card = () => panel.evaluate(el => el.querySelector('.sc.is-active')?.dataset.card);
    const shown = await card();
    await page.keyboard.press('ArrowDown');
    await view(panel);
    assert.equal(await card(), shown);
    if (ENGINE === 'webkit') return; // Real touch input needs Chromium.
    const cdp = await page.context().newCDPSession(page);
    const swipe = async (x, y, dx) => {
      await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x, y}]});
      for (let step = 1; step <= 6; step++) await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{x: x + dx * step / 6, y}]});
      await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
    };
    const deck = panel.locator('.deck');
    if (await deck.count()) {
      await deck.scrollIntoViewIfNeeded();
      const box = await deck.boundingBox(), y = Math.min(box.y + box.height / 2, viewport.height - 30);
      await swipe(box.x + box.width * .8, y, -box.width * .6);
      await panel.locator('.sc--song.is-active').waitFor();
      assert.equal((await view(panel)).range, '30d', 'a poster swipe does not change the period');
    } else {
      const box = await panel.locator('.stats-body').boundingBox(), y = box.y + 60;
      const back = [box.x + box.width * .3, y, box.width * .5], on = [box.x + box.width * .8, y, -box.width * .5];
      await swipe(...back);
      await panel.locator('[data-range="all"][aria-pressed=true]').waitFor();
      await view(panel);
      await swipe(...back);
      await page.waitForTimeout(150);
      let v = await view(panel);
      assert.deepEqual([v.scope, v.range], ['account', 'all'], 'the first leaf does not wrap');
      for (const leaf of ['account 30d', 'session null', 'device all', 'device 30d', 'device 30d']) {
        await swipe(...on);
        await page.waitForTimeout(150);
        v = await view(panel);
        assert.equal(v.scope + ' ' + v.range, leaf);
      }
    }
  });
}

test('the board lists five songs and five singers with long names, readable in every theme', {skip, timeout: 180000}, async t => {
  const long = n => ['超长的歌曲标题测试用文本'.repeat(3), 'Extraordinarily long singer display name', 'とても長いプロフィール名前テスト甲乙丙'][n % 3] + ' ' + (n + 1);
  for (const [role, viewport] of [['remote', {width: 320, height: 568}], ['host', {width: 1920, height: 1080}]]) {
    const {page, panel, entry, hold} = await open(t, role, viewport);
    hold.patch = data => {
      Object.assign(data, {tag_unavailable: false, tag_coverage: 1, top_tags: [{rank: 1, tag: 'J-POP', count: 3}]});
      data.top_songs = Array.from({length: 6}, (_, k) => ({rank: k + 1, bvid: 'BV000000000' + k, title: long(k), cover_url: '', owner_name: '',
        count: 9 - k, last_played_at: 1793476800 - k * 86400, top_singer: long(k + 1)}));
      data.karaoke_king = Array.from({length: 5}, (_, k) => ({rank: k + 1, singer: long(k + 2), count: 8 - k, distinct_songs: 5 - k, share: (8 - k) / 30,
        favorite_song: {bvid: 'BV0000000001', title: long(k), cover_url: '', count: 2}}));
    };
    await commit(page, {v2: shared()});
    await entry.click();
    await view(panel);
    for (const lang of LANGS) {
      await page.evaluate(lang => setLanguage(lang), lang);
      const board = await panel.locator('.sc--board').evaluate(card => {
        const lists = [...card.querySelectorAll('.board-list')], frame = card.getBoundingClientRect();
        return {ranks: lists.map(l => [...l.querySelectorAll('.k')].map(k => k.textContent).join('')), meta: [...card.querySelectorAll('.m')].map(m => m.textContent),
          full: [...card.querySelectorAll('.tt')].map(n => n.textContent),
          inside: [...card.querySelectorAll('.board-list li, .board-list li > *')].every(n => { const r = n.getBoundingClientRect(); return r.left >= frame.left && r.right <= frame.right + .5; })};
      });
      const detail = JSON.stringify({role, lang, board});
      assert.deepEqual(board.ranks, ['12345', '12345'], detail);
      assert.equal(board.full[0], long(0), 'the whole title stays in the document');
      assert.ok(board.inside && board.meta[0].includes(long(1)), detail);
    }
    // A low poster scrolls; it never squeezes its text.
    assert.ok(await panel.locator('.tag-hero').evaluate(n => n.clientHeight >= n.scrollHeight), 'the tag keeps its height');
    assert.ok(await panel.locator('.song-title').evaluate(n => n.clientHeight >= 24), 'the title keeps a line');
    for (const theme of ['light', 'dark', 'blue']) {
      const ratios = await page.evaluate(theme => {
        document.documentElement.dataset.theme = theme;
        const paint = document.createElement('canvas').getContext('2d', {willReadFrequently: true});
        // Composite every ancestor fill, so translucent surfaces count as painted.
        const over = colors => { paint.clearRect(0, 0, 1, 1); for (const c of colors) { paint.fillStyle = c; paint.fillRect(0, 0, 1, 1); } return [...paint.getImageData(0, 0, 1, 1).data].slice(0, 3); };
        const light = rgb => { const [r, g, b] = rgb.map(v => (v /= 255) <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4); return .2126 * r + .7152 * g + .0722 * b; };
        return Object.fromEntries(['.stats-note', '.sc--board .sc-eb', '.sc--board .sc-h', '.board-h', '.board-list .k', '.board-list .tt', '.board-list .c', '.board-list .m'].map(selector => {
          const node = document.querySelector('#play-stats ' + selector); if (!node) return [selector, 99];
          const fills = []; for (let n = node; n; n = n.parentElement) fills.unshift(getComputedStyle(n).backgroundColor);
          const [a, b] = [over(fills), over([...fills, getComputedStyle(node).color])].map(light).sort((x, y) => y - x);
          return [selector, Math.round((a + .05) / (b + .05) * 100) / 100];
        }));
      }, theme);
      for (const [selector, ratio] of Object.entries(ratios)) assert.ok(ratio >= 4.5, JSON.stringify({role, theme, selector, ratio, ratios}));
    }
  }
});

test('a failed first read keeps its retry through a language and a layout change', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'remote', PHONE);
  await commit(page, {v2: sessionOnly()});
  hold.status = {status: 500, code: 'internal'};
  await entry.click();
  await panel.locator('[data-act=retry]').waitFor();
  await page.evaluate(() => setLanguage('en'));
  await page.setViewportSize({width: 720, height: 760});
  await page.locator('#play-stats.desk-mode [data-act=retry]').waitFor();
  assert.equal(await panel.locator('[data-act=retry]').textContent(), 'Retry');
  hold.status = null;
  await panel.locator('[data-act=retry]').click();
  assert.equal((await view(panel)).plays, '3');
  // Enabling or withdrawing scoped statistics swaps the whole report.
  await commit(page, {v2: null});
  await page.waitForFunction(() => document.querySelector('#play-stats .sc--intro [data-to]')?.dataset.to === '15');
  assert.equal(await panel.evaluate(el => el.hasAttribute('data-scoped') || Boolean(el.querySelector('.stats-controls'))), false);
});

// The posters keep their own scale; everything around them follows AGENTS.md §5.3.
test('the scoped controls, notes, states and board use the shared text and button styles', {skip, timeout: 120000}, async t => {
  const STYLES = ['12px/16px', '14px/20px', '16px/24px', '18px/24px'];
  const odd = panel => panel.evaluate((el, styles) => {
    const found = [], walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const parent = node.parentElement;
      if (!node.textContent.trim() || !parent.closest('.stats-head, .stats-state, .sc--board')) continue;
      // One line in a control of fixed height, and the headings all cards share.
      if (parent.closest('button, select, .scope-chip, .sc-eb, .sc-h, .sr-only')) continue;
      const style = getComputedStyle(parent), key = `${style.fontSize}/${style.lineHeight}`;
      if (!styles.includes(key) || !['400', '700'].includes(style.fontWeight)) found.push(`${parent.className || parent.tagName} ${key} ${style.fontWeight}`);
    }
    for (const node of el.querySelectorAll('.btn44, .stats-profile')) {
      const s = getComputedStyle(node), shape = [s.height, s.borderTopLeftRadius, s.fontSize, s.fontWeight].join();
      // On a phone the singer is a compact select: a pill of 34px drawn by its shell.
      const shell = getComputedStyle(node.parentElement, '::before');
      const pill = node.matches('.phone-mode .stats-profile') && parseFloat(shell.height) + (shell.boxSizing === 'border-box' ? 0 : 2 * parseFloat(shell.borderTopWidth)) === 34;
      if (node.getClientRects().length && shape !== (pill ? '44px,14px,12px,700' : '44px,14px,16px,400')) found.push(`${node.className} ${shape}`);
    }
    return [...new Set(found)];
  }, STYLES);
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry, hold} = await open(t, role, viewport);
    await commit(page, {v2: shared()});
    await entry.click();
    await view(panel);
    if (role === 'remote') { await panel.locator('[data-scope=account]').click(); await view(panel); }
    assert.ok(await panel.locator(role === 'host' ? '.stats-note' : '#stats-info > .help-item').count() && await panel.locator('.board-list li').count() && await panel.locator('.stats-profile').isVisible());
    assert.deepEqual(await odd(panel), [], role);
    hold.status = {status: 500, code: 'internal'};
    await panel.locator('[data-range="30d"]').click();
    await panel.locator('.stats-state [data-act=retry]').waitFor();
    assert.deepEqual(await odd(panel), [], role + ' state');
  }
});

test('song titles are readable on their posters in every theme, with and without scoped statistics', {skip, timeout: 120000}, async t => {
  for (const [role, viewport] of [['host', DESKTOP], ['remote', PHONE]]) {
    const {page, panel, entry} = await open(t, role, viewport);
    for (const v2 of [null, shared()]) {
      await commit(page, {v2});
      await entry.click();
      await view(panel);
      for (const theme of ['light', 'dark', 'blue']) {
        // The lowest contrast against any stop of the card's gradient.
        const ratios = await panel.evaluate((el, theme) => {
          document.documentElement.dataset.theme = theme;
          const light = rgb => { const [r, g, b] = rgb.slice(0, 3).map(v => (v /= 255) <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4); return .2126 * r + .7152 * g + .0722 * b; };
          const colors = text => [...text.matchAll(/rgba?\(([^)]+)\)/g)].map(m => light(m[1].split(',').map(Number)));
          return [...el.querySelectorAll('.song-title')].map(title => {
            const [ink] = colors(getComputedStyle(title).color), stops = colors(getComputedStyle(title.closest('.sc')).backgroundImage);
            return stops.length ? Math.min(...stops.map(stop => (Math.max(ink, stop) + .05) / (Math.min(ink, stop) + .05))) : 0;
          });
        }, theme);
        assert.ok(ratios.length && ratios.every(ratio => ratio >= 4.5), JSON.stringify({role, scoped: Boolean(v2), theme, ratios}));
      }
      await shut(panel);
    }
  }
});

for (const [role, width, wide, options, device] of [['host', 320, false, {phoneHost: true, isMobile: true, hasTouch: true}], ['host', 1280, false, {}], ['remote', 320, false, {}], ['remote', 480, true, {}], ['remote', 760, true, {}], ['remote', 760, true, {}, true]]) {
  test(`no star and no moon lies on the text of a card, in three languages: ${role} ${width}${device ? ' device report' : ''}`, {skip, timeout: 90000}, async t => {
    const long = '很长的名字 A very long name とても長い名前 '.repeat(3);
    const {page, panel, hold, entry} = await open(t, role, {width, height: width === 480 ? 720 : 800}, options);
    if (!device) await commit(page, {v2: shared()});
    for (const plays of [3, 1234]) {
      hold.patch = data => {
        Object.assign(data, {tag_unavailable: false, tag_coverage: 1, availability: {}, top_tags: ['J-POP', 'ACG', 'Rock'].map((tag, i) => ({rank: i + 1, tag: plays > 3 ? tag + long : tag, count: 3 - i}))});
        data.totals.plays = plays;
        if (plays === 3) return;
        for (const song of [...data.top_songs, data.night_owl.song]) song.title = long;
        for (const who of [data.night_owl, ...data.karaoke_king]) who.singer = long;
      };
      await entry.click(); await view(panel);
      for (const lang of LANGS) {
        await page.evaluate(lang => setLanguage(lang), lang);
        await page.waitForFunction(lead => document.querySelector('#play-stats .sc--intro .sc-p')?.textContent === lead, say(lang, 'stats.introLead'));
        const cards = await panel.locator('.sc').evaluateAll(all => all.map(card => {
          const texts = [], walker = document.createTreeWalker(card.querySelector('.sc-inner'), NodeFilter.SHOW_TEXT), range = document.createRange();
          while (walker.nextNode()) {
            if (walker.currentNode.parentElement.closest('svg')) continue;
            // An ellipsis hides the rest of a long name: only what its box shows counts.
            const box = walker.currentNode.parentElement.getBoundingClientRect(); range.selectNodeContents(walker.currentNode);
            for (const r of range.getClientRects()) texts.push({left: Math.max(r.left, box.left), right: Math.min(r.right, box.right), top: Math.max(r.top, box.top), bottom: Math.min(r.bottom, box.bottom)});
          }
          const shown = selector => [...card.querySelectorAll(selector)].filter(n => n.getClientRects().length).map(n => n.getBoundingClientRect());
          const stars = shown('.spark'), moon = shown('.night-moon');
          const hits = [...stars, ...moon].filter(a => texts.some(b => a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top)).length;
          return [card.dataset.card, card.clientWidth >= 400, hits, stars.length, moon.length];
        }));
        assert.deepEqual(cards, [['intro', 1, 0], ['song', 1, 0], ['tag', 1, 0], ['night', 3, 1], ['king', 1, 0], ['board', 0, 0], ['summary', 0, 0]].filter(([card]) => !device || !['tag', 'night', 'board'].includes(card)).map(([card, stars, moon]) => [card, wide, 0, stars, moon]), [plays, lang].join(' '));
      }
      await page.evaluate(() => setLanguage('zh')); await shut(panel);
    }
  });
}

test('a press beside the scoped phone sheet closes it and clears the account', {skip, timeout: 60000}, async t => {
  const {page, panel, entry, requests} = await open(t, 'remote', PHONE, {hasTouch: true});
  await commit(page, {v2: shared()});
  await entry.click();
  await view(panel);
  await panel.locator('[data-scope=account]').click();
  await view(panel);
  const box = await panel.boundingBox();
  assert.ok(box.y > 4, 'the sheet leaves room above it: ' + JSON.stringify(box));
  await page.touchscreen.tap(box.x + box.width / 2, box.y / 2);
  await panel.waitFor({state: 'detached'});
  assert.equal(await entry.getAttribute('aria-expanded'), 'false');
  await entry.click();
  assert.equal((await view(panel)).scope, 'session');
  assert.equal(requests.at(-1), '?scope=session');
});
