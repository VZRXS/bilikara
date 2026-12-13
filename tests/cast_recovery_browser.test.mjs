// Cast recovery way out (shared Host/Remote dialog, static/cast-recovery.js).
// The production dialog markup, styles and module run in Chromium; the HTTP
// boundary and snapshots are fixtures. Rust owns the stage and time left
// (cast_session::tests::playback_controls_during_recovery_report_it_and_offer_local_or_retry).
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {chromium} from 'playwright';

const read = name => readFileSync(new URL(`../static/${name}`, import.meta.url), 'utf8');
const dictionary = JSON.parse(read('i18n.json')).languages;
const dialogOf = html => html.slice(html.indexOf('<dialog id="cast-recovery-dialog"'), html.indexOf('</dialog>', html.indexOf('<dialog id="cast-recovery-dialog"')) + 9);
const clients = {
  host: {dialog: dialogOf(read('index.html')), styles: ['styles.css', 'host-layout.css', 'ui-surfaces.css'], root: platform => `data-host-platform="${platform}"`},
  remote: {dialog: dialogOf(read('remote.html')), styles: ['remote.css', 'request-tabs.css', 'ui-surfaces.css'], root: () => 'data-ui-client="remote"'},
};
const recovering = {phase: 'recovering', remaining_ms: 12400, retry_available: false};
const waiting = {phase: 'waiting_network', remaining_ms: 540000, retry_available: true};

async function open(t, {client = 'host', platform = 'desktop', width = 700, language = 'zh', transport = 'local'} = {}) {
  const browser = await chromium.launch({headless: true});
  t.after(() => browser.close());
  const page = await browser.newPage({viewport: {width, height: 760}, hasTouch: true});
  const errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  const {dialog, styles, root} = clients[client];
  await page.setContent(`<html ${root(platform)}><head><style>${styles.map(read).join('\n')}</style></head><body>${dialog}</body></html>`);
  await page.evaluate(({dictionary, language, client, transport}) => {
    const calls = [], waiting = [], errors = [], accepted = [];
    window.state = {data: {state_revision: 1, media_output: {target: 'local', recovery: null}}};
    window.BilikaraRemoteTransport = {mode: transport};
    window.t = (key, values = {}) => Object.entries(values).reduce((text, [name, value]) => text.replaceAll(`{${name}}`, String(value)), dictionary[window.fixtureLanguage][key] || key);
    window.fixtureLanguage = language;
    window.fixture = {calls, errors, accepted,
      update(recovery) { state.data = {...state.data, state_revision: state.data.state_revision + 1, media_output: {...state.data.media_output, recovery}}; BilikaraCastRecovery.sync(); },
      resolve(value) { waiting.shift().resolve(value); },
      reject(message) { waiting.shift().reject(new Error(message)); },
      language(value) { window.fixtureLanguage = value; document.querySelectorAll('[data-i18n]').forEach(node => { node.textContent = t(node.dataset.i18n); }); BilikaraCastRecovery.sync(); },
    };
    window.fixtureOptions = {
      t, remote: client === 'remote',
      getData: () => state.data,
      request: (path, payload) => { calls.push({path, payload}); return new Promise((resolve, reject) => waiting.push({resolve, reject})); },
      accept: snapshot => { accepted.push(snapshot); state.data = snapshot; BilikaraCastRecovery.sync(); },
      onError: message => errors.push(message),
      actionsAvailable: client === 'remote' ? () => BilikaraRemoteTransport.mode === 'local' : undefined,
      open: dialog => {
        dialog.style.setProperty('--visible-top', '0px'); dialog.style.setProperty('--visible-left', '0px');
        dialog.style.setProperty('--visible-height', innerHeight + 'px'); dialog.style.setProperty('--visible-width', innerWidth + 'px');
        dialog.showModal();
      },
      close: dialog => dialog.close(),
    };
  }, {dictionary, language, client, transport});
  await page.addScriptTag({content: read('cast-recovery.js')});
  await page.evaluate(() => { BilikaraCastRecovery.install(fixtureOptions); fixture.language(fixtureLanguage); });
  return page;
}

const ui = page => page.evaluate(() => {
  const node = id => document.getElementById(id);
  return {open: node('cast-recovery-dialog').open, status: node('cast-recovery-status').textContent, note: node('cast-recovery-note').textContent,
    actions: !node('cast-recovery-actions').hidden && node('cast-recovery-actions').getClientRects().length > 0,
    retry: {text: node('cast-recovery-retry').textContent, disabled: node('cast-recovery-retry').disabled, busy: node('cast-recovery-retry').getAttribute('aria-busy')},
    local: {text: node('cast-recovery-local').textContent, disabled: node('cast-recovery-local').disabled, busy: node('cast-recovery-local').getAttribute('aria-busy')}};
});

for (const [client, platform, width] of [['host', 'desktop', 700], ['host', 'android', 360], ['remote', 'remote', 360]]) {
  test(`${client} ${platform}: a rejected control explains the recovery and continues locally`, async t => {
    const page = await open(t, {client, platform, width});
    const local = client === 'remote' ? 'castRecovery.localRemote' : 'castRecovery.local';
    assert.equal(await page.evaluate(() => BilikaraCastRecovery.offer({code: 'cast_busy'})), false);
    assert.equal(await page.evaluate(recovery => BilikaraCastRecovery.offer({code: 'cast_recovering', payload: {recovery}}), recovering), true);
    let view = await ui(page);
    assert.equal(view.open, true);
    assert.equal(view.status, dictionary.zh['castRecovery.reconnecting'].replace('{seconds}', '13'));
    assert.equal(view.note, dictionary.zh[client === 'remote' ? 'castRecovery.noteRecoveringRemote' : 'castRecovery.noteRecovering']);
    assert.equal(view.actions, true);
    // Automatic reconnect already retries; only a network wait takes "retry".
    assert.deepEqual([view.retry.disabled, view.local.disabled], [true, false]);
    assert.equal(view.local.text, dictionary.zh[local]);
    await page.locator('#cast-recovery-local').click();
    await page.locator('#cast-recovery-local').dispatchEvent('click');
    view = await ui(page);
    assert.deepEqual([view.local.busy, view.local.disabled, view.retry.disabled], ['true', true, true]);
    assert.equal(view.local.text, dictionary.zh['castRecovery.switching']);
    assert.deepEqual(await page.evaluate(() => fixture.calls), [{path: '/api/player/cast-recovery', payload: {action: 'local'}}]);
    await page.evaluate(() => fixture.resolve({state_revision: 9, media_output: {target: 'local', recovery: null}}));
    await page.waitForFunction(() => !document.getElementById('cast-recovery-dialog').open);
    view = await ui(page);
    assert.deepEqual([view.local.busy, view.local.disabled], [null, false]);
    assert.equal(await page.evaluate(() => fixture.accepted.length), 1);
  });

  test(`${client} ${platform}: a network wait retries once and closes when recovery ends`, async t => {
    const page = await open(t, {client, platform, width});
    await page.evaluate(recovery => fixture.update(recovery), waiting);
    assert.equal(await page.evaluate(() => BilikaraCastRecovery.offer({code: 'cast_recovering', payload: {}})), true);
    let view = await ui(page);
    assert.equal(view.status, dictionary.zh['castRecovery.waiting'].replace('{minutes}', '9'));
    assert.deepEqual([view.retry.disabled, view.local.disabled], [false, false]);
    await page.locator('#cast-recovery-retry').click();
    view = await ui(page);
    assert.deepEqual([view.retry.busy, view.retry.disabled, view.local.disabled], ['true', true, true]);
    assert.equal(view.retry.text, dictionary.zh['cast.retryingNow']);
    await page.evaluate(() => fixture.reject('fixture failure'));
    await page.waitForFunction(() => !document.getElementById('cast-recovery-retry').hasAttribute('aria-busy'));
    assert.deepEqual(await page.evaluate(() => fixture.errors), ['fixture failure']);
    await page.locator('#cast-recovery-retry').click();
    await page.evaluate(() => fixture.resolve({state_revision: 9, media_output: {target: 'local', recovery: {phase: 'recovering', remaining_ms: 500000, retry_available: false}}}));
    await page.waitForFunction(() => !document.getElementById('cast-recovery-retry').hasAttribute('aria-busy'));
    view = await ui(page);
    assert.equal(view.open, true, 'a retry keeps the explanation while it reconnects');
    assert.equal(view.retry.disabled, true);
    assert.deepEqual(await page.evaluate(() => fixture.calls.map(call => call.payload.action)), ['retry', 'retry']);
    await page.evaluate(() => fixture.update(null));
    assert.equal((await ui(page)).open, false);
    assert.equal(await page.evaluate(() => BilikaraCastRecovery.offer({code: 'cast_recovering', payload: {}})), false,
      'a late refusal after recovery ended leaves the ordinary message');
  });
}

test('a public Remote explains the recovery without LAN casting actions', async t => {
  const page = await open(t, {client: 'remote', platform: 'remote', width: 360, transport: 'internet'});
  assert.equal(await page.evaluate(recovery => BilikaraCastRecovery.offer({code: 'cast_recovering', payload: {recovery}}), recovering), true);
  const view = await ui(page);
  assert.equal(view.actions, false);
  assert.equal(view.note, dictionary.zh['castRecovery.noteUnavailable']);
});

for (const client of ['host', 'remote']) for (const language of ['zh', 'en', 'ja']) {
  test(`${client} recovery dialog fits 360px in ${language} with 44px actions`, async t => {
    const page = await open(t, {client, platform: client === 'host' ? 'android' : 'remote', width: 360, language});
    await page.evaluate(recovery => fixture.update(recovery), waiting);
    await page.evaluate(() => BilikaraCastRecovery.open(state.data.media_output.recovery));
    await page.locator('#cast-recovery-dialog').evaluate(dialog =>
      Promise.all(dialog.getAnimations({subtree: true}).map(animation => animation.finished.catch(() => {}))));
    const geometry = await page.evaluate(() => {
      const dialog = document.getElementById('cast-recovery-dialog').getBoundingClientRect();
      return {dialog: {left: dialog.left, right: dialog.right}, width: innerWidth,
        overflow: [...document.querySelectorAll('#cast-recovery-dialog :is(h2, p, button)')].filter(node => node.scrollWidth > node.clientWidth + 1).map(node => node.id || node.tagName),
        buttons: ['cast-recovery-retry', 'cast-recovery-local', 'cast-recovery-close'].map(id => {
          const box = document.getElementById(id).getBoundingClientRect();
          return {id, height: box.height, left: box.left, right: box.right};
        })};
    });
    assert.ok(geometry.dialog.left >= 0 && geometry.dialog.right <= geometry.width, JSON.stringify(geometry.dialog));
    assert.deepEqual(geometry.overflow, []);
    for (const button of geometry.buttons) {
      assert.ok(button.left >= geometry.dialog.left && button.right <= geometry.dialog.right, JSON.stringify(button));
      if (button.id !== 'cast-recovery-close') assert.ok(button.height >= 44, JSON.stringify(button));
    }
  });
}

test('Host local controls offer the recovery instead of playing while a cast reconnects', async t => {
  const page = await open(t, {client: 'host', platform: 'android', width: 360});
  const app = read('app.js').replace(/\r\n/g, '\n');
  const start = app.indexOf('// While a cast reconnects, its handback holds local playback paused.');
  const end = app.indexOf('async function handlePresentationHostControl(', start);
  assert.ok(start > 0 && end > start);
  await page.addScriptTag({content: app.slice(start, end)});
  assert.equal(await page.evaluate(() => offerCastRecoveryForLocalControl()), false);
  await page.evaluate(recovery => fixture.update(recovery), recovering);
  assert.equal(await page.evaluate(() => offerCastRecoveryForLocalControl()), true);
  assert.equal((await ui(page)).open, true);
  // Wiring: the local toggle, presentation controls and Next all pass through it.
  assert.match(app, /function toggleMountedLocalPlayback\(\) \{[\s\S]{0,260}offerCastRecoveryForLocalControl\(\)/);
  assert.match(app, /async function handlePresentationHostControl\(action, button\) \{\n  const network = networkOutputOwnsPlayback\(\);\n  if \(!network && offerCastRecoveryForLocalControl\(\)\) return;/);
  assert.match(app, /releaseOwnedLocalAdvance\(\);\n    if \(!window\.BilikaraCastRecovery\?\.offer\(error\)\) setAppMessage/);
});

test('Remote player controls and Next hand cast recovery refusals to the shared dialog', () => {
  const remote = read('remote.js');
  for (const name of ['async function sendPlayerControl(', 'async function sendPlayerNext(']) {
    const start = remote.indexOf(name);
    const body = remote.slice(start, remote.indexOf('\n}\n', start));
    assert.ok(start > 0 && body.includes('window.BilikaraCastRecovery?.offer(error)'), name);
  }
  assert.match(remote, /\|\| elements\.castRecoveryDialog\?\.open/);
});
