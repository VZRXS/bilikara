// The Host's own account beside its device report. The Host is real; the
// capability and the account replies come from fixtures/account_history.json.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment, waitFor} from './native_host_support.mjs';
import contract from './fixtures/account_history.json' with {type: 'json'};
import i18n from '../static/i18n.json' with {type: 'json'};

const skip = process.platform !== 'linux' && !process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY
  && 'Linux Chromium fixtures, or an explicit BILIKARA_TEST_NATIVE_ALPHA_BINARY';
// Chromium unless the environment asks for the engine of iOS.
const ENGINE = process.env.BILIKARA_ACCOUNT_HISTORY_ENGINE;
assert.ok(!ENGINE || ['chromium', 'webkit'].includes(ENGINE));
const engine = ENGINE === 'webkit' ? webkit : chromium;
const LANGS = ['zh', 'en', 'ja'], DESKTOP = {width: 1280, height: 800}, PHONE = {width: 320, height: 568};
const say = (lang, key) => i18n.languages[lang][key];
const state = (key, more = {}) => ({...contract.states[key], ...more});
// What the Host answers in the other states, from its plain reply.
const reply = (key, change) => { const data = structuredClone(contract.summaries.all); data.account_revision = contract.states[key].account_revision; change(data); return data; };
const summaries = {...contract.summaries,
  offline: reply('offline', data => { data.sync.offline = true; }),
  deleting_one: reply('deleting_one', data => {
    Object.assign(data.totals, {plays: 2, distinct_songs: 1, distinct_singers: 1}); data.records = {plays: 2, capped: false, delete_pending: true};
    data.top_songs.length = data.karaoke_king.length = data.profiles.length = 1;
  })};
const base = {generated_at: 1793491200, from: 1790899200, to: 1793491200, timezone: 'Asia/Tokyo', utc_offset_minutes: 540,
  top_tags: [], tag_coverage: 0, tag_unavailable: true, night_owl: null};
const device = range => ({...base, scope: 'device', range, totals: {plays: 15, distinct_songs: 12, sessions: 3, distinct_singers: 2, unnamed_plays: 0},
  top_songs: [{rank: 1, bvid: 'BV1234567890', title: 'Device song', cover_url: '', owner_name: 'Owner', count: 2, last_played_at: 1793300000, top_singer: 'Singer'}],
  karaoke_king: [{rank: 1, singer: 'King', count: 7, distinct_songs: 5, favorite_song: null, share: 0.6}]});
const [profileA, profileB] = contract.summaries.all.profiles.map(p => p.handle);

async function open(t, role, viewport, {phone = false} = {}) {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/account history '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true}); } }
  });
  host = await RunningHost.start(process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Alice'});
  browser = await engine.launch({headless: true});
  const context = await browser.newContext({reducedMotion: 'reduce', viewport});
  if (role === 'host') await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  // reply names the contract summary; gate holds it, status refuses it, patch changes it.
  const requests = [], hold = {reply: null, gate: null, status: null, patch: null, device: null};
  await context.route('**/*', async route => {
    const url = new URL(route.request().url()), q = url.searchParams;
    if (url.origin !== host.base || url.pathname === '/api/events') return route.abort();
    if (url.pathname === '/api/stats/summary') {
      requests.push(url.search);
      if (!q.get('scope')) return route.fulfill({json: {ok: true, data: {...device(q.get('range')), ...hold.device}}}).catch(() => {});
      const {gate, status} = hold, data = structuredClone(summaries[hold.reply ?? (q.get('singer') ? q.get('range') === '30d' && q.get('singer') === profileB ? 'empty_month' : 'filtered' : q.get('range') === '30d' ? 'month' : 'all')]);
      data.range = q.get('range');
      hold.patch?.(data);
      if (gate) await gate;
      if (hold.times && !--hold.times) hold.status = null;
      return route.fulfill(status ? {status, json: {ok: false, error: 'fixture', code: {400: 'invalid_stats_query', 409: 'access_changed', 503: 'account_unavailable'}[status]}} : {json: {ok: true, data}}).catch(() => {});
    }
    if (role === 'host' && !phone && url.pathname === '/') {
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
  await page.evaluate(() => { state.eventSource?.close(); fetchState = async () => false; setLanguage('zh'); });
  await page.waitForFunction(() => !state.statePollInFlight);
  if (phone) {
    await page.locator('[data-android-page="queue"]').click();
    await page.locator('[data-android-workspace="history"]').click();
  } else await page.locator(role === 'host' ? '#work-rail-history' : '#history-view-button').click();
  t.after(() => assert.deepEqual(errors, []));
  return {page, requests, hold, panel: page.locator('#play-stats'), entry: page.locator('#history-stats-button')};
}
// Commit a snapshot the way both clients do: report it, then store it.
const commit = (page, history) => page.evaluate(history => {
  const previous = state.data, next = {...previous, capabilities: {...previous.capabilities, account_history: history}};
  if (!history) delete next.capabilities.account_history;
  next.user_sync = {...previous.user_sync, status: history?.status ?? 'ready'};
  BilikaraPlayStats.sync(previous, next);
  state.data = next;
}, history);
async function view(panel) {
  await panel.locator('.stats-body:not([aria-busy])').waitFor();
  return panel.evaluate(el => {
    const shown = n => Boolean(n && n.getClientRects().length), all = q => [...el.querySelectorAll(q)].filter(shown);
    return {scopes: all('[data-scope]').map(b => b.dataset.scope), scope: all('[data-scope][aria-pressed=true]')[0]?.dataset.scope ?? null,
      chip: all('.scope-chip')[0]?.textContent ?? null, range: all('[data-range][aria-pressed=true]')[0]?.dataset.range ?? null,
      profiles: all('.stats-profile option, .stats-profile').length ? [...el.querySelector('.stats-profile').options].map(o => o.value) : null,
      plays: el.querySelector('.sc--intro [data-to]')?.dataset.to ?? null, notes: [...el.querySelectorAll('.stats-note')].map(n => n.textContent),
      help: all('.cache-advanced-info-button').length ? [...el.querySelectorAll('#stats-info > .help-item')].map(n => n.textContent) : null};
  });
}
const shut = async panel => { await panel.locator('[data-act=close]').click(); await panel.waitFor({state: 'detached'}); };
// What the help behind the title says of the two scopes on a phone.
const scopeHelp = lang => [['stats.account.scope', 'stats.account.only'], ['stats.scopeDevice', 'stats.scopeStaticTip']].map(pair => pair.map(key => say(lang, key)).join(lang === 'en' ? ': ' : '：'));
const plays = (page, n) => page.waitForFunction(n => document.querySelector('#play-stats .stats-body:not([aria-busy]) .sc--intro [data-to]')?.dataset.to === n, String(n));
function gate(hold) { let release; hold.gate = new Promise(resolve => { release = resolve; }); return () => { hold.gate = null; release(); }; }

const q = (name, singer) => '?' + new URLSearchParams([...new URLSearchParams(contract.queries[name])].filter(([key]) => key !== 'access_revision' && key !== 'singer')
  .concat([['access_revision', '71']], singer ? [['singer', singer]] : []));

test('the account and this device stand side by side', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, requests} = await open(t, 'host', DESKTOP);
  await commit(page, state('ready'));
  await entry.click();
  let v = await view(panel);
  assert.deepEqual([v.scopes, v.scope, v.chip, v.range, v.profiles, v.plays], [['account', 'device'], 'account', null, 'all', ['', profileA, profileB], '3']);
  // When and for whom, then what is still to be sent; never a claim about the cloud.
  const [scope, asOf, pending] = v.notes[0].split(' · ');
  assert.deepEqual([v.notes.length, scope, asOf.startsWith(say('zh', 'stats.account.asOf').split('{')[0]), pending],
    [1, say('zh', 'stats.account.only'), true, say('zh', 'stats.account.pending').replace('{n}', 1)]);
  // A song without a title shows its BV id; sessions are never zero.
  assert.ok((await panel.locator('.sc--song .runners').textContent()).includes('BV0000000002'));
  assert.equal(await panel.locator('.sum-stats .none').textContent(), say('zh', 'stats.account.noCount'));
  await panel.locator('[data-range="30d"]').click(); await plays(page, 2);
  await panel.locator('.stats-profile').selectOption(profileA);
  await waitFor(() => requests.length === 3, 'the filtered read'); await view(panel);
  await panel.locator('[data-scope=device]').click();
  v = await view(panel);
  assert.deepEqual([v.scope, v.range, v.profiles, v.plays, v.notes], ['device', 'all', null, '15', []]);
  assert.deepEqual(requests, [q('all'), q('month'), q('month', profileA), '?range=all']);
  // Only the sheet follows the account: the workspace is not drawn again for it.
  assert.ok(await page.evaluate(() => renderSignatureForData(state.data) === renderSignatureForData({...state.data, capabilities: {...state.data.capabilities, account_history: {account: false}}})));
  // A Host without account records leaves the device report as it always was.
  await commit(page);
  await panel.locator('.stats-controls').waitFor({state: 'detached'});
  v = await view(panel);
  assert.deepEqual([v.scopes, v.chip.trim(), v.range, v.plays, v.notes, requests.at(-1)], [[], say('zh', 'stats.scopeDevice'), 'all', '15', [], '?range=all']);
  assert.ok(await panel.evaluate(el => !el.hasAttribute('data-scoped') && !el.querySelector('.stats-notes, [data-arrival], [aria-disabled]')));
  assert.equal(v.help, null);
});

// The sentence for each state, and the few words that a phone shows of it.
const REASON = {sync_off: ['whyOff'], conflict: ['whyConflict', 'conflict'], restoring: ['whyRestoring', 'restoring'], clearing: ['whyClearing', 'deletingAll'],
  deleting_one_unrestored: ['whyDeleting', 'deleting'], retry_first: ['whyOffline', 'cannotSync']};

test('an unreadable account names its reason, in its own place and beside this device', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, requests} = await open(t, 'host', DESKTOP);
  for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang);
    for (const [key, [why]] of Object.entries(REASON)) {
      const reason = 'stats.account.' + why;
      requests.length = 0;
      await commit(page, state(key));
      await entry.click();
      let v = await view(panel);
      assert.deepEqual([v.scopes, v.scope, v.range, v.plays, v.notes], [['account', 'device'], 'device', 'all', '15',
        [say(lang, 'stats.account.fallback') + ' · ' + say(lang, reason)]], lang + key);
      await panel.locator('[data-scope=account]').click();
      v = await view(panel);
      assert.deepEqual([v.scope, v.range, v.profiles, v.notes, requests], ['account', null, null, [], ['?range=all']], 'nothing is asked of the Host');
      assert.equal(await panel.locator('.stats-body').textContent(), say(lang, reason), lang + key);
      await shut(panel);
    }
  }
  // The reason follows the account, and its records appear once they can be read.
  await page.evaluate(() => setLanguage('zh'));
  await commit(page, state('sync_off'));
  await entry.click(); await view(panel); await panel.locator('[data-scope=account]').click();
  await commit(page, state('restoring'));
  await panel.getByText(say('zh', 'stats.account.whyRestoring'), {exact: true}).waitFor();
  await commit(page, state('ready')); await plays(page, 3);
  // A grant without its mark, or a malformed one, is none.
  for (const bad of [{account_revision: undefined}, {account_revision: 7}, {account: 'yes'}]) {
    await commit(page, state('ready', bad)); await plays(page, 15);
    await commit(page, state('ready')); await panel.locator('[data-scope=account]').click(); await plays(page, 3);
  }
  await commit(page, state('ready', {access_revision: 71}));
  await panel.locator('.stats-controls').waitFor({state: 'detached'});
});

test('records that change are read again, and only a reply for the current marks is shown', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, requests, hold} = await open(t, 'host', DESKTOP);
  await commit(page, state('ready'));
  await entry.click(); await plays(page, 3);
  // Offline, deleting and refreshing keep the records and say so.
  for (const [key, notes] of [['offline', [say('zh', 'stats.account.cannotSync')]], ['deleting_one', [say('zh', 'stats.account.deleting')]], ['refreshing', []]]) {
    hold.reply = summaries[key] ? key : null;
    hold.patch = data => { data.account_revision = state(key).account_revision; };
    const count = requests.length;
    await commit(page, state(key));
    await waitFor(() => requests.length === count + 1, key); await page.waitForTimeout(100);
    const v = await view(panel);
    assert.deepEqual([v.scope, v.notes.slice(1)], ['account', notes], key);
    await commit(page, state(key)); await page.waitForTimeout(300);
    assert.equal(requests.length, count + 1, 'unchanged marks read nothing');
  }
  // Deleted records and their filter leave before the next reply.
  hold.reply = hold.patch = null;
  await commit(page, state('ready')); await plays(page, 3);
  await panel.locator('.stats-profile').selectOption(profileB); await plays(page, 1);
  hold.reply = 'deleting_one';
  const freed = gate(hold);
  await commit(page, state('deleting_one'));
  await panel.locator('.stats-body[aria-busy]').waitFor();
  assert.deepEqual(await panel.evaluate(el => [el.querySelectorAll('.sc').length, el.querySelectorAll('.stats-profile option').length]), [0, 0]);
  freed(); await plays(page, 2);
  assert.equal(requests.at(-1), q('all'));
  // A finished song keeps the cards while its successors are read.
  hold.reply = null;
  await commit(page, state('ready')); await plays(page, 3);
  hold.patch = data => { data.account_revision = '9'.repeat(32); data.totals.plays = 4; };
  const more = gate(hold), before = requests.length;
  await commit(page, state('ready', {account_revision: '9'.repeat(32)}));
  await waitFor(() => requests.length === before + 1, 'the finished song is read');
  assert.equal(await panel.locator('.sc--intro [data-to]').getAttribute('data-to'), '3');
  assert.ok(!(await view(panel)).notes.includes(say('zh', 'stats.loading')));
  // After about a second the sheet says that it is still reading, and keeps the cards.
  await panel.locator('.stats-note').first().getByText(say('zh', 'stats.loading'), {exact: true}).waitFor({timeout: 3000});
  assert.equal((await view(panel)).plays, '3');
  more(); await plays(page, 4);
  assert.ok(!(await view(panel)).notes.includes(say('zh', 'stats.loading')));
  // Leaving for this device ends the wait and its hint.
  hold.patch = data => { data.account_revision = '8'.repeat(32); };
  const never = gate(hold);
  await commit(page, state('ready', {account_revision: '8'.repeat(32)}));
  await panel.locator('.stats-note').first().getByText(say('zh', 'stats.loading'), {exact: true}).waitFor({timeout: 3000});
  await panel.locator('[data-scope=device]').click(); await plays(page, 15); await page.waitForTimeout(1200);
  assert.deepEqual((await view(panel)).notes, []);
  never(); hold.patch = null;
  await commit(page, state('ready')); await panel.locator('[data-scope=account]').click(); await plays(page, 3);
  // A filter for a profile that is gone falls back to all of them, without an error.
  Object.assign(hold, {status: 400, times: 1});
  await panel.locator('.stats-profile').selectOption(profileA);
  await waitFor(() => requests.at(-1) === q('all') && requests.at(-2) === q('filtered', profileA), 'the filter is dropped');
  await plays(page, 3);
  // A reply for other records than the snapshot names is read again, never painted.
  const other = '7'.repeat(32), sent = requests.length;
  hold.patch = data => { Object.assign(data, requests.length === sent + 1 ? {account_revision: 'f'.repeat(32)} : {account_revision: other}); data.totals.plays = requests.length === sent + 1 ? 77 : 5; };
  await page.evaluate(() => { window.shown = []; new MutationObserver(() => { const n = document.querySelector('#play-stats .sc--intro [data-to]'); if (n) shown.push(n.dataset.to); }).observe(document.body, {childList: true, subtree: true}); });
  await commit(page, state('ready', {account_revision: other}));
  await plays(page, 5);
  assert.deepEqual([requests.length, await page.evaluate(() => shown.includes('77'))], [sent + 2, false]);
  hold.patch = null; await commit(page, state('ready')); await plays(page, 3);
  // Another account: the old names go before its first reply, which alone may paint.
  await panel.locator('.stats-profile').selectOption(profileA); await plays(page, 1);
  const release = gate(hold);
  await panel.locator('[data-range="30d"]').click();
  hold.gate = null;
  const second = gate(hold);
  hold.patch = data => { Object.assign(data, {access_revision: '72', account_revision: 'e'.repeat(32), profiles: []}); data.top_songs[0].top_singer = data.karaoke_king[0].singer = 'New'; };
  await commit(page, state('ready', {access_revision: '72', account_revision: 'e'.repeat(32)}));
  await waitFor(() => panel.evaluate((el, a) => !el.querySelector(`option[value="${a}"]`) && !el.querySelector('.sc'), profileA), 'the earlier account is gone');
  release(); await page.waitForTimeout(200);
  assert.equal(await panel.locator('.sc').count(), 0);
  second(); await plays(page, 2);
  assert.equal(requests.at(-1), q('month').replace('71', '72'));
  // Signing out leaves this device, without the account.
  await commit(page, state('signed_out', {access_revision: '73'}));
  await plays(page, 15);
  const out = await view(panel);
  assert.deepEqual([out.scopes, out.notes, out.help], [[], [], [say('zh', 'stats.account.signIn')]]);
});

test('a refused account read keeps no numbers and recovers by itself', {skip, timeout: 60000}, async t => {
  const {page, panel, entry, hold, requests} = await open(t, 'host', DESKTOP);
  await commit(page, state('ready'));
  hold.status = 503;
  await entry.click();
  await panel.getByText(say('zh', 'stats.account.unavailable'), {exact: true}).waitFor();
  assert.ok(!/\d/.test(await panel.locator('.stats-body').textContent()));
  hold.status = null;
  await plays(page, 3);
  await shut(panel);
  // An outdated read clears, fetches the snapshot once and reads with its new mark alone.
  await page.evaluate(next => {
    state.statePollInFlight = true; // the page's own polling stays out of the count
    window.fetched = 0; window.said = [];
    new MutationObserver(() => { const n = document.querySelector('#play-stats .stats-body > p, #play-stats .stats-body > .sr-only'); if (n) said.push(n.textContent); }).observe(document.body, {childList: true, subtree: true});
    fetchState = async () => { fetched++; if (!next) return false;
      const previous = state.data, data = {...previous, capabilities: {...previous.capabilities, account_history: next}}; next = null;
      BilikaraPlayStats.sync(previous, data); state.data = data; return true; };
  }, state('ready', {access_revision: '72'}));
  Object.assign(hold, {status: 409, times: 1, patch: data => { data.access_revision = '72'; }});
  let from = requests.length;
  await entry.click(); await plays(page, 3); await page.waitForTimeout(400);
  assert.deepEqual([requests.slice(from), await page.evaluate(() => fetched)], [[q('all'), q('all').replace('71', '72')], 1]);
  assert.deepEqual([...new Set(await page.evaluate(() => said))], [say('zh', 'stats.loading'), say('zh', 'stats.account.changing')]);
  await shut(panel); hold.patch = null; await commit(page, state('ready'));
  // The same mark is not sent again; the next change of the account is read.
  Object.assign(hold, {status: 409, times: 1});
  from = requests.length;
  await entry.click();
  await panel.getByText(say('zh', 'stats.account.changed'), {exact: true}).waitFor();
  await page.waitForTimeout(1200);
  assert.deepEqual([requests.length, await page.evaluate(() => fetched)], [from + 1, 2]);
  await panel.locator('[data-act=retry]').click(); await plays(page, 3);
  Object.assign(hold, {status: 409, times: 1});
  await panel.locator('[data-range="30d"]').click();
  await panel.getByText(say('zh', 'stats.account.changed'), {exact: true}).waitFor();
  hold.patch = data => { data.access_revision = '73'; };
  await commit(page, state('ready', {access_revision: '73'})); await plays(page, 2);
  // Two in a row, with a new mark each time.
  hold.patch = data => { data.access_revision = '75'; };
  await page.evaluate(states => { said.length = 0; fetchState = async () => { const next = states.shift(); if (!next) return false;
    const previous = state.data, data = {...previous, capabilities: {...previous.capabilities, account_history: next}};
    BilikaraPlayStats.sync(previous, data); state.data = data; return true; }; }, ['74', '75'].map(access_revision => state('ready', {access_revision})));
  Object.assign(hold, {status: 409, times: 2});
  await panel.locator('[data-range=all]').click(); await plays(page, 3);
  assert.deepEqual([...new Set(await page.evaluate(() => said))], [say('zh', 'stats.loading'), say('zh', 'stats.account.changing')]);
});

test('records that never settle end with a word and a way to retry', {skip, timeout: 60000}, async t => {
  const {page, panel, entry, hold, requests} = await open(t, 'host', DESKTOP);
  await commit(page, state('ready'));
  await entry.click(); await plays(page, 3);
  // Every reply is a step behind the snapshot.
  hold.patch = data => { data.account_revision = 'f'.repeat(32); };
  await commit(page, state('ready', {account_revision: '1'.repeat(32)}));
  await panel.getByText(say('zh', 'stats.account.changed'), {exact: true}).waitFor({timeout: 15000});
  assert.equal(await panel.locator('.sc').count(), 0);
  hold.patch = data => { data.account_revision = '1'.repeat(32); };
  await panel.locator('[data-act=retry]').click(); await plays(page, 3);
  // Behind the word it goes on by itself, but not for a closed sheet.
  hold.patch = data => { data.account_revision = 'f'.repeat(32); };
  await commit(page, state('ready', {account_revision: '2'.repeat(32)}));
  await panel.getByText(say('zh', 'stats.account.changed'), {exact: true}).waitFor({timeout: 15000});
  await shut(panel);
  const count = requests.length;
  await page.waitForTimeout(8500);
  assert.equal(requests.length, count);
});

test('a deletion that is not settled stays named until the Host knows', {skip, timeout: 60000}, async t => {
  const {page, panel, entry, hold, requests} = await open(t, 'host', DESKTOP);
  // Before the first restore there is nothing to show, and nothing is asked.
  await commit(page, state('deleting_one_unrestored'));
  await entry.click(); await view(panel); await panel.locator('[data-scope=account]').click();
  await panel.getByText(say('zh', 'stats.account.whyDeleting'), {exact: true}).waitFor();
  assert.deepEqual(requests, ['?range=all']);
  // Readable and offline: both are said, and the deleted singer stays out.
  Object.assign(hold, {reply: 'deleting_one', patch: data => { data.sync.offline = true; }});
  await commit(page, state('deleting_one')); await plays(page, 2);
  const names = () => panel.locator('.stats-profile option').evaluateAll(all => all.map(o => o.value));
  assert.deepEqual([(await view(panel)).notes.slice(1), await names()], [[say('zh', 'stats.account.cannotSync'), say('zh', 'stats.account.deleting')], ['', profileA]]);
  // Settled: the words go, the singer does not come back.
  hold.patch = data => { data.account_revision = '5'.repeat(32); data.records.delete_pending = false; };
  await commit(page, state('ready', {account_revision: '5'.repeat(32)})); await waitFor(async () => (await view(panel)).notes.length === 1, 'only the scope');
  assert.deepEqual([(await view(panel)).plays, await names(), requests.length], ['2', ['', profileA], 3]);
});

test('this page hides the account while it deletes from it, whatever the snapshots show', {skip, timeout: 60000}, async t => {
  const {page, panel, entry, hold, requests} = await open(t, 'host', DESKTOP);
  await commit(page, state('ready'));
  await entry.click(); await plays(page, 3);
  await panel.locator('.stats-profile').selectOption(profileB); await plays(page, 1);
  const gone = () => panel.evaluate(el => [el.querySelectorAll('.sc').length, el.querySelectorAll('.stats-profile option').length]);
  const before = requests.length;
  await page.evaluate(() => BilikaraPlayStats.deleting(true));
  assert.deepEqual(await gone(), [0, 0]);
  // Snapshots, a reopened sheet and a chosen period bring nothing back meanwhile.
  await commit(page, state('ready', {account_revision: '2'.repeat(32)})); await page.waitForTimeout(400);
  await shut(panel); await entry.click(); await panel.locator('[data-range="30d"]').click(); await page.waitForTimeout(100);
  assert.deepEqual([await gone(), requests.length], [[0, 0], before]);
  // The end is read again, also when it failed: the Host says what is left.
  Object.assign(hold, {reply: 'deleting_one', patch: data => { data.account_revision = '2'.repeat(32); data.records.delete_pending = false; }});
  await page.evaluate(() => BilikaraPlayStats.deleting(false));
  await plays(page, 2);
  assert.deepEqual(requests.slice(before), [q('month')], 'one read, without the filter');
  assert.deepEqual(await panel.locator('.stats-profile option').evaluateAll(all => all.map(o => o.value)), ['', profileA]);
});

test('a page that is left closes the sheet and takes no late reply', {skip, timeout: 60000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', DESKTOP);
  await commit(page, state('ready'));
  const release = gate(hold);
  await entry.click(); await panel.waitFor();
  const leave = () => page.evaluate(() => { window.dispatchEvent(new PageTransitionEvent('pagehide', {persisted: true})); window.dispatchEvent(new PageTransitionEvent('pageshow', {persisted: true})); });
  await leave(); release(); await page.waitForTimeout(500);
  assert.deepEqual([await panel.count(), await entry.getAttribute('aria-expanded')], [0, 'false']);
  await commit(page, state('ready'));
  await entry.click(); await plays(page, 3);
  await leave(); assert.equal(await panel.count(), 0);
});

test('a press or Escape in a dialog above the sheet leaves the sheet open', {skip, timeout: 60000}, async t => {
  const {page, panel, entry} = await open(t, 'host', DESKTOP), prompt = page.locator('#remote-names-prompt');
  await commit(page, state('ready'));
  await entry.click(); await plays(page, 3);
  // The question that follows every QR sign-in, as the Host asks it.
  await page.evaluate(() => {
    const meta = {enabled: true, status: 'ready', generation: 100, allow_remote_names: false, qr_prompt: false};
    const publish = () => { state.data = {...state.data, user_sync: {...meta}}; BilikaraUserSync.sync(); };
    apiPost = async () => { meta.qr_prompt = false; return {}; };
    fetchState = async () => publish();
    window.signIn = () => { meta.generation++; meta.qr_prompt = true; publish(); };
    publish();
  });
  const kept = async what => { await page.waitForTimeout(300); assert.ok(await panel.isVisible(), what); assert.equal(await entry.getAttribute('aria-expanded'), 'true', what); };
  const beside = () => page.mouse.click(400, 740);
  for (const [what, answer] of Object.entries({
    yes: () => prompt.locator('#remote-names-yes').click(), no: () => prompt.locator('#remote-names-no').click(), close: () => prompt.locator('#remote-names-close').click(),
    'beside it': beside, Escape: () => page.keyboard.press('Escape'),
  })) {
    await page.evaluate(() => signIn()); await prompt.waitFor(); await answer(); await prompt.waitFor({state: 'hidden'}); await kept(what);
  }
  // Layers that are no dialog elements: a confirmation, and a rating with a backdrop of its own.
  const confirm = page.locator('#confirm-popover'), rating = page.locator('.rating-card');
  for (const [what, answer] of Object.entries({cancel: () => page.locator('#confirm-cancel').click(), Escape: () => page.keyboard.press('Escape')})) {
    await page.evaluate(() => openConfirm({type: 'duplicate-add', url: 'https://www.bilibili.com/video/BV1234567890', message: 'again?'}));
    await confirm.waitFor(); await answer(); await confirm.waitFor({state: 'hidden'}); await kept('confirmation: ' + what);
  }
  for (const [what, answer] of Object.entries({card: async () => { await rating.locator('#rating-dialog-title').click(); await page.locator('[data-rating-close].rating-close').click(); }, backdrop: beside, Escape: () => page.keyboard.press('Escape')})) {
    await page.evaluate(() => openRatingPrompt({id: 'fixture', bvid: 'BV1234567890', title: 'Fixture'}, {manual: true}));
    await rating.waitFor(); await answer(); await rating.waitFor({state: 'detached'}); await kept('rating: ' + what);
  }
  // Nothing lies above it any more: Escape and a press beside the sheet close it. The
  // phone access menu that shows on hover and the playback controls are dialogs only by role.
  await panel.locator('.icon-close').focus(); await page.locator('#remote-mini-trigger').hover(); await page.locator('#remote-mini-popover').waitFor();
  await page.keyboard.press('Escape'); await panel.waitFor({state: 'detached'}); await page.mouse.move(400, 740);
  for (const place of ['#stage-control-tray', '.player-panel']) {
    await entry.click(); await panel.waitFor(); await page.locator(place).dispatchEvent('pointerdown'); await panel.waitFor({state: 'detached'});
  }
});

test('an account that becomes readable takes its place once, unless the reader has begun', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, requests, hold} = await open(t, 'host', DESKTOP), arrival = panel.locator('[data-arrival]');
  const said = {textContent: () => panel.evaluate(el => el.querySelector('[data-arrival]')?.textContent ?? ''), getAttribute: name => arrival.getAttribute(name)};
  const begin = async key => { await commit(page, state(key)); await entry.click(); const v = await view(panel); assert.deepEqual([v.scope, v.plays, await said.textContent()], [key in REASON ? 'device' : null, '15', ''], key); };
  const focused = () => page.evaluate(() => { const el = document.activeElement; return el.dataset.scope ?? el.dataset.act ?? el.tagName; });
  // Signed out, syncing off, the service away: whatever the reason was.
  for (const [lang, key] of [['zh', 'signed_out'], ['en', 'sync_off'], ['ja', 'unconfigured'], ['zh', 'conflict']]) {
    await page.evaluate(lang => setLanguage(lang), lang);
    await begin(key); requests.length = 0;
    // A step on the way that is still unreadable changes nothing but the reason.
    await commit(page, state('restoring')); await page.waitForTimeout(100); assert.equal((await view(panel)).scope, 'device');
    await commit(page, state('ready')); await plays(page, 3);
    const v = await view(panel);
    assert.deepEqual([v.scope, v.range, v.notes[0].startsWith(say(lang, 'stats.account.only')), requests], ['account', 'all', true, [q('all')]], key);
    assert.equal(await said.textContent(), say(lang, 'stats.account.arrived')); assert.equal(await said.getAttribute('role'), 'status');
    assert.equal(await focused(), 'close');
    // Once per opening: what leaves later follows the ordinary rules.
    await commit(page, state(key)); await plays(page, 15); assert.equal(await said.textContent(), '');
    await commit(page, state('ready')); await page.waitForTimeout(300);
    const later = await view(panel); assert.deepEqual([later.scope, later.notes], ['device', []], 'no second switch');
    await panel.locator('[data-scope=account]').click(); await plays(page, 3); assert.equal(await said.textContent(), '', 'asked for by name');
    await shut(panel);
  }
  // The focus may stand on something that leaves with the device report.
  await begin('signed_out'); await panel.locator('.stats-body').evaluate(el => { const b = Object.assign(document.createElement('button'), {textContent: 'x'}); el.append(b); b.focus({preventScroll: true}); });
  await commit(page, state('ready')); await plays(page, 3); assert.equal(await focused(), 'account'); await shut(panel);
  // A read that fails stays with the account and says so: it does not jump back.
  await begin('signed_out'); hold.status = 503; await commit(page, state('ready'));
  await panel.getByText(say('zh', 'stats.account.unavailable'), {exact: true}).waitFor(); assert.equal((await view(panel)).scope, 'account'); hold.status = null; await shut(panel);
  // Whoever has chosen, scrolled or put a hand on the cards is left alone.
  const cards = panel.locator('.stats-body'), at = await (async () => { await begin('signed_out'); const b = await cards.boundingBox(); await shut(panel); return [b.x + b.width / 2, b.y + 80]; })();
  for (const [what, act] of [
    ['this device', () => panel.locator('[data-scope=device]').click()],
    ['30 days', () => panel.locator('[data-range="30d"]').click()],
    ['there and back', async () => { await panel.locator('[data-scope=account]').click(); await panel.locator('[data-scope=device]').click(); }],
    // Back at the start only after the event has told of the way there: until then a page may see just the start.
    ['a wheel', async () => {
      await page.mouse.move(...at);
      await cards.evaluate(el => { window.scrolled = new Promise(resolve => el.addEventListener('scroll', () => { if (el.scrollTop > 0) resolve(); }, {capture: true})); });
      await page.mouse.wheel(0, 200); await page.evaluate(() => scrolled); await cards.evaluate(el => { el.scrollTop = 0; });
    }],
    ['a drag', async () => { await page.mouse.move(...at); await page.mouse.down(); await page.mouse.move(at[0] + 30, at[1], {steps: 3}); await page.mouse.up(); }],
    ['a moving touch', () => cards.dispatchEvent('touchmove')],
    ['a held press', async () => { await page.mouse.move(...at); await page.mouse.down(); }],
  ]) {
    await begin(/device|there/.test(what) ? 'sync_off' : 'signed_out'); await act(); await view(panel);
    await commit(page, state('ready')); await page.waitForTimeout(400); await page.mouse.up();
    const v = await view(panel); assert.deepEqual([v.scope, v.notes, v.scopes, await said.textContent()], ['device', [], ['account', 'device'], ''], what);
    await commit(page, state('signed_out')); await commit(page, state('ready')); await page.waitForTimeout(200); assert.equal((await view(panel)).scope, 'device', what + ', later');
    await panel.locator('[data-scope=account]').click(); await plays(page, 3); await shut(panel);
  }
  // A closed sheet asks for nothing, and one opened later opens on the account.
  requests.length = 0; await commit(page, state('signed_out')); await commit(page, state('ready')); await page.waitForTimeout(200);
  assert.deepEqual([requests, await panel.count()], [[], 0]);
  await entry.click(); await plays(page, 3); assert.equal(await said.textContent(), '');
});

test('the phone deck waits for the account too, until it is slid', {skip, timeout: 60000}, async t => {
  const {page, panel, entry} = await open(t, 'host', PHONE, {phone: true});
  for (const slide of [false, true]) {
    await commit(page, state('signed_out')); await entry.click(); assert.equal((await view(panel)).scope, null);
    const deck = panel.locator('.deck'); await deck.focus();
    if (slide) { await page.keyboard.press('ArrowRight'); await panel.locator('.sc.is-active:not(.sc--intro)').waitFor(); }
    await commit(page, state('ready')); await page.waitForTimeout(400);
    const v = await view(panel);
    assert.deepEqual([v.scope, v.notes], [slide ? 'device' : 'account', []]);
    assert.equal(await panel.evaluate(el => el.contains(document.activeElement) && document.activeElement !== el), true, 'the focus stays in the sheet');
    await shut(panel);
  }
});

test('reading the same card again keeps the place and the focus', {skip, timeout: 90000}, async t => {
  for (const [viewport, options] of [[PHONE, {phone: true}], [DESKTOP, {}]]) {
    const {page, panel, entry, hold, requests} = await open(t, 'host', viewport, options), phone = Boolean(options.phone);
    await commit(page, state('ready')); await entry.click(); await plays(page, 3);
    if (phone) await panel.locator('[data-go="1"]').click(); else await panel.locator('[data-act=replay]').focus();
    const where = () => panel.evaluate((el, phone) => { const f = document.activeElement;
      return [Math.round(phone ? el.querySelector('.sc--song .sc-inner').scrollTop : el.querySelector('.stats-body').scrollTop), f.dataset.go ?? f.dataset.act ?? f.dataset.scope ?? f.className]; }, phone);
    if (phone) await page.waitForFunction(() => document.querySelector('#play-stats .sc--song.is-active'));
    await panel.evaluate((el, phone) => { (phone ? el.querySelector('.sc--song .sc-inner') : el.querySelector('.stats-body')).scrollTop = phone ? 60 : 420; }, phone);
    await page.waitForTimeout(200);
    const before = await where(), count = requests.length;
    assert.ok(before[0] >= 40, JSON.stringify(before));
    hold.patch = data => { data.account_revision = '6'.repeat(32); };
    await commit(page, state('ready', {account_revision: '6'.repeat(32)}));
    await waitFor(() => requests.length === count + 1, 'the same view again'); await page.waitForTimeout(200);
    assert.deepEqual(await where(), before);
    // A note that takes another line moves the cards down, never under its edge.
    if (!phone) {
      await panel.evaluate(el => { el.querySelector('.stats-body').scrollTop = 0; });
      const high = () => panel.evaluate(el => Math.round(el.querySelector('.stats-body').getBoundingClientRect().top)), line = await high();
      hold.patch = data => { data.account_revision = '4'.repeat(32); data.sync = {...data.sync, pending: 12, offline: true}; };
      await commit(page, state('ready', {account_revision: '4'.repeat(32)}));
      await waitFor(() => requests.length === count + 2, 'a longer note'); await page.waitForTimeout(200);
      assert.ok(await high() > line, 'the note has grown'); assert.equal((await where())[0], 0);
      await panel.evaluate(el => { el.querySelector('.stats-body').scrollTop = 420; });
    }
    // Focus on the sheet itself, where WebKit leaves it after a press, is not moved to a control.
    await panel.evaluate(el => { el.tabIndex = -1; el.focus({preventScroll: true}); });
    const onSheet = () => panel.evaluate(el => document.activeElement === el), last = requests.length;
    assert.ok(await onSheet());
    hold.patch = data => { data.account_revision = '5'.repeat(32); };
    await commit(page, state('ready', {account_revision: '5'.repeat(32)}));
    await waitFor(() => requests.length === last + 1, 'a reading under the sheet'); await page.waitForTimeout(200);
    assert.ok(await onSheet(), await panel.evaluate(() => document.activeElement.outerHTML.slice(0, 120)));
    // Another view starts at its top.
    hold.reply = 'all'; await panel.locator('[data-range="30d"]').click(); await view(panel); await page.waitForTimeout(100);
    if (phone) assert.equal((await where())[0], 0);
  }
});

test('limits, deletions and empty records are stated in three languages at 320px', {skip, timeout: 120000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', PHONE, {phone: true});
  for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang);
    const s = key => say(lang, 'stats.account.' + key);
    const read = async (reply, patch, month) => {
      const key = contract.states[reply] ? reply : 'ready';
      hold.reply = reply; hold.patch = patch;
      // A mouse left where the entry was would open the help above the controls.
      await commit(page, state(key)); await entry.click(); await page.mouse.move(1, 1); await view(panel);
      // Singer B sang once, more than a month ago.
      if (month) { await panel.locator('.stats-profile').selectOption(profileB); await view(panel); await panel.locator('[data-range="30d"]').click(); }
      const v = await view(panel);
      const extra = await panel.evaluate(el => ({text: el.textContent, empty: [...el.querySelectorAll('.sc--empty :is(.sc-h, .sc-p)')].map(n => n.textContent),
        fits: [...el.querySelectorAll('.stats-note, .stats-controls button')].every(n => !n.clientWidth || n.scrollWidth <= n.clientWidth + 1)}));
      assert.ok(extra.fits, lang); assert.ok(!/undefined|null|NaN/i.test(extra.text), lang);
      await shut(panel);
      return {...v, ...extra};
    };
    const never = data => { Object.assign(data, {top_songs: [], karaoke_king: []}); data.totals.plays = data.records.plays = 0; };
    // The help says what is always so; the sheet itself only what is wrong now.
    const capped = await read('capped'), deleting = await read('deleting_one'), quiet = await read(null, data => { delete data.sync.as_of; data.sync.pending = 0; });
    assert.deepEqual([capped.notes, capped.help.slice(0, 2), capped.help.at(-1)], [[], scopeHelp(lang), s('capped')], lang);
    assert.deepEqual([deleting.notes, deleting.help.length], [[s('deleting')], 4], lang);
    assert.deepEqual([quiet.notes, quiet.help], [[], scopeHelp(lang)], lang + ': an unknown time is left out');
    assert.equal((await read(null, never)).empty[0], say(lang, 'stats.emptyT'), lang);
    assert.equal((await read(null, null, true)).empty[0], say(lang, 'stats.emptyMT'), lang);
    // A long uploader name stays inside its card.
    for (const owner of ['歌'.repeat(24), 'W'.repeat(36)]) {
      hold.reply = null; hold.patch = data => { data.top_songs[0].owner_name = owner; };
      await commit(page, state('ready')); await entry.click(); await view(panel);
      const wide = await panel.locator('.sc--song').evaluate(card => { const inner = card.querySelector('.sc-inner'), name = card.querySelector('.owner span');
        return [inner.scrollWidth - inner.clientWidth, card.querySelector('.owner').getBoundingClientRect().right <= card.getBoundingClientRect().right, name.scrollWidth > name.clientWidth]; });
      assert.deepEqual(wide, [0, true, true], lang);
      await shut(panel);
    }
    const hidden = await read('deleting_one', never);
    assert.deepEqual([hidden.empty[0], hidden.notes.at(-1)], [say(lang, 'stats.emptyT'), s('deleting')], lang);
  }
});

test('without a sign-in the sheet is the device report and says how to see an account', {skip, timeout: 90000}, async t => {
  for (const [viewport, options] of [[{width: 320, height: 568}, {phone: true}], [{width: 393, height: 760}, {phone: true}], [{width: 700, height: 800}, {}], [{width: 1440, height: 900}, {}]]) {
    const {page, panel, entry, requests} = await open(t, 'host', viewport, options);
    // Every visible part of the sheet, but the help button, with its place and text.
    const parts = () => panel.evaluate(el => [...el.querySelectorAll('*')].filter(n => n.getClientRects().length && !n.closest('.cache-advanced-info')).map(n => {
      const r = n.getBoundingClientRect(); return [n.tagName, n.childElementCount ? '' : n.textContent, ...[r.x, r.y, r.width, r.height].map(Math.round)].join(' '); }));
    for (const lang of LANGS) {
      await page.evaluate(lang => setLanguage(lang), lang);
      await commit(page); await entry.click(); await view(panel); await page.waitForTimeout(150);
      const before = await parts(); await shut(panel);
      for (const key of ['unconfigured', 'signed_out']) {
        await commit(page, state(key)); await entry.click();
        const v = await view(panel); await page.waitForTimeout(150);
        assert.deepEqual([v.scopes, v.notes, v.plays, v.help], [[], [], '15', key === 'signed_out' ? [say(lang, 'stats.account.signIn')] : null], lang + key);
        assert.deepEqual(await parts(), before, `${viewport.width} ${lang} ${key}`);
        if (key !== 'signed_out') await shut(panel);
      }
      // The first Escape closes the help, the second one the sheet.
      const bubble = panel.locator('#stats-info'), button = panel.locator('.cache-advanced-info-button');
      await button.click(); await bubble.waitFor();
      const box = await bubble.boundingBox();
      assert.ok(box.x >= 0 && box.y >= 0 && box.x + box.width <= viewport.width && box.y + box.height <= viewport.height, JSON.stringify(box));
      await page.keyboard.press('Escape'); await bubble.waitFor({state: 'hidden'}); assert.ok(await panel.isVisible());
      await page.keyboard.press('Escape'); await panel.waitFor({state: 'detached'});
    }
    assert.ok(requests.every(url => url === '?range=all'));
  }
});

test('signing in while the sheet is open keeps the period and its focus', {skip, timeout: 60000}, async t => {
  const {page, panel, entry} = await open(t, 'host', DESKTOP), month = panel.locator('[data-range="30d"]');
  const now = async () => { const v = await view(panel); return [v.scope, v.range, await month.evaluate(el => el === document.activeElement)]; };
  await commit(page, state('signed_out')); await entry.click(); await view(panel);
  await month.click(); await view(panel); await month.focus();
  await commit(page, state('restoring')); assert.deepEqual(await now(), ['device', '30d', true]);
  await commit(page, state('ready')); await page.waitForTimeout(200); assert.deepEqual(await now(), ['device', '30d', true]);
  await commit(page, state('signed_out')); assert.deepEqual(await now(), [null, '30d', true]);
  // The switch leaves with the account; its focus stays inside the sheet.
  await commit(page, state('ready')); await panel.locator('[data-scope=account]').click(); await plays(page, 3);
  await commit(page, state('signed_out')); await plays(page, 15);
  assert.ok(await panel.evaluate(el => el.contains(document.activeElement)));
});

// Four plays show the hint about little data as well; fifty-seven do not.
function report(count) {
  const songs = ['晴天', '海阔天空', '富士山下'].map((title, i) => ({rank: i + 1, bvid: 'BV000000000' + i, title, cover_url: '', owner_name: '某位很长名字的UP主频道', count: 9 - i, last_played_at: 1793300000, top_singer: '小明'}));
  return {totals: {plays: count, distinct_songs: 3, sessions: null, distinct_singers: 3, unnamed_plays: 0}, top_songs: songs,
    karaoke_king: ['小明', '小红', '阿伟'].map((singer, i) => ({rank: i + 1, singer, count: 9 - i, distinct_songs: 5, favorite_song: songs[0], share: 0.4})),
    night_owl: {singer: '小明', latest_at: 1793491200, latest_local_time: '02:10', night_minutes: 1570, late_night_count: 3, song: songs[1]}};
}
for (const count of [4, 57]) test(`the five cards of ${count} plays need no scrolling of their own on a phone`, {skip, timeout: 90000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', {width: 360, height: 740}, {phone: true});
  hold.device = report(count);
  hold.patch = data => Object.assign(data, report(count));
  for (const [width, height] of [[360, 740], [393, 760], [320, 568]]) for (const lang of LANGS) {
    await page.setViewportSize({width, height}); await page.evaluate(lang => setLanguage(lang), lang);
    const read = async (key, scope) => {
      await commit(page, key && state(key)); await entry.click(); await page.mouse.move(1, 1); await view(panel);
      if (scope) { await panel.locator(`[data-scope=${scope}]`).click(); await view(panel); }
      const seen = await panel.evaluate(el => {
        const box = q => { const n = el.querySelector(q); return n?.getClientRects().length ? n.getBoundingClientRect() : null; }, controls = box('.stats-controls'), pill = box('.stats-profile');
        return {over: [...el.querySelectorAll('.sc-inner')].map(n => n.scrollHeight - n.clientHeight), sheet: el.scrollHeight - el.clientHeight,
          rows: controls && Math.round(controls.height / 48), pill: pill && [Math.round(pill.height), pill.width >= 64, pill.right <= controls.right + 1],
          cut: [...el.querySelectorAll('.stats-controls button')].filter(n => n.scrollWidth > n.clientWidth + 1).map(n => n.textContent), note: box('.stats-notes')?.height ?? 0};
      });
      await shut(panel);
      return seen;
    };
    const what = [width, lang].join(' '), before = await read();
    for (const scope of ['account', 'device']) {
      const now = await read('ready', scope);
      assert.equal(now.over.length, 5);
      now.over.forEach((over, i) => assert.ok(over <= (width > 320 ? 0 : before.over[i]), `${what} ${scope} card ${i}: ${over}, was ${before.over[i]}`));
      assert.deepEqual([now.sheet <= 0, now.rows <= 2, now.cut, now.note], [true, true, [], 0], what);
      assert.deepEqual(now.pill, scope === 'account' ? [44, true, true] : null, what);
    }
    // What the reader must know is one short line; every other reason is in the help.
    if (width === 360) for (const [key, [, short]] of Object.entries(REASON)) {
      const now = await read(key);
      assert.deepEqual([now.note, now.over.filter(over => over > 0)], [short ? 16 : 0, []], `${lang} ${key}`);
    }
    if (width === 360) for (const patch of [data => { data.sync.offline = true; }, data => { data.records.delete_pending = true; }]) {
      const usual = hold.patch;
      hold.patch = data => { usual(data); patch(data); };
      const now = await read('ready', 'account'); hold.patch = usual;
      assert.deepEqual([now.note, now.over.filter(over => over > 0)], [16, []], lang);
    }
  }
});

for (const [viewport, options] of [[{width: 320, height: 568}, {phone: true}], [{width: 393, height: 760}, {phone: true}], [{width: 700, height: 800}, {}], [{width: 1440, height: 900}, {}]]) {
  test(`changing the scope moves no control at ${viewport.width}px, and a reason follows right below them`, {skip, timeout: 90000}, async t => {
    const {page, panel, entry} = await open(t, 'host', viewport, options);
    const box = q => panel.locator(q).evaluate(el => { const r = el.getBoundingClientRect(); return [r.x, r.y, r.width].map(Math.round); });
    for (const lang of LANGS) {
      await page.evaluate(lang => setLanguage(lang), lang);
      for (const key of ['ready', 'restoring', 'sync_off']) {
        await commit(page, state(key)); await entry.click(); await page.mouse.move(1, 1); await view(panel);
        const what = `${viewport.width} ${lang} ${key}`, scopes = [], ranges = [];
        for (const scope of ['device', 'account', 'device']) {
          await panel.locator(`[data-scope=${scope}]`).click(); await view(panel); await page.mouse.move(1, 1);
          scopes.push(await box('[data-scopes]'));
          if (scope === 'device' || key === 'ready') ranges.push((await box('.seg:has([data-range])')).slice(0, 2));
          if (scope === 'device' || key === 'ready') continue;
          // Left like every other text, close to the controls, and no last word alone.
          const seen = await panel.evaluate(el => {
            const p = el.querySelector('.stats-state p'), scopes = el.querySelector('[data-scopes]').getBoundingClientRect(), range = document.createRange();
            range.selectNodeContents(p);
            const lines = new Map(); for (const r of range.getClientRects()) lines.set(Math.round(r.top), (lines.get(Math.round(r.top)) ?? 0) + r.width);
            return {gap: Math.round(p.getBoundingClientRect().top - scopes.bottom), left: Math.round(p.getBoundingClientRect().left - scopes.left), last: [...lines.values()].at(-1)};
          });
          assert.ok(seen.gap >= 8 && seen.gap <= 24 && seen.left === 0 && seen.last >= 40, what + JSON.stringify(seen));
        }
        assert.deepEqual([new Set(scopes.map(String)).size, new Set(ranges.map(String)).size], [1, 1], what + JSON.stringify([scopes, ranges]));
        await shut(panel);
      }
    }
  });
}

test('one of a kind is singular in English, and the period stays in one piece', {skip, timeout: 60000}, async t => {
  const {page, panel, entry, hold} = await open(t, 'host', {width: 360, height: 740}, {phone: true});
  const first = () => panel.locator('.sc--intro').evaluate(el => [el.textContent.replace(/\s+/g, ' '), el.querySelector('.sc-when').getClientRects().length]);
  for (const lang of LANGS) {
    await page.evaluate(lang => setLanguage(lang), lang); await commit(page, state('ready')); await entry.click(); await plays(page, 3);
    assert.equal((await first())[1], 1, lang);
    await panel.locator('.stats-profile').selectOption(profileB); await plays(page, 1);
    const [text, pieces] = await first();
    assert.equal(pieces, 1, lang);
    if (lang === 'en') assert.ok(await panel.locator('.sc--intro .big .u').textContent() === 'song' && text.includes('1 singer · 1 different song ·'), text);
    await shut(panel);
    // The sentences with a number in them, for one and for two.
    for (const n of [1, 2]) {
      hold.patch = data => { data.totals.unnamed_plays = n; data.tag_unavailable = false; data.top_tags = [{tag: 'Rock', count: n}];
        data.night_owl = {singer: 'A', latest_at: 1793491200, latest_local_time: '02:10', night_minutes: 1570, late_night_count: n, song: {bvid: 'BV1xx411c7mD', title: 'Late'}}; };
      await commit(page, state('ready')); await entry.click(); await plays(page, 3);
      const text = await panel.evaluate(el => ['.sc--tag', '.sc--night', '.anon'].map(q => el.querySelector(q).textContent.replace(/\s+/g, ' ')));
      const want = lang === 'en' ? [`${n} play${n > 1 ? 's' : ''} carried this tag`, `${n} song${n > 1 ? 's' : ''} between midnight and 5 AM`, `${n} unnamed play${n > 1 ? 's' : ''}`]
        : ['tagCount', 'nightCount', 'unnamedCount'].map(key => say(lang, 'stats.' + key).replace('{count}', n));
      assert.ok(want.every((part, k) => text[k].includes(part)), JSON.stringify([want, text]));
      await shut(panel);
    }
    hold.patch = null;
  }
});

test('a Remote keeps its device report', {skip, timeout: 60000}, async t => {
  const {page, panel, entry, requests} = await open(t, 'remote', {width: 360, height: 760});
  await commit(page, state('ready'));
  await entry.click();
  const v = await view(panel);
  assert.deepEqual([v.scopes, v.notes, v.plays, requests, await panel.evaluate(el => el.hasAttribute('data-scoped'))], [[], [], '15', ['?range=all'], false]);
});
