// Manage's delivery choice follows Rust's per-device projection
// (cast.devices[key].effective_mode / delivery_locked). A composited picture
// fixes the delivery: the choice is disabled, looks disabled, shows the delivery
// in use and says why. A refused composite (delivery_locked null) leaves the
// choice usable. The page never infers the lock from `picture`.
import assert from 'node:assert/strict';
import test from 'node:test';
import {openManage, dictionary} from './cast_browser_support.mjs';

const state = page => page.evaluate(() => {
  const row = document.querySelector('[data-cast-device="one"]'), group = row.querySelector('.cast-modes');
  const buttons = Object.fromEntries([...group.querySelectorAll('[data-cast-mode]')].map(button => {
    const style = getComputedStyle(button);
    return [button.dataset.castMode, {disabled: button.disabled, pressed: button.getAttribute('aria-pressed'), opacity: Number(style.opacity), cursor: style.cursor}];
  }));
  const hint = row.querySelector('.cast-picture-hint'), described = group.getAttribute('aria-describedby');
  return {buttons, hint: hint.hidden ? null : hint.textContent, describedByHint: Boolean(described) && described === hint.id && !hint.hidden};
});
const device = patch => page => page.evaluate(patch => fixture.update({cast: {devices: {one: patch}}}), patch);

test('a composited picture fixes the delivery: disabled, visibly, showing live, with the reason', async t => {
  const page = await openManage(t);
  await device({mode: 'file', learned_mode: null, picture: 'composited', effective_mode: 'live', delivery_locked: 'composited'})(page);
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => fixture.language(language), language);
    const {buttons, hint, describedByHint} = await state(page);
    for (const mode of ['auto', 'file', 'live']) {
      assert.equal(buttons[mode].disabled, true, `${language}/${mode}: disabled`);
      assert.ok(buttons[mode].opacity < 1, `${language}/${mode}: looks disabled (opacity ${buttons[mode].opacity})`);
      assert.equal(buttons[mode].cursor, 'not-allowed', `${language}/${mode}: cursor`);
    }
    assert.deepEqual(Object.fromEntries(Object.entries(buttons).map(([mode, b]) => [mode, b.pressed])), {auto: 'false', file: 'false', live: 'true'}, `${language}: shows the delivery in use, not the stored file choice`);
    assert.equal(hint, dictionary[language]['cast.deliveryLockedComposited'], `${language}: reason shown`);
    assert.equal(describedByHint, true, `${language}: the choice is described by the reason`);
  }
  // A click on the fixed choice sends nothing.
  await page.locator('[data-cast-device="one"] [data-cast-mode="file"]').click({force: true});
  assert.deepEqual(await page.evaluate(() => fixture.calls.filter(call => call.path?.startsWith('/api/cast'))), []);
});

test('screens only between songs are a picture of their own and fit the narrowest phone', async t => {
  const page = await openManage(t);
  await page.setViewportSize({width: 360, height: 740});
  await device({mode: 'auto', learned_mode: null, picture: 'transitions', effective_mode: 'live', delivery_locked: 'transitions'})(page);
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => fixture.language(language), language);
    const {buttons, hint, describedByHint} = await state(page);
    assert.deepEqual(Object.values(buttons).map(b => b.disabled), [true, true, true], language);
    assert.deepEqual([hint, describedByHint], [dictionary[language]['cast.deliveryLockedTransitions'], true], language);
    const pictures = await page.locator('[data-cast-device="one"] .cast-pictures button').evaluateAll(buttons => buttons.map(b => {
      const box = b.getBoundingClientRect(), row = b.closest('[data-cast-device]').getBoundingClientRect();
      return {label: b.textContent, pressed: b.getAttribute('aria-pressed'), inside: box.left >= row.left && box.right <= row.right, cut: b.scrollWidth > b.clientWidth};
    }));
    assert.deepEqual(pictures, ['pure', 'transitions', 'composited'].map(key => ({label: dictionary[language][`cast.picture.${key}`], pressed: String(key === 'transitions'), inside: true, cut: false})), language);
  }
});

test('a refused composite (delivery_locked null) keeps the choice usable and shows its file delivery', async t => {
  const page = await openManage(t);
  await device({mode: 'file', learned_mode: null, picture: 'composited', effective_mode: 'file', delivery_locked: null})(page);
  const {buttons, hint, describedByHint} = await state(page);
  for (const mode of ['auto', 'file', 'live']) {
    assert.equal(buttons[mode].disabled, false, `${mode}: usable`);
    assert.equal(buttons[mode].opacity, 1, `${mode}: not dimmed`);
  }
  assert.equal(buttons.file.pressed, 'true');
  assert.equal(hint, null, 'no lock reason');
  assert.equal(describedByHint, false);
});

test('without the Rust lock field the page does not infer one from the picture', async t => {
  const page = await openManage(t);
  await device({mode: 'auto', picture: 'composited'})(page);
  const {buttons, hint} = await state(page);
  for (const mode of ['auto', 'file', 'live']) assert.equal(buttons[mode].disabled, false, `${mode}: usable`);
  assert.equal(buttons.auto.pressed, 'true');
  assert.equal(hint, null);
});

// The three shapes Rust projects (fix/cast-delivery-locked), verbatim.
test('the projected shapes: accepted composite, refused composite, unselected pure media', async t => {
  const page = await openManage(t);
  const cases = [
    [{mode: 'auto', learned_mode: 'file', picture: 'composited', effective_mode: 'live', delivery_locked: 'composited'}, {disabled: true, pressed: 'live', hint: true}],
    [{mode: 'auto', learned_mode: 'file', picture: 'composited', effective_mode: 'file', delivery_locked: null}, {disabled: false, pressed: 'auto', hint: false}],
    [{mode: 'auto', learned_mode: null, picture: 'pure', effective_mode: 'live', delivery_locked: null}, {disabled: false, pressed: 'auto', hint: false}],
  ];
  for (const [projection, expected] of cases) {
    await device(projection)(page);
    const {buttons, hint} = await state(page);
    const label = JSON.stringify(projection);
    for (const mode of ['auto', 'file', 'live']) assert.equal(buttons[mode].disabled, expected.disabled, `${label}: ${mode}`);
    assert.deepEqual(Object.keys(buttons).filter(mode => buttons[mode].pressed === 'true'), [expected.pressed], label);
    assert.equal(hint !== null, expected.hint, label);
  }
});

const commands = page => page.evaluate(() => fixture.calls.filter(call => call.path === '/api/cast/command').map(call => call.payload));
const pressed = page => page.evaluate(() => [...document.querySelectorAll('[data-cast-device="one"] [data-cast-mode]')].filter(b => b.getAttribute('aria-pressed') === 'true').map(b => b.dataset.castMode));
const unlocked = {mode: 'auto', learned_mode: 'file', picture: 'pure', effective_mode: 'file', delivery_locked: null};
const locked = {mode: 'auto', learned_mode: 'file', picture: 'composited', effective_mode: 'live', delivery_locked: 'composited'};

test('a conflict retry is dropped when the refreshed device is locked by a composited picture', async t => {
  const page = await openManage(t);
  await device(unlocked)(page);
  await page.locator('[data-cast-device="one"] [data-cast-mode="file"]').click();
  assert.equal((await commands(page)).length, 1);
  // Another client chose the composited picture while the write was pending.
  await page.evaluate(locked => { fixture.state.data.cast.devices = {one: locked}; fixture.reject('cast_revision_conflict'); }, locked);
  await page.waitForFunction(() => !document.querySelector('[data-cast-device="one"] [data-cast-mode="file"]').hasAttribute('aria-busy'));
  await new Promise(resolve => setTimeout(resolve, 200));
  assert.equal((await commands(page)).length, 1, 'no retry for a locked device');
  assert.deepEqual(await pressed(page), ['live']);
  for (const mode of ['auto', 'file', 'live']) assert.equal(await page.locator(`[data-cast-device="one"] [data-cast-mode="${mode}"]`).isDisabled(), true, mode);
  assert.equal(await page.locator('#cast-error').isVisible(), false, 'not reported as a failure or a saved change');
  // Unlocked again: the stored preference was not rewritten.
  await device(unlocked)(page);
  assert.deepEqual(await pressed(page), ['auto']);
});

test('an unlocked conflict still retries exactly once; a locked delivery still allows switching the picture', async t => {
  const page = await openManage(t);
  await device(unlocked)(page);
  await page.locator('[data-cast-device="one"] [data-cast-mode="live"]').click();
  await page.evaluate(() => fixture.reject('cast_revision_conflict'));
  await page.waitForFunction(() => fixture.calls.filter(call => call.path === '/api/cast/command').length === 2);
  assert.deepEqual((await commands(page)).map(call => [call.command, call.mode]), [['cast.set_device_mode', 'live'], ['cast.set_device_mode', 'live']]);
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(() => !document.querySelector('[data-cast-device="one"] [data-cast-mode="live"]').hasAttribute('aria-busy'));
  await device(locked)(page);
  await page.locator('[data-cast-device="one"] [data-cast-picture="pure"]').click();
  const last = (await commands(page)).at(-1);
  assert.deepEqual([last.command, last.picture], ['cast.set_device_picture', 'pure']);
});

test('what did not play in the test is off, with the reason and a way around it', async t => {
  const page = await openManage(t);
  const row = page.locator('[data-cast-device="one"]');
  const disabled = () => page.evaluate(() => [...document.querySelectorAll('[data-cast-device="one"] :is([data-cast-mode],[data-cast-picture]):disabled')].map(b => b.dataset.castMode || b.dataset.castPicture));
  const paint = profile => page.evaluate(({unlocked, profile}) => fixture.update({cast: {devices: {one: unlocked}, bit_rates: [8000, 4000, 12000], profiles: {one: profile}}}), {unlocked, profile});
  await paint({tested: {composited: false, live: true, file: false}, refused: ['composited', 'transitions', 'file'], bit_rate: 8000, anyway: false});
  assert.deepEqual(await disabled(), ['file', 'transitions', 'composited']);
  assert.equal(await row.locator('.cast-found').innerText(), '上次测试：合成画面不可用 · 歌曲直播可用 · 歌曲文件不可用');
  await row.locator('[data-cast-anyway]').click();
  assert.deepEqual((await commands(page)).at(-1), {command: 'cast.use_anyway', device_key: 'one', anyway: true, revision: 5});
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(() => !document.querySelector('[data-cast-anyway]').hasAttribute('aria-busy'));
  await paint({tested: {composited: false}, refused: [], bit_rate: 8000, anyway: true});
  assert.deepEqual(await disabled(), []);
  assert.equal(await row.locator('[data-cast-anyway]').isVisible(), false);
  // Never tested: nothing is said and nothing is off.
  await page.evaluate(unlocked => fixture.update({cast: {devices: {one: unlocked}, profiles: {}}}), unlocked);
  assert.equal(await row.locator('.cast-found').isVisible(), false);
  assert.deepEqual(await disabled(), []);
});

test('bit rate and picture rate belong to the composited picture', async t => {
  const page = await openManage(t);
  const row = page.locator('[data-cast-device="one"]');
  // Rows are built with the choices that Rust offers.
  await page.evaluate(() => fixture.update({cast: {renderers: []}}));
  const paint = (device, profiles) => page.evaluate(({device, profiles}) => fixture.update({cast: {renderers: [{device_key: 'one', label: 'Living room', preferences_persisted: true}], devices: {one: device}, bit_rates: [8000, 4000, 12000], frame_rates: [30, 60], profiles}}), {device, profiles});
  await paint(unlocked, {});
  assert.deepEqual([await row.locator('.cast-rates').isVisible(), await row.locator('.cast-frames').isVisible()], [false, false]);
  await paint(locked, {});
  assert.deepEqual(await row.locator('.cast-rates button').allInnerTexts(), ['4 Mbps', '8 Mbps', '12 Mbps']);
  assert.equal(await row.locator('.cast-rates [aria-pressed="true"]').innerText(), '8 Mbps');
  await row.locator('[data-cast-rate="12000"]').click();
  assert.deepEqual((await commands(page)).at(-1), {command: 'cast.set_device_bit_rate', device_key: 'one', bit_rate: 12000, revision: 5});
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(() => !document.querySelector('[data-cast-rate="12000"]').hasAttribute('aria-busy'));
  assert.deepEqual(await row.locator('.cast-frames button').allInnerTexts(), ['30 帧', '60 帧']);
  assert.equal(await row.locator('.cast-frames [aria-pressed="true"]').innerText(), '30 帧');
  await row.locator('[data-cast-frames="60"]').click();
  assert.deepEqual((await commands(page)).at(-1), {command: 'cast.set_device_frame_rate', device_key: 'one', frame_rate: 60, revision: 5});
  await paint(locked, {one: {bit_rate: 12000, frame_rate: 60, refused: []}});
  assert.equal(await row.locator('.cast-rates [aria-pressed="true"]').getAttribute('data-cast-rate'), '12000');
  assert.equal(await row.locator('.cast-frames [aria-pressed="true"]').getAttribute('data-cast-frames'), '60');
  // The choice stays when this connection could not keep it.
  await page.evaluate(() => fixture.update({cast: {selected: 'one', connected: true}, media_output: {...fixture.state.data.media_output, composite_slower: true}}));
  assert.equal(await row.locator('.cast-frame-label').innerText(), '合成画面帧率（60 帧无法播放，本次用 30 帧）');
});

test('a reported problem offers what asks less of the receiver, for this output only', async t => {
  const page = await openManage(t);
  const active = {phase: 'active', connected: true, owns_playback: true, generation: 1, selected: 'one', picture: 'composited', effective_mode: 'live', output_enabled: true};
  const report = async safer => {
    await page.locator('#cast-mark-problem').click();
    await page.evaluate(safer => fixture.resolve({accepted: true, output: 1, safer}), safer);
    await page.waitForFunction(() => !document.querySelector('#cast-mark-problem').hasAttribute('aria-busy'));
  };
  await page.evaluate(({active, locked}) => fixture.update({cast: {...active, devices: {one: locked}}}), {active, locked});
  assert.equal(await page.locator('#cast-safer').isVisible(), false);
  await report({frame_rate: 30});
  assert.equal(await page.locator('#cast-safer-apply').innerText(), '改用每秒 30 帧');
  await page.locator('#cast-safer-apply').click();
  assert.equal((await commands(page)).at(-1).frame_rate, 30);
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(() => document.querySelector('#cast-safer').hidden);
  await report({picture: 'pure'});
  assert.equal(await page.locator('#cast-safer-apply').innerText(), '改用纯媒体');
  await page.locator('#cast-safer-apply').click();
  const last = (await commands(page)).at(-1);
  assert.deepEqual([last.command, last.device_key, last.picture], ['cast.set_device_picture', 'one', 'pure']);
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(() => document.querySelector('#cast-safer').hidden);
  // Another output: the offer no longer fits.
  await report({mode: 'file'});
  assert.equal(await page.locator('#cast-safer-apply').innerText(), '改用文件');
  await page.evaluate(() => fixture.update({cast: {effective_mode: 'file'}}));
  assert.equal(await page.locator('#cast-safer').isVisible(), false);
  // Nothing simpler is left.
  await report(null);
  assert.equal(await page.locator('#cast-safer').isVisible(), false);
});

test('a late reply older than a newer locked snapshot does not unlock the row', async t => {
  const page = await openManage(t);
  await device(unlocked)(page);
  await page.locator('[data-cast-device="one"] [data-cast-mode="file"]').click();
  const stale = await page.evaluate(unlocked => ({...structuredClone(fixture.state.data), cast: {...fixture.state.data.cast, devices: {one: {...unlocked, mode: 'file'}}}, state_revision: 6, revision: 6}), unlocked);
  await page.evaluate(locked => { fixture.update({state_revision: 9, revision: 9, cast: {devices: {one: locked}}}); }, locked);
  await page.evaluate(stale => fixture.resolve(stale), stale);
  await page.waitForFunction(() => !document.querySelector('[data-cast-device="one"] [data-cast-mode="file"]').hasAttribute('aria-busy'));
  assert.deepEqual(await pressed(page), ['live']);
  assert.equal(await page.locator('[data-cast-device="one"] [data-cast-mode="file"]').isDisabled(), true);
});

test('one row moves between unlocked and locked in place, with the exact look and description', async t => {
  const page = await openManage(t);
  await page.evaluate(() => { window.row = document.querySelector('[data-cast-device="one"]'); window.fileButton = row.querySelector('[data-cast-mode="file"]'); });
  const snapshot = () => page.evaluate(async () => {
    // Let the 180ms segmented-control colour transitions finish first.
    await Promise.all(row.getAnimations({subtree: true}).map(animation => animation.finished.catch(() => {})));
    await new Promise(resolve => setTimeout(resolve, 250));
    const group = row.querySelector('.cast-modes'), hint = row.querySelector('.cast-picture-hint');
    return {same: row === document.querySelector('[data-cast-device="one"]') && fileButton === row.querySelector('[data-cast-mode="file"]'),
      pressed: [...group.children].map(b => b.getAttribute('aria-pressed')), disabled: [...group.children].map(b => b.disabled),
      opacity: [...group.children].map(b => getComputedStyle(b).opacity), described: group.getAttribute('aria-describedby'), hint: hint.hidden ? null : hint.textContent,
      liveFill: getComputedStyle(group.querySelector('[data-cast-mode="live"]')).backgroundColor, fileFill: getComputedStyle(group.querySelector('[data-cast-mode="file"]')).backgroundColor};
  });
  await device(unlocked)(page);
  let s = await snapshot();
  assert.deepEqual([s.pressed, s.disabled, s.opacity, s.described, s.hint], [['true', 'false', 'false'], [false, false, false], ['1', '1', '1'], null, null]);
  await device(locked)(page);
  s = await snapshot();
  assert.deepEqual([s.same, s.pressed, s.disabled, s.opacity], [true, ['false', 'false', 'true'], [true, true, true], ['0.48', '0.48', '0.48']]);
  assert.equal(s.hint, dictionary.zh['cast.deliveryLockedComposited']);
  assert.match(s.described, /^cast-picture-hint-\d+$/);
  assert.notEqual(s.liveFill, s.fileFill, 'the delivery in use stays distinguishable while dimmed');
  await device(unlocked)(page);
  s = await snapshot();
  assert.deepEqual([s.same, s.pressed, s.disabled, s.described, s.hint], [true, ['true', 'false', 'false'], [false, false, false], null, null]);
});

test('the selected receiver: a refusal reason and missing capabilities come before the lock description', async t => {
  const page = await openManage(t);
  await page.evaluate(locked => fixture.update({cast: {connected: true, selected: 'one', devices: {one: locked}},
    media_output: {composite_reason: 'receiver_rejected', receiver_capabilities: {missing: {composited: []}}}}), locked);
  const hint = page.locator('[data-cast-device="one"] .cast-picture-hint');
  assert.equal(await hint.textContent(), dictionary.zh['cast.compositeRefused.receiver_rejected']);
  await page.evaluate(() => fixture.update({media_output: {composite_reason: null, receiver_capabilities: {missing: {composited: ['mpeg2']}}}}));
  assert.equal(await hint.textContent(), dictionary.zh['cast.capability.missingComposited'].replace('{list}', dictionary.zh['cast.capability.mpeg2'] || 'cast.capability.mpeg2'));
  await page.evaluate(() => fixture.update({media_output: {composite_reason: null, receiver_capabilities: {missing: {composited: []}}}}));
  assert.equal(await hint.textContent(), dictionary.zh['cast.deliveryLockedComposited']);
});

test('a focused delivery choice that becomes locked leaves keyboard focus inside the dialog; keys do nothing on it', async t => {
  const page = await openManage(t);
  await device(unlocked)(page);
  await page.locator('[data-cast-device="one"] [data-cast-mode="file"]').focus();
  await device(locked)(page);
  for (const key of ['Enter', 'Space']) await page.keyboard.press(key);
  assert.equal((await commands(page)).length, 0);
  for (const key of ['Tab', 'Shift+Tab']) {
    await page.keyboard.press(key);
    const inside = await page.evaluate(() => { const active = document.activeElement; return Boolean(active && document.getElementById('cast-modal').contains(active) && !active.disabled); });
    assert.equal(inside, true, `${key} lands on an enabled control in the dialog`);
  }
});
