// The early song change of one receiver, as the Host's device options show it,
// and the wait it makes between two songs, on the Host and on the Remote. The
// receiver's fields, the countdown and refused commands come from Rust; its own
// tests cover them. Here they are set the way a snapshot brings them.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {dictionary, idle, openManage} from './cast_browser_support.mjs';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const ENGINES = [chromium, webkit], LANGUAGES = ['zh', 'en', 'ja'];
const evidence = process.env.BILIKARA_EARLY_SWITCH_EVIDENCE;
if (evidence) mkdirSync(evidence, {recursive: true});
const words = (language, key, values = {}) => Object.entries(values)
  .reduce((text, [name, value]) => text.replaceAll(`{${name}}`, value), dictionary[language][key]);

const ROW = '[data-cast-device="one"]', TOGGLE = `${ROW} [data-cast-early]`, SWITCH = `${ROW} .cast-early .cache-preview-switch`;
const OFF = {early_switch_enabled: false, early_switch_applicable: true, early_switch_reason: null, early_switch_last: null, early_switch_fallbacks: 0};
const device = (page, patch) => page.evaluate(patch => fixture.update({cast: {devices: {one: patch}}}), {...OFF, ...patch});
// Shown is what takes room in the open options, not an attribute.
const option = page => page.evaluate(row => {
  const box = document.querySelector(row + ' .cast-early'), toggle = box.querySelector('input'), note = box.querySelector('.cast-early-note');
  const shown = node => node.getBoundingClientRect().height > 0;
  if (!shown(document.querySelector(row + ' .cast-device-options'))) throw Error('the options are closed');
  return {shown: shown(box), on: toggle.checked, disabled: toggle.disabled, busy: toggle.getAttribute('aria-busy'), note: shown(note) ? note.textContent : null};
}, ROW);
const sent = page => page.evaluate(() => fixture.calls.filter(call => call.path === '/api/cast/command').map(call => call.payload));
const reply = (page, patch) => page.evaluate(patch => {
  const value = structuredClone(state.data);
  value.revision++; value.state_revision++; value.cast_connection.revision = value.state_revision;
  value.cast.devices = {one: patch};
  fixture.resolve(value, '/api/cast/command');
}, {...OFF, ...patch});

for (const engine of ENGINES) {
  const name = engine.name();

  test(`${name}: the switch sends one write and shows what Rust answers`, async t => {
    const page = await openManage(t, {engine});
    // A Host without the option has no row for it.
    assert.equal((await option(page)).shown, false);
    await device(page, {});
    assert.deepEqual(await option(page), {shown: true, on: false, disabled: false, busy: null, note: null});

    await page.locator(SWITCH).click();
    assert.deepEqual(await option(page), {shown: true, on: true, disabled: true, busy: 'true', note: null});
    await page.locator(SWITCH).click({force: true});
    assert.deepEqual(await sent(page), [{command: 'cast.set_device_early_switch', device_key: 'one', enabled: true, revision: 5}]);
    // A snapshot from before the write does not turn it back meanwhile.
    await device(page, {});
    assert.equal((await option(page)).on, true);
    await reply(page, {early_switch_enabled: true});
    await idle(page, TOGGLE);
    assert.deepEqual(await option(page), {shown: true, on: true, disabled: false, busy: null, note: null});

    // By keyboard, and off again.
    await page.locator(TOGGLE).focus();
    await page.keyboard.press('Space');
    assert.equal((await sent(page)).at(-1).enabled, false);
    await reply(page, {});
    await idle(page, TOGGLE);
    assert.equal((await option(page)).on, false);
    assert.equal(await page.evaluate(toggle => document.activeElement === document.querySelector(toggle), TOGGLE), true, 'focus stays on the switch');
  });

  test(`${name}: a revision conflict is sent once more, a failed write goes back`, async t => {
    const page = await openManage(t, {engine});
    await device(page, {});
    await page.locator(SWITCH).click();
    await page.evaluate(() => fixture.reject('cast_revision_conflict', '/api/cast/command'));
    await page.waitForFunction(() => fixture.calls.filter(call => call.path === '/api/cast/command').length === 2);
    assert.deepEqual((await sent(page)).map(call => [call.enabled, call.revision]), [[true, 5], [true, 6]]);
    await page.evaluate(() => fixture.reject('cast_revision_conflict', '/api/cast/command'));
    await idle(page, TOGGLE);
    assert.equal((await sent(page)).length, 2);
    assert.equal((await option(page)).on, false);
    assert.equal(await page.locator('#cast-error').innerText(), words('zh', 'cast.error.cast_revision_conflict'));

    for (const code of ['persistence_error', 'cast_early_switch_newer']) {
      await page.locator(SWITCH).click();
      await page.evaluate(code => fixture.reject(code, '/api/cast/command'), code);
      await idle(page, TOGGLE);
      assert.deepEqual(await option(page), {shown: true, on: false, disabled: false, busy: null, note: null});
      assert.equal(await page.locator('#cast-error').innerText(), words('zh', `cast.error.${code}`));
    }
  });

  test(`${name}: the line below says why it has no effect, and fits every width`, async t => {
    const page = await openManage(t, {engine, hasTouch: false});
    const picture = {early_switch_applicable: false, early_switch_reason: 'composited', picture: 'composited', delivery_locked: 'composited', effective_mode: 'live'};
    const fell = (reason, count, path = 'fallback_natural') => ({early_switch_enabled: true, early_switch_fallbacks: count, early_switch_last: {path, reason}});
    const cases = [
      ['off', {}, () => null],
      ['on', {early_switch_enabled: true}, () => null],
      // What the switch would not do is of no use while it is off.
      ['off-not-applicable', picture, () => null],
      ['not-applicable', {...picture, early_switch_enabled: true}, l => words(l, 'cast.earlySwitch.unneeded', {value: words(l, 'cast.picture.composited')})],
      ['transitions', {...picture, early_switch_enabled: true, early_switch_reason: 'transitions', picture: 'transitions'}, l => words(l, 'cast.earlySwitch.unneeded', {value: words(l, 'cast.picture.transitions')})],
      ['one-song', fell('position_untrusted', 1), () => null],
      ['position', fell('position_untrusted', 2), l => words(l, 'cast.earlySwitch.position_untrusted')],
      ['duration', fell('duration_unavailable', 3), l => words(l, 'cast.earlySwitch.duration_unavailable')],
      ['mismatch', fell('duration_mismatch', 2), l => words(l, 'cast.earlySwitch.duration_mismatch')],
      ['missed', fell('window_missed', 2), () => null],
      ['turned-off', {...fell('position_untrusted', 2), early_switch_enabled: false}, () => null],
    ];
    for (const width of [320, 360, 700, 1440]) {
      await page.setViewportSize({width, height: 900});
      for (const language of LANGUAGES) {
        await page.evaluate(language => fixture.language(language), language);
        for (const [label, patch, note] of cases) {
          await device(page, patch);
          const state = await option(page), context = `${width} ${language} ${label}`;
          assert.deepEqual([state.on, state.disabled, state.note], [Boolean(patch.early_switch_enabled), false, note(language)], context);
          const box = await page.locator(ROW).evaluate(row => {
            const card = row.querySelector('.cast-device-options').getBoundingClientRect(), early = row.querySelector('.cast-early');
            const name = early.querySelector('.settings-switch-name').getBoundingClientRect(), track = early.querySelector('.cache-preview-switch').getBoundingClientRect();
            return {inside: track.right <= card.right - 11 && name.left >= card.left + 11, apart: name.right <= track.left,
              track: [track.width, track.height], line: Math.abs(name.top + name.bottom - track.top - track.bottom) <= 2,
              cut: row.scrollWidth > row.clientWidth || early.scrollWidth > early.clientWidth};
          });
          assert.deepEqual(box, {inside: true, apart: true, track: [48, 30], line: true, cut: false}, context);
          if (evidence && language === 'zh' && [360, 700].includes(width) && ['off', 'on', 'not-applicable', 'position'].includes(label))
            await page.locator('#cast-modal .cast-card').screenshot({path: path.join(evidence, `host-option-${label}-${width}-${name}.png`), animations: 'disabled'});
        }
      }
    }
    // Names for assistive technology follow the language.
    const button = page.locator(`${ROW} .cast-early .cache-advanced-info-button`);
    assert.equal(await button.getAttribute('aria-label'), `${words('ja', 'cast.earlySwitch')} · ${words('ja', 'common.moreInfo')}`);
    assert.equal(await page.getByRole('switch', {name: words('ja', 'cast.earlySwitch')}).count(), 1);
    for (const named of [button, page.locator(TOGGLE)])
      assert.equal(await page.locator('#' + await named.getAttribute('aria-describedby')).textContent(), words('ja', 'cast.earlySwitch.help'));
  });
}

let alpha;
before(async () => { alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha(); }, {timeout: 300000});

const LONG = '很长的下一首歌名'.repeat(12);
const PLAYLIST = [['two', '后来'], ['three', LONG]].map(([id, title]) => ({id, item_incarnation_id: `${id}-1`, display_title: title, title, requester_name: 'Fixture', cache_status: 'ready'}));

async function openClient(t, engine, client, width) {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/early-switch-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  const fixtures = path.join(root, 'rust-runtime/src/native_host/cast_session/fixtures');
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), path.join(fixtures, 'keyframes-30s.mp4'), path.join(fixtures, 'audio-30s.m4a'), '3'], isolatedEnvironment(home), true);
  if (client === 'remote') await host.api('/api/session-users/add', {name: 'Fixture'});
  browser = await engine.launch({headless: true});
  const phone = client === 'android' || client === 'remote';
  const context = await browser.newContext({viewport: {width, height: 844}, hasTouch: phone, reducedMotion: 'reduce'});
  if (client !== 'remote') await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(android => {
    localStorage.setItem('bilikara.update.automatic', 'false');
    localStorage.setItem('bilikara.ui.playback-restart-seen.remote.v1', 'true');
    if (android) window.BilikaraHostWindow = {postMessage(raw) {
      if (['enter', 'exit'].includes(raw)) return;
      const {id} = JSON.parse(raw);
      queueMicrotask(() => this.onmessage({data: JSON.stringify({id, ok: true, data: {layout: 'auto', orientation: 'system'}})}));
    }};
  }, client === 'android');
  const commands = [];
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (client === 'desktop' && url.pathname === '/') {
      const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', 'data-host-platform="desktop"')});
    }
    if (url.pathname === '/api/player/audio-variant')
      return route.fulfill({status: 409, json: {ok: false, error: 'cast_track_pending', code: 'cast_track_pending'}});
    if (['/api/player/control', '/api/player/next', '/api/cast/command'].includes(url.pathname)) {
      commands.push([url.pathname, route.request().postDataJSON()]);
      return route.fulfill({json: {ok: true, data: await page.evaluate(() => ({...structuredClone(state.data), state_revision: state.data.state_revision + 1}))}});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await page.goto(host.base + (client === 'remote' ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
  if (client === 'remote') {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Fixture', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  } else await page.waitForFunction(() => state.hostPlaybackSession?.video);
  // The page takes the cast's snapshots the way it takes every other one.
  await page.evaluate(({playlist, remote}) => {
    fetchState = async () => {}; state.eventSource?.close();
    window.deliver = (gap, extra = {}) => {
      const value = structuredClone(state.data);
      for (const key of ['revision', 'state_revision']) value[key] = (Number(value[key]) || 0) + 1000;
      // The mounted song stays; it only gets a second track.
      const item = value.current_item, [track] = item.audio_variants;
      Object.assign(item, {available_pages: [1, 2], available_parts: ['P1', 'P2'], available_durations: [120, 120], selected_pages: [1, 2],
        audio_variants: [{...track, label: 'P1', page: 1}, {...track, id: 'p2_extra', label: 'P2', page: 2}]});
      value.playlist = structuredClone(playlist);
      value.player_status = {...value.player_status, item_id: item.id, item_incarnation_id: item.item_incarnation_id,
        playback_generation: value.playback_generation, is_paused: false, current_time: 119, duration: 120};
      value.media_output = {...value.media_output, target: 'cast', requested_target: 'cast', status: 'streaming', authorized: true, available: true, can_manage: !remote,
        desired_playing: true, busy: false, position: 119, duration: 120, delivery_mode: 'file', audio_track_switch: 'remux', ...extra};
      if (!remote) value.cast = {phase: 'active', connected: true, owns_playback: true, selected: 'one', output_enabled: true, renderers: [], devices: {}, song_gap: gap};
      else if (gap) value.cast = {song_gap: gap};
      else delete value.cast;
      if (!(remote ? applyStateSnapshot : acceptHostStateSnapshot)(value)) throw Error('fixture snapshot was refused');
      render();
    };
    deliver(null);
  }, {playlist: PLAYLIST, remote: client === 'remote'});
  if (client === 'remote') {
    await page.locator('#playback-dock').click();
    await page.locator('#playback-sheet').waitFor({state: 'visible'});
    await page.waitForFunction(() => !playbackSheetGesture?.active);
  }
  assert.ok(await page.evaluate(() => (window.kept = [...document.querySelectorAll('video,audio')]).length) >= (client === 'remote' ? 0 : 2));
  return {page, commands};
}

const gap = (seconds, next = 'two', state = 'waiting') => ({state, remaining_seconds: seconds, next_item_id: next});
const NOTICE = '[data-media-output-notice]';
const notice = page => page.locator(NOTICE).evaluate(node => {
  if (node.hidden || !node.getClientRects().length) return null;
  const [name, count] = node.children, box = node.getBoundingClientRect();
  return {text: node.textContent, lines: Math.round(box.height / parseFloat(getComputedStyle(node).lineHeight)),
    spoken: name ? [...node.children].filter(child => child.getAttribute('aria-hidden') !== 'true').map(child => child.textContent).join('') : node.textContent,
    count: !count || count.scrollWidth <= count.clientWidth && count.getBoundingClientRect().right <= Math.min(box.right, innerWidth) + 1,
    page: document.documentElement.scrollWidth <= innerWidth, kept: kept.every(media => media.isConnected)};
});

const said = page => page.evaluate(() => { const toast = document.getElementById('app-toast'); return toast.classList.contains('hidden') ? '' : toast.textContent; });

for (const engine of ENGINES) for (const [client, widths] of [['android', [320, 360]], ['desktop', [700, 1440]], ['remote', [320, 360, 700, 1440]]]) {
  test(`${engine.name()} ${client}: the wait names the next song and Rust's seconds`, {timeout: 180000}, async t => {
    const {page, commands} = await openClient(t, engine, client, widths[0]);
    const remote = client === 'remote', set = (value, extra) => page.evaluate(([value, extra]) => deliver(value, extra), [value, extra]);
    // While casting the desktop is a console, which names the next song only for the wait.
    const row = () => page.locator('#stage-context-next').evaluate(node => ({shown: node.getClientRects().length > 0, text: node.querySelector('#stage-context-next-text').textContent,
      height: document.querySelector('.player-panel > .panel-head').getBoundingClientRect().height, frame: elements.playerFrame.getBoundingClientRect().top,
      page: document.documentElement.scrollWidth <= innerWidth, kept: kept.every(media => media.isConnected)}));
    if (remote) assert.equal(await notice(page), null);
    else assert.equal(await page.locator(NOTICE).count(), 0, 'the player page of the Host has no line about the output');
    for (const width of widths) {
      await page.setViewportSize({width, height: 844});
      for (const language of LANGUAGES) {
        await page.evaluate(language => setLanguage(language), language);
        for (const [value, title] of [[gap(5, 'two', 'pausing'), '后来'], [gap(4), '后来'], [gap(3, 'three'), LONG]]) {
          const context = `${width} ${language} ${value.remaining_seconds}`, name = words(language, 'cast.songGap', {title});
          const count = words(language, 'cast.songGap.seconds', {seconds: value.remaining_seconds});
          if (client === 'desktop') {
            if (title === LONG) continue; // Rust always waits for the song at the head.
            await set(null);
            const before = await row();
            await set(value);
            assert.deepEqual(await row(), {...before, shown: true, text: `${count} · ${before.text}`, page: true, kept: true}, context);
            assert.equal(before.shown, false, context);
            // A long title is cut, the seconds before it never.
            assert.ok(await page.locator('#stage-context-next').evaluate((node, length) => {
              const range = document.createRange(), text = node.querySelector('#stage-context-next-text').firstChild;
              range.setStart(text, 0); range.setEnd(text, length);
              return range.getBoundingClientRect().right <= node.getBoundingClientRect().right;
            }, count.length), context);
            assert.equal(await said(page), '', context);
          } else if (client === 'android') {
            await set(null);
            await page.evaluate(() => setAppMessage(''));
            await set(value);
            assert.equal(await said(page), name, context);
            // Once for a wait, not with every second.
            await page.evaluate(() => setAppMessage(''));
            await set({...value, state: 'waiting', remaining_seconds: value.remaining_seconds - 1});
            assert.equal(await said(page), '', context);
          } else {
            await set(value);
            assert.deepEqual(await notice(page), {text: `${name} ${count}`, lines: 1, spoken: name, count: true, page: true, kept: true}, context);
          }
          if (evidence && language === 'zh' && value.remaining_seconds < 5)
            await page.screenshot({path: path.join(evidence, `${client}-gap-${title === LONG ? 'long-' : ''}${width}-${engine.name()}.png`), animations: 'disabled'});
        }
      }
      await page.evaluate(() => setLanguage('zh'));
    }
    if (remote) {
      // WebView 83 has no gap between flexible boxes: the two parts stand apart without one.
      await page.evaluate(() => setLanguage('en'));
      await set(gap(3));
      const apart = await page.locator(NOTICE).evaluate(node => {
        node.style.gap = '0';
        const [name, count] = [...node.children].map(child => child.getBoundingClientRect());
        node.style.gap = '';
        return count.left - name.right;
      });
      assert.ok(Math.abs(apart - 4) <= 0.5, `${apart}px between the song and the seconds`);
      await page.evaluate(() => setLanguage('zh'));
      // Only whole seconds that are left count; the name stands without them.
      for (const seconds of [0, -1, 1.5, null, undefined, '3']) {
        await set(gap(seconds));
        assert.equal((await notice(page)).text.trim(), words('zh', 'cast.songGap', {title: '后来'}), `seconds: ${seconds}`);
      }
      // A song that the list does not hold has no name.
      await set(gap(4, 'gone'));
      assert.equal((await notice(page)).spoken, words('zh', 'cast.songGap', {title: words('zh', 'player.nextSongLabel')}));
      // Rust owns the seconds: without a snapshot nothing counts, and a changed head changes the name.
      await set(gap(4));
      const before = await notice(page);
      await page.waitForTimeout(1300);
      assert.deepEqual(await notice(page), before);
    } else if (client === 'desktop') {
      for (const seconds of [0, null, '3']) {
        await set(gap(seconds));
        assert.ok(!(await row()).text.includes(words('zh', 'cast.songGap.seconds', {seconds: ''}).trim()), `seconds: ${seconds}`);
      }
    }

    // It is not a pause of the user, and every control works.
    await set(gap(4));
    const [play, next] = remote ? ['[data-control-action="toggle-play"]', '[data-control-action="next-track"]'] : ['#presentation-host-play', '#presentation-host-next'];
    assert.equal(await page.locator(play).first().getAttribute('aria-label'), words('zh', 'controller.pause'));
    await page.locator(play).first().click();
    for (let i = 0; i < 300 && !commands.length; i++) await page.waitForTimeout(10);
    assert.equal(commands[0][1].action, 'toggle-play');
    await set(gap(3));
    await page.waitForFunction(selector => !document.querySelector(selector).disabled, next);
    assert.equal(await page.locator(next).first().isEnabled(), true);

    // The track that Rust refuses says so and leaves the choice where it was.
    const chosen = () => page.evaluate(() => [...elements.audioVariantBar.querySelectorAll('button[data-variant-id]')].map(button => [button.dataset.variantId, button.classList.contains('active')]));
    const tracks = await chosen();
    assert.deepEqual(tracks.map(track => track[1]), [true, false]);
    await page.evaluate(() => elements.audioVariantBar.querySelector('[data-variant-id="p2_extra"]').click());
    await page.waitForFunction(text => document.getElementById('app-toast').textContent.includes(text), words('zh', 'cast.error.cast_track_pending'));
    await page.waitForFunction(() => !state.audioVariantSwitchInFlight);
    assert.deepEqual(await chosen(), tracks);
    if (!remote) return;

    // The user's pause, the next song and an error each take the line away.
    await set(null);
    assert.equal(await notice(page), null);
    await set(gap(4), {file_regenerating: true});
    assert.equal((await notice(page)).spoken, words('zh', 'cast.songGap', {title: '后来'}));
    await set(null, {file_regenerating: true});
    assert.equal((await notice(page)).text, words('zh', 'mediaOutput.fileRegenerating'));
    // Other messages wrap again.
    assert.deepEqual(await page.locator(NOTICE).evaluate(node => [node.classList.contains('is-song-gap'), getComputedStyle(node).display, node.childElementCount]), [false, 'block', 0]);
    await set(gap(4), {status: 'error'});
    assert.ok(!(await notice(page)).text.includes('后来'));
    await set(gap(4), {target: 'local', requested_target: 'local'});
    assert.ok(!(await notice(page))?.text.includes('后来'));
  });
}
