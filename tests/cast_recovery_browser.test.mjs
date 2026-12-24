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
const recovering = {id: 1, phase: 'recovering', remaining_ms: 12400, retry_available: false};
const waiting = {id: 2, phase: 'waiting_network', remaining_ms: 540000, retry_available: true};
// The refusal Rust returns: the refused recovery and the snapshot at that time.
const refusal = (recovery, revision) => ({code: 'cast_recovering', payload: {recovery,
  data: {state_revision: revision, media_output: {target: 'local', recovery}}}});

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
      // The page's own revision guard: an older snapshot never replaces newer state.
      accept: snapshot => {
        if (!(snapshot.state_revision > state.data.state_revision)) return false;
        accepted.push(snapshot); state.data = snapshot; BilikaraCastRecovery.sync(); return true;
      },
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
  await page.addScriptTag({content: read('export-guard.js')});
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
    // The first refusal can arrive before any snapshot names the recovery.
    assert.equal(await page.evaluate(error => BilikaraCastRecovery.offer(error), refusal(recovering, 2)), true);
    let view = await ui(page);
    assert.equal(view.open, true);
    assert.equal(await page.evaluate(() => state.data.media_output.recovery.id), 1);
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
    assert.deepEqual(await page.evaluate(() => fixture.calls), [{path: '/api/player/cast-recovery', payload: {action: 'local', recovery_id: 1}}]);
    await page.evaluate(() => fixture.resolve({state_revision: 9, media_output: {target: 'local', recovery: null}}));
    await page.waitForFunction(() => !document.getElementById('cast-recovery-dialog').open);
    view = await ui(page);
    assert.deepEqual([view.local.busy, view.local.disabled], [null, false]);
    assert.equal(await page.evaluate(() => fixture.accepted.length), 2);
  });

  test(`${client} ${platform}: a network wait retries once and closes when recovery ends`, async t => {
    const page = await open(t, {client, platform, width});
    await page.evaluate(recovery => fixture.update(recovery), waiting);
    assert.equal(await page.evaluate(recovery => BilikaraCastRecovery.offer({code: 'cast_recovering', payload: {recovery}}), waiting), true);
    let view = await ui(page);
    assert.equal(view.status, dictionary.zh['castRecovery.waiting'].replace('{minutes}', '9'));
    assert.deepEqual([view.retry.disabled, view.local.disabled], [false, false]);
    await page.locator('#cast-recovery-retry').click();
    // A duplicate activation while the first is pending sends nothing.
    await page.locator('#cast-recovery-retry').dispatchEvent('click');
    await page.locator('#cast-recovery-local').dispatchEvent('click');
    view = await ui(page);
    assert.deepEqual([view.retry.busy, view.retry.disabled, view.local.disabled], ['true', true, true]);
    assert.equal(await page.evaluate(() => fixture.calls.length), 1);
    assert.equal(view.retry.text, dictionary.zh['cast.retryingNow']);
    await page.evaluate(() => fixture.reject('fixture failure'));
    await page.waitForFunction(() => !document.getElementById('cast-recovery-retry').hasAttribute('aria-busy'));
    assert.deepEqual(await page.evaluate(() => fixture.errors), ['fixture failure']);
    await page.locator('#cast-recovery-retry').click();
    await page.evaluate(() => fixture.resolve({state_revision: 9, media_output: {target: 'local', recovery: {id: 2, phase: 'recovering', remaining_ms: 500000, retry_available: false}}}));
    await page.waitForFunction(() => !document.getElementById('cast-recovery-retry').hasAttribute('aria-busy'));
    view = await ui(page);
    assert.equal(view.open, true, 'a retry keeps the explanation while it reconnects');
    assert.equal(view.retry.disabled, true);
    assert.deepEqual(await page.evaluate(() => fixture.calls.map(call => call.payload)),
      [{action: 'retry', recovery_id: 2}, {action: 'retry', recovery_id: 2}]);
    await page.evaluate(() => fixture.update(null));
    assert.equal((await ui(page)).open, false);
    assert.equal(await page.evaluate(recovery => BilikaraCastRecovery.offer({code: 'cast_recovering', payload: {recovery}}), waiting), false,
      'a late refusal after recovery ended leaves the ordinary message');
  });
}

test('a late refusal from an ended recovery neither reopens the dialog nor rolls state back', async t => {
  const page = await open(t);
  await page.evaluate(recovery => fixture.update(recovery), recovering); // revision 2
  await page.evaluate(() => fixture.update(null)); // revision 3: recovery 1 ended
  assert.equal(await page.evaluate(error => BilikaraCastRecovery.offer(error), refusal(recovering, 2)), false);
  assert.equal((await ui(page)).open, false);
  assert.deepEqual(await page.evaluate(() => [state.data.state_revision, state.data.media_output.recovery, fixture.accepted.length]), [3, null, 0]);
});

test('a late refusal from recovery A does not open recovery B; B binds the actions', async t => {
  const page = await open(t);
  const second = {...recovering, id: 7, remaining_ms: 30000};
  await page.evaluate(recovery => fixture.update(recovery), recovering); // revision 2
  await page.evaluate(recovery => fixture.update(recovery), second); // revision 3
  assert.equal(await page.evaluate(error => BilikaraCastRecovery.offer(error), refusal(recovering, 2)), false);
  assert.equal((await ui(page)).open, false);
  assert.equal(await page.evaluate(error => BilikaraCastRecovery.offer(error), refusal(second, 3)), true);
  assert.equal((await ui(page)).open, true);
  await page.locator('#cast-recovery-local').click();
  assert.deepEqual(await page.evaluate(() => fixture.calls.map(call => call.payload)), [{action: 'local', recovery_id: 7}]);
  // Rust refuses an action for a recovery it no longer runs.
  await page.evaluate(() => fixture.reject('Casting is not reconnecting'));
  await page.waitForFunction(() => !document.getElementById('cast-recovery-local').hasAttribute('aria-busy'));
  assert.deepEqual(await page.evaluate(() => fixture.errors), ['Casting is not reconnecting']);
});

test('closing and at once reopening keeps the dialog tracked until recovery ends', async t => {
  const page = await open(t);
  await page.evaluate(recovery => fixture.update(recovery), recovering);
  // Wait for the actual queued close event, which fires after the reopen.
  await page.evaluate(() => new Promise(resolve => {
    document.getElementById('cast-recovery-dialog').addEventListener('close', () => setTimeout(resolve, 0), {once: true});
    BilikaraCastRecovery.open(state.data.media_output.recovery);
    BilikaraCastRecovery.close();
    BilikaraCastRecovery.open(state.data.media_output.recovery);
  }));
  assert.deepEqual(await page.evaluate(() => [document.getElementById('cast-recovery-dialog').open, BilikaraCastRecovery.isOpen()]), [true, true]);
  await page.evaluate(() => fixture.update(null));
  assert.deepEqual(await page.evaluate(() => [document.getElementById('cast-recovery-dialog').open, BilikaraCastRecovery.isOpen()]), [false, false]);
});

test('a public Remote explains the recovery without LAN casting actions', async t => {
  const page = await open(t, {client: 'remote', platform: 'remote', width: 360, transport: 'internet'});
  // The public refusal carries only the recovery identity (no Host snapshot);
  // the page checks it against its own public snapshot.
  // Its time may lag the snapshot: the dialog shows the snapshot's.
  const publicRefusal = recovery => ({code: 'cast_recovering', payload: {recovery: {...recovery, remaining_ms: 900000}}});
  await page.evaluate(recovery => fixture.update(recovery), recovering);
  assert.equal(await page.evaluate(error => BilikaraCastRecovery.offer(error), publicRefusal(recovering)), true);
  const view = await ui(page);
  assert.equal(view.open, true);
  assert.equal(view.actions, false);
  assert.equal(view.note, dictionary.zh['castRecovery.noteUnavailable']);
  assert.equal(view.status, dictionary.zh['castRecovery.reconnecting'].replace('{seconds}', '13'));
  await page.evaluate(() => BilikaraCastRecovery.close());
  // A recovery that has ended, or been replaced, is not explained.
  await page.evaluate(() => fixture.update(null));
  assert.equal(await page.evaluate(error => BilikaraCastRecovery.offer(error), publicRefusal(recovering)), false);
  await page.evaluate(recovery => fixture.update(recovery), {...recovering, id: 9});
  assert.equal(await page.evaluate(error => BilikaraCastRecovery.offer(error), publicRefusal(recovering)), false);
  assert.equal((await ui(page)).open, false);
});

test('the public relay forwards only the recovery identity and stage', () => {
  const host = read('internet-remote-host.js').replace(/\r\n/g, '\n');
  const start = host.indexOf('  function sanitizedCastRecovery(value) {');
  const end = host.indexOf('\n  }\n', start) + 5;
  assert.ok(start > 0 && end > start);
  const sanitize = new Function(host.slice(start, end) + '\nreturn sanitizedCastRecovery;')();
  assert.deepEqual(sanitize({id: 7, phase: 'waiting_network', remaining_ms: 540000.4, retry_available: true,
    data: {current_item: {title: 'private'}}, extra: 'private'}),
  {id: 7, phase: 'waiting_network', remaining_ms: 540000, retry_available: true});
  for (const bad of [null, {}, {id: '7', phase: 'recovering', remaining_ms: 1}, {id: 7, phase: 'other', remaining_ms: 1},
    {id: 7, phase: 'recovering', remaining_ms: -1}, {id: 2 ** 53, phase: 'recovering', remaining_ms: 1}]) {
    assert.equal(sanitize(bad), undefined, JSON.stringify(bad));
  }
  assert.match(host, /recovery: error\.code === "cast_recovering" \? sanitizedCastRecovery\(error\.payload\?\.recovery\) : undefined/);
});

test('the public client rebuilds a refused recovery on its real transport path', async () => {
  const vm = await import('node:vm');
  const source = read('remote-transport-client.js').replace('})(globalThis);',
    'globalThis.adapter={state,fetchInternet,handleDataMessage}; })(globalThis);');
  const storage = new Map(), sent = [];
  const sandbox = {fetch: async () => { throw new Error('Unexpected network request'); },
    location: {hash: '#room=fixture', origin: 'https://example.test', href: 'https://example.test/#room=fixture', pathname: '/'},
    localStorage: {getItem: key => storage.get(key) || '', setItem: (key, value) => storage.set(key, value), removeItem: key => storage.delete(key)},
    URLSearchParams, URL, Response, Headers, queueMicrotask, setTimeout: () => 1, clearTimeout: () => {}, clearInterval: () => {},
    navigator: {onLine: true}, addEventListener: () => {}, dispatchEvent: () => {}, Event: class {}, performance,
    document: {addEventListener: () => {}, documentElement: {dataset: {}}}, crypto: globalThis.crypto, TextEncoder, btoa};
  vm.runInNewContext(read('internet-remote-transport.js'), sandbox);
  sandbox.BilikaraInternetTransport.randomBase64Url = () => 'fixture';
  sandbox.BilikaraInternetTransport.send = (channel, message) => { sent.push(message); };
  vm.runInNewContext(source, sandbox);
  const {state, fetchInternet, handleDataMessage} = sandbox.adapter;
  state.authorized = true;
  state.control = {readyState: 'open'};
  // A refusal whose recovery carries more than the four public fields.
  const refuse = async recovery => {
    const responding = fetchInternet('/api/player/control', {method: 'POST',
      body: JSON.stringify({action: 'pause', item_id: 'song', playback_generation: 3})});
    for (let i = 0; i < 20 && !sent.length; i += 1) await new Promise(resolve => setImmediate(resolve));
    const {envelope} = sent.pop();
    assert.equal(envelope.kind, 'playback.pause');
    handleDataMessage({type: 'response', request_id: envelope.id, sequence: envelope.seq, accepted: false, stale: false,
      code: 'cast_recovering', error: 'refused', recovery});
    const response = await responding;
    return JSON.parse(await response.text());
  };
  const forwarded = await refuse({id: 5, phase: 'waiting_network', remaining_ms: 900000.6, retry_available: true,
    data: {current_item: {title: 'private'}}, extra: 'private'});
  assert.equal(forwarded.code, 'cast_recovering');
  assert.deepEqual(forwarded.recovery, {id: 5, phase: 'waiting_network', remaining_ms: 900001, retry_available: true});
  assert.ok(!JSON.stringify(forwarded).includes('private'));
  for (const forged of [{id: '5', phase: 'recovering', remaining_ms: 1}, {id: 5, phase: 'recovering', remaining_ms: '1'},
    {id: 5, phase: 'other', remaining_ms: 1}, 'recovering']) {
    const body = await refuse(forged);
    assert.equal(body.code, 'cast_recovering');
    assert.equal(body.recovery, undefined, JSON.stringify(forged));
  }
});

test('a late success of recovery A leaves recovery B\'s explanation open', async t => {
  const page = await open(t);
  await page.evaluate(recovery => fixture.update(recovery), recovering); // revision 2
  await page.evaluate(() => BilikaraCastRecovery.open(state.data.media_output.recovery));
  await page.locator('#cast-recovery-local').click();
  // A ended and B started before A's response arrives.
  await page.evaluate(recovery => fixture.update(recovery), {...recovering, id: 8, remaining_ms: 20000}); // revision 3
  assert.equal((await ui(page)).open, true);
  // A's (now stale) success snapshot is refused by the revision guard.
  await page.evaluate(() => fixture.resolve({state_revision: 2, media_output: {target: 'local', recovery: null}}));
  await page.waitForFunction(() => !document.getElementById('cast-recovery-local').hasAttribute('aria-busy'));
  assert.equal((await ui(page)).open, true);
  assert.equal(await page.evaluate(() => state.data.media_output.recovery.id), 8);
  assert.equal((await ui(page)).status, dictionary.zh['castRecovery.reconnecting'].replace('{seconds}', '20'));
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
        overflow: [...document.querySelectorAll('#cast-recovery-dialog :is(h2, p, button:not(#cast-recovery-close))')].filter(node => node.scrollWidth > node.clientWidth + 1).map(node => node.id || node.tagName),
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
  const handler = app.indexOf('async function handlePresentationHostControl(', start);
  const end = app.indexOf('\n}\n', handler) + 3;
  assert.ok(start > 0 && handler > start && end > handler);
  await page.addScriptTag({content: app.slice(start, end)});
  assert.equal(await page.evaluate(() => offerCastRecoveryForLocalControl()), false);
  await page.evaluate(recovery => fixture.update(recovery), recovering);
  assert.equal(await page.evaluate(() => offerCastRecoveryForLocalControl()), true);
  assert.equal((await ui(page)).open, true);
  await page.evaluate(() => BilikaraCastRecovery.close());
  // A network-owned output that is busy reconnecting still opens the
  // explanation, and a dropped seek drag repaints the authoritative position.
  await page.evaluate(() => {
    window.fixtureNetwork = true;
    window.renders = [];
    window.networkOutputOwnsPlayback = () => fixtureNetwork;
    window.renderPresentationHostSurface = () => renders.push(state.presentationHostProgressScrubbing);
    state.data.media_output.busy = true;
    state.presentationHostControlBusy = false;
    state.presentationHostProgressScrubbing = true;
  });
  await page.evaluate(() => handlePresentationHostControl('seek', document.body));
  assert.deepEqual(await page.evaluate(() => [document.getElementById('cast-recovery-dialog').open, state.presentationHostProgressScrubbing, renders]), [true, false, [false]]);
  // Without a recovery the busy output still ends a dropped drag.
  await page.evaluate(() => { fixture.update(null); state.data.media_output.busy = true; state.presentationHostProgressScrubbing = true; });
  await page.evaluate(() => handlePresentationHostControl('seek', document.body));
  assert.deepEqual(await page.evaluate(() => [document.getElementById('cast-recovery-dialog').open, state.presentationHostProgressScrubbing, renders]), [false, false, [false, false]]);
  // Wiring: the local toggle, presentation controls and Next all pass through it,
  // and a reconnecting network output keeps its controls reachable.
  assert.match(app, /function toggleMountedLocalPlayback\(\) \{[\s\S]{0,260}offerCastRecoveryForLocalControl\(\)/);
  assert.match(app, /releaseOwnedLocalAdvance\(\);\n    if \(!window\.BilikaraCastRecovery\?\.offer\(error\)\) setAppMessage/);
  assert.match(app, /\|\| \(network && !recovering && \(output\.busy/);
  for (const name of ['async function handlePresentationHostControl(', 'async function requestNextTrack(']) {
    const from = app.indexOf(name);
    assert.ok(app.slice(from, app.indexOf('\n}\n', from)).includes('window.BilikaraCastRecovery?.offer(error)'), name);
  }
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

test('Remote: the modal key dispatcher gives Tab and Escape to the recovery dialog above the playback sheet', async t => {
  const page = await open(t, {client: 'remote', platform: 'remote', width: 360});
  const remote = read('remote.js').replace(/\r\n/g, '\n');
  const slice = (marker) => {
    const from = remote.indexOf(marker);
    assert.ok(from >= 0, marker);
    return remote.slice(from, remote.indexOf('\n}\n', from) + 3);
  };
  const trap = slice('function trapFocusWithin(');
  // The real modal key dispatcher of remote.js and the real castRecovery
  // registration and close report; the playback sheet is a stub div layer.
  const dispatcherFrom = remote.indexOf('function remoteModalStore() {');
  const dispatcherTo = remote.indexOf('}, true);\n', dispatcherFrom) + 10;
  assert.ok(dispatcherFrom >= 0 && dispatcherTo > dispatcherFrom);
  const registrationFrom = remote.indexOf('registerRemoteModal("castRecovery"');
  const registrationTo = remote.indexOf('}});\n', registrationFrom) + 5;
  assert.ok(registrationFrom >= 0 && registrationTo > registrationFrom);
  const closeReport = 'elements.castRecoveryDialog?.addEventListener("close", () => remoteModalClosed("castRecovery"));';
  assert.ok(remote.includes(closeReport));
  assert.ok(remote.includes('dialog.showModal();\n    remoteModalOpened("castRecovery");'), 'the opening is reported after showModal()');
  await page.evaluate(() => {
    const sheet = document.createElement('section');
    sheet.id = 'sheet';
    sheet.innerHTML = '<button id="sheet-collapse">collapse</button><button>seek</button>';
    document.body.prepend(sheet);
    window.sheetClosed = 0;
    window.elements = {castRecoveryDialog: document.getElementById('cast-recovery-dialog')};
    window.closePlaybackMetadataPopover = () => false;
    window.closeRemoteContextualInfo = () => false;
  });
  await page.addScriptTag({content: trap + remote.slice(dispatcherFrom, dispatcherTo)
    + remote.slice(registrationFrom, registrationTo) + closeReport
    + '\nregisterRemoteModal("playback", {rank: 5, isOpen: () => true, root: () => document.getElementById("sheet"),'
    + ' initialFocus: () => document.getElementById("sheet-collapse"), escape: () => { sheetClosed += 1; }});'
    + '\nremoteModalOpened("playback");'});
  await page.evaluate(recovery => fixture.update(recovery), waiting);
  await page.evaluate(() => { BilikaraCastRecovery.open(state.data.media_output.recovery); remoteModalOpened('castRecovery'); });
  assert.equal(await page.evaluate(() => topRemoteModal()?.id), 'castRecovery');
  // Each step lands on the next control and the cycle wraps at both ends.
  const focusables = await page.evaluate(() => [...document.querySelectorAll('#cast-recovery-dialog button')]
    .filter(button => !button.disabled && button.getClientRects().length).map(button => button.id));
  assert.deepEqual(focusables, ['cast-recovery-close', 'cast-recovery-retry', 'cast-recovery-local']);
  const focused = () => page.evaluate(() => document.activeElement?.id);
  await page.evaluate(() => document.getElementById('cast-recovery-close').focus());
  for (const [key, expected] of [['Tab', 'cast-recovery-retry'], ['Tab', 'cast-recovery-local'], ['Tab', 'cast-recovery-close'],
    ['Shift+Tab', 'cast-recovery-local'], ['Shift+Tab', 'cast-recovery-retry'], ['Shift+Tab', 'cast-recovery-close'], ['Shift+Tab', 'cast-recovery-local']]) {
    await page.keyboard.press(key);
    assert.equal(await focused(), expected, key);
  }
  // A pending action keeps the dialog: Escape neither closes it nor the sheet.
  await page.locator('#cast-recovery-retry').click();
  await page.keyboard.press('Escape');
  assert.deepEqual(await page.evaluate(() => [document.getElementById('cast-recovery-dialog').open, sheetClosed]), [true, 0]);
  await page.evaluate(() => fixture.resolve({state_revision: 9, media_output: {target: 'local', recovery: {id: 2, phase: 'recovering', remaining_ms: 9000, retry_available: false}}}));
  await page.waitForFunction(() => !document.getElementById('cast-recovery-retry').hasAttribute('aria-busy'));
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => !BilikaraCastRecovery.isOpen());
  assert.deepEqual(await page.evaluate(() => [document.getElementById('cast-recovery-dialog').open, BilikaraCastRecovery.isOpen(), sheetClosed]), [false, false, 0]);
});
