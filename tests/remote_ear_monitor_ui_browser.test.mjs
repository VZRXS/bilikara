// Remote ear-monitor UI (R2) against a real Rust Host and the shipped Remote page.
// The R1 engine is replaced by a test-only window.BilikaraEarMonitor stub that records mount/ctx/calls and lets each
// test drive onChange(model); /remote-ear-monitor.js is served empty so the stub stays authoritative. The Host at this
// baseline does not yet project capabilities.ear_monitor, so the test injects it into every /api/state response and
// SSE state frame the Remote receives (window.__earCapability), keeping the real snapshot path and revision guard.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {after, before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {root, runNative} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const linux = process.platform === 'linux';
let alpha, mediaHome, files = [], devices = 0;
const hosts = [];
before(async () => {
  if (!linux) return;
  alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
  mediaHome = mkdtempSync(path.join(tmpdir(), 'bilikara-ear-ui-media-'));
  for (const [fixture, name] of [['video-reordered-start.mp4', 'video.mp4'], ['audio.m4a', 'audio.m4a']]) {
    const file = path.join(mediaHome, name);
    const result = await runNative('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', '-stream_loop', '-1', '-i',
      path.join(root, 'tests/fixtures/bbdown', fixture), '-t', '60', '-c', 'copy', '-movflags', '+faststart', file], process.env, 30000);
    assert.equal(result.status, 0, result.stderr);
    files.push(file);
  }
}, {timeout: 600000});
after(async () => {
  for (const host of hosts) await host.close();
  if (mediaHome) rmSync(mediaHome, {recursive: true, force: true});
});

async function host() {
  if (hosts.length) return hosts[0];
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-ear-ui-'));
  const running = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), ...files, '3'], isolatedEnvironment(home), true);
  const close = running.close.bind(running);
  running.close = async () => { await close(); rmSync(home, {recursive: true, force: true}); };
  await running.api('/api/session-users/add', {name: 'Ear singer'});
  hosts.push(running);
  return running;
}

// Test-only engine stub and capability injection, installed before any page script.
function installStub() {
  window.__earCapability = true;
  const ear = window.__ear = {mounts: [], calls: [], ctx: null, mode: 'ok', pending: null, model: null};
  const record = (name, ...args) => ear.calls.push({name, args: args.map(arg => name === 'update'
    ? {revision: arg?.state_revision, ear_monitor: arg?.capabilities?.ear_monitor === true} : arg)});
  const settle = (name, apply) => {
    if (ear.mode === 'fail') return Promise.reject(Object.assign(new Error('stub failure'), {stub: name}));
    const done = () => { apply(); ear.ctx.onChange({...ear.model}); };
    if (ear.mode === 'unlock') {
      done();
      return new Promise(resolve => { ear.pending = resolve; });
    }
    if (ear.mode === 'hold') return new Promise(resolve => { ear.pending = () => { done(); resolve(); }; });
    done();
    return Promise.resolve();
  };
  window.BilikaraEarMonitor = {
    mount(rootNode, ctx) {
      ear.mounts.push({root: rootNode.id, keys: Object.keys(ctx).sort(), deviceId: ctx.deviceId, transportMode: ctx.transportMode});
      ear.ctx = ctx;
      ear.model = {enabled: false, leadMs: 200, selectedTrackId: '', tracks: [], status: 'off', keyShift: 0};
      return {
        update: snapshot => record('update', snapshot),
        setConnected: connected => record('setConnected', connected),
        setEnabled: enabled => { record('setEnabled', enabled); return settle('setEnabled', () => { ear.model.enabled = enabled; ear.model.status = enabled ? 'aligning' : 'off'; }); },
        setLeadMs: ms => { record('setLeadMs', ms); return settle('setLeadMs', () => { ear.model.leadMs = ms; }); },
        selectTrack: id => { record('selectTrack', id); return settle('selectTrack', () => { ear.model.selectedTrackId = id; }); },
        resume: () => { record('resume'); return settle('resume', () => { ear.model.status = 'aligned'; }); },
        heartbeat: () => record('heartbeat'), destroy: () => record('destroy'), getState: () => ({...ear.model}),
      };
    },
  };
  // Inject the capability into the real snapshots (fetch /api/state and SSE "state" frames).
  const inject = text => {
    try { const value = JSON.parse(text), data = value?.data && value.ok !== undefined ? value.data : value;
      if (data && typeof data === 'object' && 'state_revision' in data) data.capabilities = {...(data.capabilities || {}), ear_monitor: window.__earCapability === true};
      return JSON.stringify(value); } catch { return text; }
  };
  const nativeFetch = window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const response = await nativeFetch(input, init), url = typeof input === 'string' ? input : input?.url || '';
    if (!/\/api\/state(?:\?|$)/.test(new URL(url, location.href).pathname + new URL(url, location.href).search)) return response;
    return new Response(inject(await response.text()), {status: response.status, statusText: response.statusText, headers: response.headers});
  };
  const add = EventSource.prototype.addEventListener;
  EventSource.prototype.addEventListener = function (type, listener, options) {
    if (type !== 'state' || typeof listener !== 'function') return add.call(this, type, listener, options);
    return add.call(this, type, function (event) { listener.call(this, new MessageEvent('state', {data: inject(event.data), lastEventId: event.lastEventId})); }, options);
  };
}

async function openRemote(t, browser, {viewport = [393, 844], hash = '', language = 'zh', capability = true} = {}) {
  const running = await host();
  const context = await browser.newContext({viewport: {width: viewport[0], height: viewport[1]}, hasTouch: true, isMobile: true, locale: 'zh-CN'});
  t.after(() => context.close());
  await context.addCookies([...running.cookies].map(([name, value]) => ({name, value, url: running.base})));
  await context.addInitScript(language => { localStorage.setItem('bilikara.ui.language', language); }, language);
  await context.addInitScript(installStub);
  await context.addInitScript(capability => { window.__earCapability = capability; }, capability);
  await context.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin !== running.base) return route.abort();
    if (url.pathname === '/remote-ear-monitor.js') return route.fulfill({body: '/* R1 engine replaced by the test stub */', contentType: 'text/javascript'});
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(running.base + '/remote' + hash);
  await page.waitForFunction(() => typeof state !== 'undefined');
  if (!hash) {
    await page.waitForFunction(() => state.data?.current_item);
    if (!await page.evaluate(async () => { await fetchRemoteIdentity(); return Boolean(state.remoteIdentity?.registered); })) {
      await page.locator('#remote-identity-input').fill(`Ear ${++devices}`);
      await page.locator('#remote-identity-submit').click();
      await page.waitForFunction(() => state.remoteIdentity?.registered);
    }
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    await page.waitForFunction(() => state.remoteConnectionPhase === 'connected');
  }
  return {page, errors, running};
}

const panel = '#remote-ear-monitor';
async function openSheet(page) {
  await page.evaluate(() => { if (!openPlaybackSheet({animate: false})) throw Error('playback sheet unavailable'); });
  await page.locator('.playback-sheet-body:not([inert])').waitFor({state: 'visible'});
  await page.locator(panel).scrollIntoViewIfNeeded();
}
const drive = (page, patch) => page.evaluate(patch => { Object.assign(__ear.model, patch); __ear.ctx.onChange({...__ear.model}); }, patch);
const calls = (page, name) => page.evaluate(name => __ear.calls.filter(call => call.name === name).map(call => call.args), name);
const text = (page, selector) => page.locator(selector).evaluate(node => node.textContent);
const tr = (page, key, values) => page.evaluate(([key, values]) => t(key, values), [key, values]);
const engines = [chromium, webkit];

// ---------- enabled-only details at the end of the settings card ----------
for (const engine of engines) {
  test(`${engine.name()} ear details show only when enabled, follow ordinary settings and retain values [D2]`, {skip: !linux, timeout: 180000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    for (const language of ['zh', 'en', 'ja']) {
      const {page, errors} = await openRemote(t, browser, {viewport: [360, 740], language});
      await page.waitForFunction(() => __ear.mounts.length === 1);
      await openSheet(page);
      const toggle = page.locator('#ear-monitor-toggle');
      const details = ['.ear-monitor-delay', '.ear-monitor-track-field', '.ear-monitor-status', '#ear-monitor-resume'];
      for (const selector of details) assert.equal(await page.locator(selector).first().isVisible(), false, `${language}: off hides ${selector}`);
      assert.equal(await toggle.isVisible(), true);
      // A rejected enable still reports its error beside the visible toggle.
      await page.evaluate(() => { __ear.mode = 'fail'; });
      await toggle.click();
      await page.locator('#ear-monitor-error').waitFor({state: 'visible'});
      assert.equal(await page.locator('#ear-monitor-settings').isVisible(), false);
      await page.evaluate(() => { __ear.mode = 'ok'; });
      await toggle.click();
      await page.locator('#ear-monitor-settings').waitFor({state: 'visible'});
      await drive(page, {tracks: [{id: 'inst', label: 'Instrumental'}], selectedTrackId: 'inst'});
      const lead = page.locator('#ear-monitor-lead');
      await lead.fill('470'); await lead.dispatchEvent('change');
      await page.waitForFunction(() => !remoteEarMonitorBusy);
      await page.evaluate(() => { window.__leadNode = document.getElementById('ear-monitor-lead'); });
      for (const viewport of [{width: 360, height: 740}, {width: 812, height: 375}]) {
        await page.setViewportSize(viewport);
        const layout = await page.locator(panel).evaluate(root => {
          const before = document.getElementById('remote-key-shift-panel').getBoundingClientRect();
          const box = root.getBoundingClientRect(), card = root.parentElement;
          return {last: card.lastElementChild === root, after: box.top >= before.bottom,
            heights: ['ear-monitor-toggle', 'ear-monitor-lead', 'ear-monitor-track'].map(id => document.getElementById(id).getBoundingClientRect().height),
            overflow: document.documentElement.scrollWidth - innerWidth};
        });
        assert.equal(layout.last, true, `${language}: DOM/tab order ends with ear monitor`);
        assert.equal(layout.after, true, `${language}: rendered below ordinary controls`);
        assert.ok(layout.heights.every(height => height >= 43.5), JSON.stringify(layout));
        assert.ok(layout.overflow <= 1, JSON.stringify(layout));
      }
      await toggle.click();
      await page.locator('#ear-monitor-settings').waitFor({state: 'hidden'});
      assert.equal(await toggle.isVisible(), true);
      // Closed, its one row ends the card with as much room below the text as above it.
      const [above, below] = await page.locator(panel).evaluate(root => {
        const text = document.getElementById('ear-monitor-title').getBoundingClientRect(), card = root.parentElement.getBoundingClientRect();
        return [text.top - root.getBoundingClientRect().top, card.bottom - text.bottom];
      });
      assert.ok(Math.abs(above - below) <= 2, `${language}: ${above}px above, ${below}px below`);
      assert.equal(await lead.inputValue(), '470');
      await toggle.click();
      await page.locator('#ear-monitor-settings').waitFor({state: 'visible'});
      assert.equal(await lead.inputValue(), '470');
      assert.equal(await page.locator('#ear-monitor-track').inputValue(), 'inst');
      assert.equal(await lead.evaluate(node => node === window.__leadNode), true);
      assert.equal(await page.evaluate(() => __ear.mounts.length), 1);
      assert.deepEqual(errors, []);
    }
  });
}

// ---------- entry gating ----------
for (const engine of engines) {
  test(`${engine.name()} ear monitor mounts only for a LAN Remote with capabilities.ear_monitor [R2]`, {skip: !linux, timeout: 180000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    // LAN Remote with the capability: one mount with the R1 contract, visible panel, connection and snapshots forwarded.
    const {page, errors} = await openRemote(t, browser);
    await page.waitForFunction(() => __ear.mounts.length === 1);
    const mount = (await page.evaluate(() => __ear.mounts))[0];
    assert.deepEqual(mount.keys, ['deviceId', 'getEventSource', 'getSnapshot', 't', 'transportMode', 'onChange'].sort());
    assert.equal(mount.root, 'remote-ear-monitor'); assert.equal(mount.transportMode, 'local');
    // deviceId is the origin-local preference identity (511dcbc), not the per-page clientId: it is the id recorded under
    // bilikara.remote.ear-monitor-device.v1 and is shared by a new page load of the same origin while clientId changes.
    const identity = target => target.evaluate(() => ({clientId: state.clientId,
      stored: JSON.parse(localStorage.getItem('bilikara.remote.ear-monitor-device.v1') || 'null')?.id}));
    const first = await identity(page);
    assert.ok(typeof mount.deviceId === 'string' && mount.deviceId.length > 0, 'a device identity is passed to the engine');
    assert.equal(mount.deviceId, first.stored, 'deviceId is the stored ear-monitor device identity');
    assert.notEqual(mount.deviceId, first.clientId, 'deviceId is not the per-page client ID');
    const again = await page.context().newPage();
    await again.goto(page.url());
    await again.waitForFunction(() => typeof __ear !== 'undefined' && __ear.mounts.length === 1);
    const remounted = (await again.evaluate(() => __ear.mounts))[0], second = await identity(again);
    assert.equal(remounted.deviceId, mount.deviceId, 'a new page load mounts with the same device identity');
    assert.equal(second.stored, mount.deviceId);
    assert.notEqual(second.clientId, first.clientId, 'contrast: the page client ID changes per page load');
    await again.close();
    assert.equal(await page.evaluate(() => __ear.ctx.getEventSource() === state.eventSource && __ear.ctx.getSnapshot() === state.data), true);
    assert.deepEqual((await calls(page, 'setConnected')).at(-1), [true], 'the current connection phase reaches the engine');
    assert.ok((await calls(page, 'update')).some(([snapshot]) => snapshot.ear_monitor), 'snapshots reach the engine');
    await openSheet(page);
    assert.equal(await page.locator(panel).isVisible(), true);
    // Capability removed: the panel hides and the mounted engine still receives the snapshot so it can stop audio.
    await page.evaluate(async () => { window.__earCapability = false; await fetchState({force: true}); });
    await page.waitForFunction(() => document.getElementById('remote-ear-monitor').hidden);
    assert.equal((await calls(page, 'update')).at(-1)[0].ear_monitor, false);
    assert.equal(await page.evaluate(() => __ear.mounts.length), 1, 'no remount');
    assert.deepEqual(errors, []);
    // No capability from the start: nothing mounts and nothing shows.
    const none = await openRemote(t, browser, {capability: false});
    await none.page.waitForTimeout(500);
    assert.equal(await none.page.evaluate(() => __ear.mounts.length), 0, 'no capability: no mount');
    assert.equal(await none.page.evaluate(() => document.getElementById('remote-ear-monitor').hidden), true, 'no capability: hidden');
    // Public Remote (remote-transport-client internet mode): a snapshot claiming the capability still neither mounts nor shows.
    const pub = await openRemote(t, browser, {hash: '#room=fixture-room&join=fixture-join'});
    assert.equal(await pub.page.evaluate(() => window.BilikaraRemoteTransport?.mode), 'internet');
    const local = await page.evaluate(() => structuredClone(state.data));
    await pub.page.evaluate(snapshot => {
      snapshot.capabilities = {...(snapshot.capabilities || {}), ear_monitor: true};
      applyStateSnapshot(snapshot); render();
    }, local);
    assert.equal(await pub.page.evaluate(() => __ear.mounts.length), 0, 'public Remote: no mount');
    assert.equal(await pub.page.evaluate(() => document.getElementById('remote-ear-monitor').hidden), true, 'public Remote: hidden');
  });
}

// ---------- geometry, languages and hover ----------
for (const engine of engines) {
  test(`${engine.name()} ear monitor controls keep 44px targets, fit 360px in three languages and have no hover styling [R2]`, {skip: !linux, timeout: 180000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    for (const language of ['zh', 'en', 'ja']) {
      const {page, errors} = await openRemote(t, browser, {viewport: [360, 740], language});
      await page.waitForFunction(() => __ear.mounts.length === 1);
      await openSheet(page);
      await drive(page, {enabled: true, status: 'resume_required', keyShift: 3,
        tracks: [{id: 'a', label: 'Original vocal track with a long translated label', delivery: 'original_fallback'}, {id: 'b', label: 'Instrumental'}], selectedTrackId: 'a'});
      const g = await page.locator(panel).evaluate(root => {
        const box = root.getBoundingClientRect();
        const controls = [...root.querySelectorAll('#ear-monitor-toggle,#ear-monitor-resume,[data-ear-lead-step],#ear-monitor-track,.ear-monitor-lead-wrap')]
          .filter(n => n.getClientRects().length).map(n => { const r = n.getBoundingClientRect(); return {id: n.id || n.className || n.dataset.earLeadStep, h: r.height, l: r.left, r: r.right}; });
        // A native <select> clips its own option text; WebKit still counts that text in its parent's scroll width,
        // so wrappers of a select are judged by their visible box below, not by scrollWidth.
        const texts = [...root.querySelectorAll('p,label,button')].filter(n => n.getClientRects().length && !n.querySelector('select'))
          .map(n => ({id: n.id, over: n.scrollWidth - n.clientWidth}));
        const beyond = [...root.querySelectorAll('*')].filter(n => n.getClientRects().length && getComputedStyle(n).visibility !== 'hidden')
          .map(n => { const r = n.getBoundingClientRect(); return {tag: n.tagName, id: n.id, left: r.left - box.left, right: r.right - box.right}; })
          .filter(o => o.left < -0.5 || o.right > 0.5);
        return {beyond, overflow: root.scrollWidth - root.clientWidth, docOverflow: document.documentElement.scrollWidth - innerWidth, controls, texts, box: [box.left, box.right]};
      });
      const label = `${engine.name()} ${language}: ` + JSON.stringify(g);
      assert.ok(g.controls.length >= 7, label);
      for (const c of g.controls) {
        assert.ok(c.h >= 44 - 0.5, `44px control: ${label}`);
        assert.ok(c.l >= g.box[0] - 0.5 && c.r <= g.box[1] + 0.5, `control inside the panel: ${label}`);
      }
      assert.deepEqual(g.beyond, [], `no visible box extends outside the panel at 360px: ${label}`);
      assert.ok(g.docOverflow <= 1, `no horizontal page overflow at 360px: ${label}`);
      assert.ok(g.texts.every(n => n.over <= 1), `no clipped text: ${label}`);
      // The value stands beside its unit exactly as in the key field above it.
      const unitGap = selector => page.locator(selector).evaluate(n => { const s = getComputedStyle(n); return n.nextElementSibling.getBoundingClientRect().left - n.getBoundingClientRect().right + parseFloat(s.paddingRight) + parseFloat(s.borderRightWidth); });
      assert.equal(await unitGap('#ear-monitor-lead'), await unitGap('#remote-key-shift-input'), `${engine.name()} ${language}: value to unit`);
      assert.equal(await text(page, '#ear-monitor-key-shift'), await tr(page, 'earMonitor.keyShift', {key: '+3'}));
      // No hover-only styling on Remote: moving a mouse over each control changes no visual property.
      const look = selector => page.locator(selector).evaluate(n => { const s = getComputedStyle(n); return [s.backgroundColor, s.color, s.borderColor, s.boxShadow, s.transform, s.outlineStyle, s.opacity].join('|'); });
      for (const selector of ['#ear-monitor-toggle', '#ear-monitor-resume', '[data-ear-lead-step="10"]', '#ear-monitor-track']) {
        await page.mouse.move(0, 0);
        const plain = await look(selector);
        const b = await page.locator(selector).boundingBox();
        await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
        await page.waitForTimeout(250);
        assert.equal(await look(selector), plain, `${selector} has no hover styling (${language})`);
      }
      assert.deepEqual(errors, []);
      await page.close();
    }
  });
}

// ---------- busy guard and failure recovery ----------
for (const engine of engines) {
  test(`${engine.name()} ear monitor actions are busy-guarded and recover after a failure [R2]`, {skip: !linux, timeout: 120000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const {page, errors} = await openRemote(t, browser);
    await page.waitForFunction(() => __ear.mounts.length === 1);
    await openSheet(page);
    await drive(page, {tracks: [{id: 'a', label: 'Original'}], selectedTrackId: 'a'});
    const toggle = page.locator('#ear-monitor-toggle');
    const named = page.getByRole('switch',{name:await tr(page,'earMonitor.title'),exact:true});
    assert.equal(await toggle.and(named).count(),1);
    await page.locator('#ear-monitor-title').click();
    const help = page.locator('[aria-describedby="ear-monitor-info"]');
    await help.click();
    assert.equal(await help.getAttribute('aria-expanded'), 'true');
    await help.click();
    assert.deepEqual(await calls(page,'setEnabled'),[]);
    assert.equal(await toggle.isChecked(), false);
    // While enable is pending, keep the name stable and reject duplicate activation.
    await page.evaluate(() => { __ear.mode = 'hold'; });
    await toggle.click();
    assert.equal(await toggle.getAttribute('aria-busy'), 'true');
    assert.equal(await toggle.isDisabled(), true);
    assert.equal(await named.isChecked(), false);
    for (const selector of ['[data-ear-lead-step="10"]', '#ear-monitor-lead', '#ear-monitor-track']) assert.equal(await page.locator(selector).isDisabled(), true, `${selector} disabled while busy`);
    await toggle.dispatchEvent('click'); await toggle.dispatchEvent('click');
    assert.deepEqual(await calls(page, 'setEnabled'), [[true]], 'one setEnabled while pending');
    await page.evaluate(() => __ear.pending());
    await page.waitForFunction(() => !document.getElementById('ear-monitor-toggle').hasAttribute('aria-busy'));
    assert.equal(await toggle.isEnabled(), true);
    assert.equal(await named.isChecked(), true);
    // Failure: visible error, controls restored; the next successful action clears the error.
    await page.evaluate(() => { __ear.mode = 'fail'; });
    await toggle.press('Space');
    await page.locator('#ear-monitor-error').waitFor({state: 'visible'});
    assert.equal(await named.isChecked(),true,'failed disable reconciles with the engine');
    assert.equal(await text(page, '#ear-monitor-error'), await tr(page, 'earMonitor.actionFailed'));
    await page.locator('[data-ear-lead-step="10"]').click();
    assert.equal(await page.locator('#ear-monitor-lead').inputValue(), '200');
    assert.equal(await page.locator('[data-ear-lead-step="10"]').isEnabled(), true);
    assert.equal(await page.locator('[data-ear-lead-step="10"]').getAttribute('aria-busy'), null);
    assert.equal(await toggle.isEnabled(), true);
    await page.evaluate(() => { __ear.mode = 'ok'; });
    await page.locator('[data-ear-lead-step="10"]').click();
    await page.locator('#ear-monitor-error').waitFor({state: 'hidden'});
    assert.equal(await page.locator('#ear-monitor-lead').inputValue(), '210');
    await toggle.click();
    await page.evaluate(() => { __ear.mode = 'unlock'; });
    await toggle.click();
    assert.equal(await toggle.getAttribute('aria-busy'), 'true');
    assert.equal(await named.isChecked(), true);
    assert.equal(await named.isEnabled(), true, 'Off interrupts pending audio unlock');
    await page.evaluate(() => { __ear.mode = 'ok'; });
    await toggle.press('Space');
    await page.evaluate(() => __ear.pending());
    assert.equal(await named.isChecked(), false);
    assert.equal(await toggle.getAttribute('aria-busy'), null);
    assert.equal(await page.locator('#ear-monitor-lead').inputValue(), '210');
    assert.deepEqual((await calls(page,'setEnabled')).slice(-2), [[true],[false]]);
    assert.deepEqual(errors, []);
  });
}

// ---------- status line, fallback and key-shift notices ----------
const statuses = {off: 'earMonitor.off', aligned: 'earMonitor.aligned', aligning: 'earMonitor.aligning', resume_required: 'earMonitor.resumeRequired',
  preparing: 'earMonitor.preparing', no_tracks: 'earMonitor.noTracks', output_unavailable: 'earMonitor.outputUnavailable',
  disconnected: 'earMonitor.disconnected', unavailable: 'earMonitor.unavailable'};
for (const engine of engines) {
  test(`${engine.name()} ear monitor status line, resume, fallback and key-shift notices follow the engine model [R2]`, {skip: !linux, timeout: 120000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const {page, errors} = await openRemote(t, browser);
    await page.waitForFunction(() => __ear.mounts.length === 1);
    await openSheet(page);
    for (const language of ['zh', 'en', 'ja']) {
      await page.evaluate(language => setLanguage(language), language);
      for (const [status, key] of Object.entries(statuses)) {
        await drive(page, {status, enabled: status !== 'off'});
        assert.equal(await text(page, '#ear-monitor-status'), await tr(page, key), `${language} ${status}`);
        assert.equal(await page.locator('#ear-monitor-resume').isVisible(), status === 'resume_required', `resume action only for resume_required (${status})`);
      }
      for (const [enabled, backgroundBlocked, shown] of [[true, true, true], [false, true, false], [true, false, false]]) {
        await drive(page, {enabled, backgroundBlocked});
        const notice = page.locator('#ear-monitor-background-blocked');
        assert.equal(await notice.isVisible(), shown, `${language} background playback notice`);
        if (shown) {
          assert.equal(await notice.textContent(), await tr(page, 'earMonitor.backgroundBlocked'));
          assert.ok(await notice.evaluate(node => node.getBoundingClientRect().height > 0), 'notice occupies rendered space');
        }
      }
    }
    await drive(page, {status: 'mystery'});
    assert.equal(await text(page, '#ear-monitor-status'), await tr(page, 'earMonitor.unavailable'), 'unknown status falls back to unavailable');
    // Resume is an explicit action in the click stack.
    await drive(page, {status: 'resume_required'});
    await page.locator('#ear-monitor-resume').click();
    await page.waitForFunction(() => document.getElementById('ear-monitor-resume').hidden);
    assert.equal((await calls(page, 'resume')).length, 1);
    assert.equal(await text(page, '#ear-monitor-status'), await tr(page, 'earMonitor.aligned'));
    // Fallback notice only for an enabled monitor whose selected track is original_fallback.
    const tracks = [{id: 'a', label: 'Original', delivery: 'original_fallback'}, {id: 'b', label: 'Instrumental', delivery: 'transcoded'}];
    for (const [patch, shown] of [[{enabled: true, tracks, selectedTrackId: 'a'}, true], [{enabled: false, tracks, selectedTrackId: 'a'}, false], [{enabled: true, tracks, selectedTrackId: 'b'}, false]]) {
      await drive(page, patch);
      assert.equal(await page.locator('#ear-monitor-fallback').isVisible(), shown, JSON.stringify(patch));
      if (shown) assert.equal(await text(page, '#ear-monitor-fallback'), await tr(page, 'earMonitor.fallback'));
    }
    // Missing-track fallback is separate from the original-file delivery notice.
    for (const language of ['zh', 'en', 'ja']) {
      await page.evaluate(language => setLanguage(language), language);
      for (const [patch, shown] of [
        [{enabled: true, selectionFallback: true, tracks, selectedTrackId: 'b'}, true],
        [{enabled: false}, false], [{enabled: true, selectionFallback: false}, false],
      ]) {
        await drive(page, patch);
        assert.equal(await page.locator('#ear-monitor-selection-fallback').isVisible(), shown, `${language} ${JSON.stringify(patch)}`);
        if (shown) assert.equal(await text(page, '#ear-monitor-selection-fallback'), await tr(page, 'earMonitor.selectionFallback', {track: 'Instrumental'}));
      }
    }
    // Key-shift notice only while enabled and shifted.
    for (const [patch, shown, key] of [[{enabled: true, keyShift: 2}, true, '+2'], [{enabled: true, keyShift: -3}, true, '-3'], [{enabled: true, keyShift: 0}, false], [{enabled: false, keyShift: 2}, false]]) {
      await drive(page, patch);
      assert.equal(await page.locator('#ear-monitor-key-shift').isVisible(), shown, JSON.stringify(patch));
      if (shown) assert.equal(await text(page, '#ear-monitor-key-shift'), await tr(page, 'earMonitor.keyShift', {key}));
    }
    assert.deepEqual(errors, []);
  });
}

// ---------- delay steps, value and range ----------
for (const engine of engines) {
  test(`${engine.name()} ear monitor delay steps by 10/50 ms, accepts typed values and stays within -5000..5000 [R2]`, {skip: !linux, timeout: 120000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const {page, errors} = await openRemote(t, browser);
    await page.waitForFunction(() => __ear.mounts.length === 1);
    await openSheet(page);
    const lead = page.locator('#ear-monitor-lead');
    await page.locator('#ear-monitor-toggle').click();
    assert.equal(await lead.inputValue(), '200');
    for (const [step, expected] of [['10', 210], ['50', 260], ['-10', 250], ['-50', 200]]) {
      await page.locator(`[data-ear-lead-step="${step}"]`).click();
      assert.deepEqual((await calls(page, 'setLeadMs')).at(-1), [expected], `step ${step}`);
      assert.equal(await lead.inputValue(), String(expected));
    }
    for (const [delta, key] of [['10', 'earMonitor.earlier'], ['50', 'earMonitor.earlier'], ['-10', 'earMonitor.later'], ['-50', 'earMonitor.later']]) {
      assert.equal(await page.locator(`[data-ear-lead-step="${delta}"]`).getAttribute('aria-label'), await tr(page, key, {ms: Math.abs(Number(delta))}));
    }
    // Typed values are rounded and clamped; an empty value restores the current lead without a call.
    for (const [typed, expected] of [['1234', 1234], ['99999', 5000], ['-99999', -5000], ['33.4', 33]]) {
      await lead.fill(typed); await lead.dispatchEvent('change');
      assert.deepEqual((await calls(page, 'setLeadMs')).at(-1), [expected], `typed ${typed}`);
    }
    const count = (await calls(page, 'setLeadMs')).length;
    await lead.fill(''); await lead.dispatchEvent('change');
    assert.equal((await calls(page, 'setLeadMs')).length, count, 'empty input sends nothing');
    assert.equal(await lead.inputValue(), '33');
    assert.deepEqual([await lead.getAttribute('min'), await lead.getAttribute('max'), await lead.getAttribute('step')], ['-5000', '5000', '10']);
    // Steps that would leave the range are disabled.
    const enabled = () => page.evaluate(() => Object.fromEntries([...document.querySelectorAll('[data-ear-lead-step]')].map(b => [b.dataset.earLeadStep, !b.disabled])));
    await drive(page, {leadMs: 4990});
    assert.deepEqual(await enabled(), {'-50': true, '-10': true, '10': true, '50': false});
    await drive(page, {leadMs: 5000});
    assert.deepEqual(await enabled(), {'-50': true, '-10': true, '10': false, '50': false});
    await drive(page, {leadMs: -5000});
    assert.deepEqual(await enabled(), {'-50': false, '-10': false, '10': true, '50': true});
    assert.deepEqual(errors, []);
  });
}

// ---------- heading-adjacent headphone delay help ----------
for (const engine of engines) {
  test(`${engine.name()} headphone delay info opens by click and keyboard in all three languages [D2]`, {skip: !linux, timeout: 120000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const {page, errors} = await openRemote(t, browser, {viewport: [360, 740]});
    await page.waitForFunction(() => __ear.mounts.length === 1);
    await openSheet(page); await drive(page, {enabled: true});
    const info = page.locator('#ear-monitor-delay-info-button'), bubble = page.locator('#ear-monitor-delay-info');
    const expected = {
      zh: "有线耳机：约 200 ms\n蓝牙耳机：约 400 ms\n可从以上数值开始微调。",
      en: "Wired: about 200 ms\nBluetooth: about 400 ms\nUse these values as a starting point.",
      ja: "有線：約 200 ms\nBluetooth：約 400 ms\n上記の値を目安に微調整してください。",
    };
    for (const [language, value] of Object.entries(expected)) {
      await page.evaluate(language => setLanguage(language), language);
      await page.locator('#ear-monitor-lead').focus(); await info.scrollIntoViewIfNeeded();
      assert.equal(await info.isEnabled(), true);
      assert.equal(await info.getAttribute('aria-label'), await tr(page, 'common.moreInfo'));
      assert.equal(await info.getAttribute('aria-describedby'), 'ear-monitor-delay-info');
      await info.hover(); assert.equal(await bubble.isVisible(), false, 'Remote has no hover-only help');
      await info.click(); await bubble.waitFor({state: 'visible'});
      assert.equal(await info.getAttribute('aria-expanded'), 'true');
      assert.equal(await bubble.innerText(), value, language);
      await bubble.evaluate(node => Promise.all(node.getAnimations().map(animation => animation.finished.catch(() => {}))));
      const geometry = await info.evaluate(button => {
        const box = button.getBoundingClientRect(), label = button.closest('.remote-setting-header').querySelector('label').getBoundingClientRect();
        const tooltip = document.getElementById(button.getAttribute('aria-describedby')), tip = tooltip.getBoundingClientRect();
        const style = getComputedStyle(tooltip);
        return {width: box.width, height: box.height, centers: (box.top + box.bottom - label.top - label.bottom) / 2,
          left: tip.left, right: tip.right, tipWidth: tip.width, viewport: innerWidth,
          font: parseFloat(style.fontSize), radius: parseFloat(style.borderRadius)};
      });
      assert.ok(geometry.width >= 43.5 && geometry.height >= 43.5, JSON.stringify(geometry));
      assert.ok(Math.abs(geometry.centers) <= 2, 'the info button shares the compensation heading axis');
      assert.ok(geometry.tipWidth <= 320.5 && geometry.left >= 7.5 && geometry.right <= geometry.viewport - 7.5, JSON.stringify(geometry));
      assert.equal(geometry.font, 14); assert.equal(geometry.radius, 12);
      await info.press('Escape'); await bubble.waitFor({state: 'hidden'});
      assert.equal(await info.getAttribute('aria-expanded'), 'false');
      await page.locator('#ear-monitor-lead').focus(); await info.focus();
      assert.equal(await info.evaluate(node => node === document.activeElement && node.tabIndex >= 0), true, 'keyboard focus reaches the button');
      await bubble.waitFor({state: 'visible'});
      await info.press('Enter'); assert.equal(await bubble.innerText(), value);
      assert.equal(await info.getAttribute('aria-expanded'), 'true');
      await info.press('Escape'); await bubble.waitFor({state: 'hidden'});
    }
    assert.equal(await page.locator('#ear-monitor-lead').inputValue(), '200', 'help never changes the default compensation');
    assert.deepEqual(await calls(page, 'setLeadMs'), [], 'help has no calibration side effect');
    assert.deepEqual(errors, []);
  });
}

// ---------- track selection ----------
for (const engine of engines) {
  test(`${engine.name()} ear monitor track selection lists engine tracks and reports the choice [R2]`, {skip: !linux, timeout: 120000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const {page, errors} = await openRemote(t, browser);
    await page.waitForFunction(() => __ear.mounts.length === 1);
    await openSheet(page);
    const select = page.locator('#ear-monitor-track');
    assert.equal(await select.isDisabled(), true, 'no tracks: disabled');
    assert.deepEqual(await select.evaluate(n => [...n.options].map(o => [o.value, o.textContent])), [['', await tr(page, 'earMonitor.noTracks')]]);
    await drive(page, {enabled: true, tracks: [{id: 'orig', label: '原唱'}, {id: 'inst', label: '伴奏'}], selectedTrackId: 'orig'});
    assert.deepEqual(await select.evaluate(n => [...n.options].map(o => [o.value, o.textContent])), [['orig', '原唱'], ['inst', '伴奏']]);
    assert.equal(await select.inputValue(), 'orig');
    await select.selectOption('inst');
    assert.deepEqual((await calls(page, 'selectTrack')).at(-1), ['inst']);
    assert.equal(await select.inputValue(), 'inst');
    const node = await select.evaluate(n => { window.__trackNode = n.options[0]; return true; });
    await drive(page, {status: 'aligned'});
    assert.equal(await select.evaluate(n => n.options[0] === window.__trackNode), true, 'unchanged tracks keep their option nodes');
    assert.ok(node);
    await drive(page, {tracks: [], selectedTrackId: ''});
    assert.equal(await select.isDisabled(), true);
    assert.deepEqual(errors, []);
  });
}

// ---------- connection forwarding ----------
for (const engine of engines) {
  test(`${engine.name()} ear monitor follows the connection phase and gets a fresh update after reconnecting [R2]`, {skip: !linux, timeout: 120000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    const {page, errors} = await openRemote(t, browser);
    await page.waitForFunction(() => __ear.mounts.length === 1);
    await page.evaluate(() => { __ear.calls.length = 0; });
    await page.evaluate(() => setRemoteConnectionPhase('reconnecting'));
    assert.deepEqual((await page.evaluate(() => __ear.calls.filter(c => c.name === 'setConnected').map(c => c.args[0]))), [false]);
    await page.evaluate(() => setRemoteConnectionPhase('offline'));
    await page.evaluate(() => setRemoteConnectionPhase('connected'));
    // Real SSE snapshots may interleave update() calls; check the connection sequence and the update right after reconnecting.
    const sequence = await page.evaluate(() => __ear.calls.map(c => c.name === 'setConnected' ? `setConnected:${c.args[0]}` : c.name));
    assert.deepEqual(sequence.filter(name => name.startsWith('setConnected')), ['setConnected:false', 'setConnected:false', 'setConnected:true'], JSON.stringify(sequence));
    assert.equal(sequence[sequence.indexOf('setConnected:true') + 1], 'update', 'reconnecting hands the engine the current snapshot again: ' + JSON.stringify(sequence));
    assert.equal(await page.evaluate(() => __ear.ctx.getEventSource() === state.eventSource), true);
    assert.deepEqual(errors, []);
  });
}
