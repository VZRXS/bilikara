// Manage's delivery choice follows Rust's per-device projection
// (cast.devices[key].effective_mode / delivery_locked). A composited picture
// fixes the delivery: the choice is disabled, looks disabled, shows the delivery
// in use and says why when it is pressed. A refused composite (delivery_locked null) leaves the
// choice usable. The page never infers the lock from `picture`.
import assert from 'node:assert/strict';
import test from 'node:test';
import {openManage, dictionary} from './cast_browser_support.mjs';

const MODE = '[data-cast-device="one"] [data-cast-choice="mode"]', PICTURE = '[data-cast-device="one"] [data-cast-choice="picture"]';
const state = page => page.evaluate(selector => {
  const mode = document.querySelector(selector), row = mode.closest('[data-cast-device]'), shell = mode.closest('.runtime-settings-select-shell');
  const notice = row.querySelector('.cast-notice'), action = notice.querySelector('button');
  return {mode: {value: mode.value, disabled: mode.disabled, opacity: Number(getComputedStyle(shell).opacity)},
    notice: notice.hidden ? null : notice.firstElementChild.textContent, action: notice.hidden || action.hidden ? null : action.textContent};
}, MODE);
const device = patch => page => page.evaluate(patch => fixture.update({cast: {devices: {one: patch}}}), patch);

test('a composited picture fixes the delivery: disabled, visibly, showing live, with the reason', async t => {
  const page = await openManage(t);
  await device({mode: 'file', learned_mode: null, picture: 'composited', effective_mode: 'live', delivery_locked: 'composited'})(page);
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => fixture.language(language), language);
    const {mode, notice} = await state(page);
    assert.equal(mode.disabled, true, language);
    assert.ok(mode.opacity < 1, `${language}: looks disabled (opacity ${mode.opacity})`);
    assert.equal(mode.value, 'live', `${language}: shows the delivery in use, not the stored file choice`);
    assert.equal(notice, null, `${language}: nothing stands there all the time`);
    // A press on the fixed choice says why and sends nothing.
    await page.locator('[data-cast-device="one"] [data-cast-field="mode"] > .runtime-settings-select-shell').click();
    assert.equal(await page.evaluate(() => fixture.messages.at(-1)), dictionary[language]['cast.deliveryLockedComposited'], language);
  }
  assert.deepEqual(await page.evaluate(() => fixture.calls.filter(call => call.path?.startsWith('/api/cast'))), []);
});

test('screens only between songs are a picture of their own and fit the narrowest phone', async t => {
  const page = await openManage(t);
  await page.setViewportSize({width: 360, height: 740});
  await device({mode: 'auto', learned_mode: null, picture: 'transitions', picture_automatic: false, effective_mode: 'live', delivery_locked: 'transitions'})(page);
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => fixture.language(language), language);
    assert.equal((await state(page)).mode.disabled, true, language);
    const picture = await page.locator(PICTURE).evaluate(select => {
      const style = getComputedStyle(select), context = document.createElement('canvas').getContext('2d');
      context.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
      const room = select.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
      const box = select.getBoundingClientRect(), row = select.closest('[data-cast-device]').getBoundingClientRect();
      return {names: [...select.options].map(option => option.text), value: select.value, inside: box.left >= row.left && box.right <= row.right,
        cut: [...select.options].filter(option => context.measureText(option.text).width > room).map(option => option.text)};
    });
    assert.deepEqual(picture, {names: ['cast.mode.auto', 'cast.picture.pure', 'cast.picture.transitions', 'cast.picture.composited'].map(key => dictionary[language][key]),
      value: 'transitions', inside: true, cut: []}, language);
  }
});

test('a refused composite (delivery_locked null) keeps the choice usable and shows its file delivery', async t => {
  const page = await openManage(t);
  await device({mode: 'file', learned_mode: null, picture: 'composited', effective_mode: 'file', delivery_locked: null})(page);
  const {mode, notice} = await state(page);
  assert.deepEqual([mode.value, mode.disabled, mode.opacity, notice], ['file', false, 1, null]);
});

test('without the Rust lock field the page does not infer one from the picture', async t => {
  const page = await openManage(t);
  await device({mode: 'auto', picture: 'composited'})(page);
  const {mode, notice} = await state(page);
  assert.deepEqual([mode.value, mode.disabled, notice], ['auto', false, null]);
});

// The three shapes Rust projects (fix/cast-delivery-locked), verbatim.
test('the projected shapes: accepted composite, refused composite, unselected pure media', async t => {
  const page = await openManage(t);
  const cases = [
    [{mode: 'auto', learned_mode: 'file', picture: 'composited', effective_mode: 'live', delivery_locked: 'composited'}, {disabled: true, pressed: 'live'}],
    [{mode: 'auto', learned_mode: 'file', picture: 'composited', effective_mode: 'file', delivery_locked: null}, {disabled: false, pressed: 'auto'}],
    [{mode: 'auto', learned_mode: null, picture: 'pure', effective_mode: 'live', delivery_locked: null}, {disabled: false, pressed: 'auto'}],
  ];
  for (const [projection, expected] of cases) {
    await device(projection)(page);
    const {mode} = await state(page);
    const label = JSON.stringify(projection);
    assert.deepEqual([mode.value, mode.disabled], [expected.pressed, expected.disabled], label);
  }
});

const commands = page => page.evaluate(() => fixture.calls.filter(call => call.path === '/api/cast/command').map(call => call.payload));
const chosen = page => page.locator(MODE).inputValue();
const unlocked = {mode: 'auto', learned_mode: 'file', picture: 'pure', effective_mode: 'file', delivery_locked: null};
const locked = {mode: 'auto', learned_mode: 'file', picture: 'composited', effective_mode: 'live', delivery_locked: 'composited'};

test('a conflict retry is dropped when the refreshed device is locked by a composited picture', async t => {
  const page = await openManage(t);
  await device(unlocked)(page);
  await page.locator(MODE).selectOption('file');
  assert.equal((await commands(page)).length, 1);
  // Another client chose the composited picture while the write was pending.
  await page.evaluate(locked => { fixture.state.data.cast.devices = {one: locked}; fixture.reject('cast_revision_conflict'); }, locked);
  await page.waitForFunction(selector => !document.querySelector(selector).hasAttribute('aria-busy'), MODE);
  await new Promise(resolve => setTimeout(resolve, 200));
  assert.equal((await commands(page)).length, 1, 'no retry for a locked device');
  assert.equal(await chosen(page), 'live');
  assert.equal(await page.locator(MODE).isDisabled(), true);
  assert.equal(await page.locator('#cast-error').isVisible(), false, 'not reported as a failure or a saved change');
  // Unlocked again: the stored preference was not rewritten.
  await device(unlocked)(page);
  assert.equal(await chosen(page), 'auto');
});

test('an unlocked conflict still retries exactly once; a locked delivery still allows switching the picture', async t => {
  const page = await openManage(t);
  await device(unlocked)(page);
  await page.locator(MODE).selectOption('live');
  await page.evaluate(() => fixture.reject('cast_revision_conflict'));
  await page.waitForFunction(() => fixture.calls.filter(call => call.path === '/api/cast/command').length === 2);
  assert.deepEqual((await commands(page)).map(call => [call.command, call.mode]), [['cast.set_device_mode', 'live'], ['cast.set_device_mode', 'live']]);
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(selector => !document.querySelector(selector).hasAttribute('aria-busy'), MODE);
  await device(locked)(page);
  await page.locator(PICTURE).selectOption('pure');
  const last = (await commands(page)).at(-1);
  assert.deepEqual([last.command, last.picture], ['cast.set_device_picture', 'pure']);
});

test('what does not work here can be picked, says why and is used only when wanted', async t => {
  const page = await openManage(t, {selfTest: true});
  const row = page.locator('[data-cast-device="one"]'), action = row.locator('[data-cast-notice]'), found = row.locator('.cast-found');
  const refused = () => page.evaluate(() => [...document.querySelectorAll('[data-cast-device="one"] [data-cast-choice] option[data-refused]')].map(option => option.text));
  const paint = (profile, machine = {refused: []}, device = {...unlocked, picture_automatic: true}) => page.evaluate(({device, profile, machine}) => fixture.update({cast: {devices: {one: device}, bit_rates: [8000, 4000, 12000], frame_rates: [30, 60], profiles: {one: profile}, machine}}), {device, profile, machine});
  await paint({tested: {composited: false, live: true, file: false}, refused: ['composited', 'transitions', 'file'], bit_rate: 8000, anyway: false});
  assert.deepEqual(await refused(), ['视频和合成过场（电视不支持）', '完整合成（电视不支持）', '整首（电视不支持）']);
  assert.equal(await found.innerText(), '电视不支持：视频和合成过场、完整合成、整首');
  assert.equal(await row.locator('[data-cast-compatibility-test]').innerText(), '重新测试');
  assert.equal((await state(page)).notice, null, 'nothing is said before one of them is picked');
  await page.locator(PICTURE).selectOption('composited');
  assert.deepEqual(await commands(page), []);
  assert.equal(await page.locator(PICTURE).inputValue(), 'auto', 'the choice in use stays');
  assert.deepEqual([(await state(page)).notice, (await state(page)).action], ['电视不支持“完整合成”，上次测试时未能播放。', '仍要使用']);
  await page.evaluate(() => fixture.language('en'));
  assert.equal((await state(page)).notice, dictionary.en['cast.refusedReceiver'].replace('{value}', dictionary.en['cast.picture.composited']));
  await page.evaluate(() => fixture.language('zh'));
  // Something that works ends the question.
  await page.locator(PICTURE).selectOption('pure');
  assert.equal((await commands(page)).at(-1).picture, 'pure');
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(selector => !document.querySelector(selector).hasAttribute('aria-busy'), PICTURE);
  assert.equal((await state(page)).notice, null);
  await page.locator(PICTURE).selectOption('composited');
  await action.click();
  assert.deepEqual((await commands(page)).at(-1), {command: 'cast.set_device_picture', device_key: 'one', picture: 'composited', revision: 5, anyway: true});
  await page.evaluate(locked => fixture.resolve({...structuredClone(fixture.state.data), cast: {...fixture.state.data.cast, devices: {one: {...locked, picture_automatic: false}}, profiles: {one: {tested: {composited: false}, refused: [], bit_rate: 8000, anyway: true}}}}), locked);
  await page.waitForFunction(() => !document.querySelector('[data-cast-notice]').hasAttribute('aria-busy'));
  assert.equal((await state(page)).notice, null);
  assert.equal(await page.locator(PICTURE).inputValue(), 'composited');
  assert.equal(await page.evaluate(() => fixture.messages.at(-1)), dictionary.zh['cast.deliveryLockedComposited'], 'a toast says that it is sent live');
  // A stored choice that a later test refused.
  await paint({tested: {composited: false}, refused: ['composited', 'transitions'], bit_rate: 8000, anyway: false}, {refused: []}, {...unlocked, picture: 'composited', picture_automatic: false});
  assert.equal((await state(page)).action, '仍要使用');
  await action.click();
  assert.equal((await commands(page)).at(-1).command, 'cast.use_anyway');
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(() => !document.querySelector('[data-cast-notice]').hasAttribute('aria-busy'));
  // The machine is too slow for every receiver; a rate that is not on offer is not mentioned.
  await paint({tested: {composited: true, live: true}, refused: [], anyway: false}, {refused: ['composited', 'transitions', '60']});
  assert.deepEqual(await refused(), ['视频和合成过场（本机性能不足）', '完整合成（本机性能不足）', '60 fps（本机性能不足）']);
  assert.equal(await found.innerText(), '本机性能不足：视频和合成过场、完整合成');
  await paint({tested: {composited: true, live: true}, refused: [], anyway: false}, {refused: ['60']});
  // Automatic never takes the composited picture, so the row says that it can be chosen.
  const invite = dictionary.zh['cast.compatibility.tryComposited'];
  assert.deepEqual([await found.innerText(), (await state(page)).notice], ['全部可用\n' + invite, null]);
  await paint({tested: {composited: true, live: true}, refused: [], anyway: false}, {refused: []}, {...unlocked, picture: 'composited', picture_automatic: false});
  assert.equal(await found.innerText(), '全部可用', 'nothing is offered to somebody who chose it');
  await paint({tested: {composited: null, live: true}, refused: [], anyway: false});
  assert.equal(await found.innerText(), '结果不完整，可重新测试');
  // Never tested: the row offers a test and nothing is refused.
  await page.evaluate(unlocked => fixture.update({cast: {devices: {one: unlocked}, profiles: {}, machine: {refused: []}}}), unlocked);
  assert.deepEqual([await found.innerText(), await row.locator('[data-cast-compatibility-test]').innerText(), await refused()], ['尚未测试', '开始测试', []]);
});

test('a composited picture that failed can be tried again, and a rate that was given up as well', async t => {
  const page = await openManage(t);
  const again = async (output, device, profile) => {
    await page.evaluate(({output, device, profile}) => fixture.update({cast: {connected: true, selected: 'one', devices: {one: device}, frame_rates: [30, 60], bit_rates: [8000, 12000], profiles: {one: profile}}, media_output: {...fixture.state.data.media_output, receiver_capabilities: null, composite_reason: null, composite_slower: false, ...output}}), {output, device, profile});
    const shown = await state(page);
    if (!shown.action) return [shown.notice, null];
    await page.locator('[data-cast-device="one"] [data-cast-notice]').click();
    const {command, picture, frame_rate} = (await commands(page)).at(-1);
    await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
    await page.waitForFunction(() => !document.querySelector('[data-cast-notice]').hasAttribute('aria-busy'));
    return [shown.notice, shown.action, command, picture ?? frame_rate];
  };
  const fallen = {...unlocked, picture: 'composited', effective_mode: 'live'}, rates = {refused: [], bit_rate: 12000, frame_rate: 60, automatic: {bit_rate: true, frame_rate: false}};
  const why = reason => dictionary.zh[`cast.compositeRefused.${reason}`];
  assert.deepEqual(await again({composite_reason: 'composite_timeout'}, {...fallen, picture_automatic: false}, rates), [why('composite_timeout'), '重试', 'cast.set_device_picture', 'composited']);
  assert.deepEqual(await again({composite_reason: 'receiver_rejected'}, {...fallen, picture_automatic: true}, rates), [why('receiver_rejected'), '重试', 'cast.set_device_picture', 'auto']);
  assert.deepEqual(await again({composite_reason: 'composite_unavailable'}, {...fallen, picture_automatic: false}, rates), [why('composite_unavailable'), null]);
  assert.deepEqual(await again({composite_slower: true}, {...locked, picture_automatic: false}, rates), ['60 fps 无法播放，本次使用 30 fps。', '重试', 'cast.set_device_frame_rate', 60]);
});

test('the keyboard steps through a closed list without sending every step, and keeps the focus', async t => {
  const page = await openManage(t);
  await page.evaluate(unlocked => fixture.update({cast: {devices: {one: {...unlocked, picture_automatic: true}}}}), unlocked);
  await page.locator(PICTURE).focus();
  for (let step = 0; step < 3; step++) await page.keyboard.press('ArrowDown');
  assert.deepEqual([await page.locator(PICTURE).inputValue(), await commands(page)], ['composited', []]);
  await page.waitForFunction(() => fixture.calls.some(call => call.path === '/api/cast/command'));
  assert.deepEqual((await commands(page)).map(call => call.picture), ['composited']);
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(selector => !document.querySelector(selector).hasAttribute('aria-busy'), PICTURE);
  assert.equal(await page.evaluate(selector => document.activeElement === document.querySelector(selector), PICTURE), true);
  // Leaving the list settles it at once.
  await page.keyboard.press('ArrowDown');
  await page.locator(MODE).focus();
  assert.equal((await commands(page)).length, 2);
});

test('an automatic picture shows what it became; bit rate and picture rate belong to a composited one', async t => {
  const page = await openManage(t);
  const row = page.locator('[data-cast-device="one"]'), choice = name => row.locator(`[data-cast-choice="${name}"]`);
  const names = name => choice(name).evaluate(select => [...select.options].map(option => option.text));
  const settled = name => page.waitForFunction(name => !document.querySelector(`[data-cast-device="one"] [data-cast-choice="${name}"]`).hasAttribute('aria-busy'), name);
  const paint = (device, profiles) => page.evaluate(({device, profiles}) => fixture.update({cast: {devices: {one: device}, bit_rates: [8000, 4000, 12000], frame_rates: [30, 60], profiles}}), {device, profiles});
  await paint({...unlocked, picture_automatic: true}, {});
  assert.equal(await choice('picture').inputValue(), 'auto');
  assert.equal(await row.locator('.cast-device-summary > span').first().innerText(), '整首 · 仅视频');
  assert.deepEqual([await choice('rate').isVisible(), await choice('frames').isVisible()], [false, false]);
  await paint({...locked, picture_automatic: true}, {});
  assert.equal(await choice('picture').inputValue(), 'auto');
  assert.equal(await row.locator('.cast-device-summary > span').first().innerText(), '实时 · 完整合成');
  await paint({...locked, picture_automatic: false}, {one: {bit_rate: 8000, frame_rate: 30, refused: [], automatic: {bit_rate: true, frame_rate: true}}});
  assert.equal(await choice('picture').inputValue(), 'composited');
  assert.deepEqual(await names('rate'), ['自动 · 8 Mbps', '4 Mbps', '8 Mbps', '12 Mbps']);
  assert.deepEqual([await choice('rate').inputValue(), await choice('frames').inputValue()], ['auto', 'auto']);
  await choice('rate').selectOption('12000');
  assert.deepEqual((await commands(page)).at(-1), {command: 'cast.set_device_bit_rate', device_key: 'one', bit_rate: 12000, revision: 5});
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await settled('rate');
  assert.deepEqual(await names('frames'), ['自动 · 30 fps', '30 fps', '60 fps']);
  await choice('frames').selectOption('60');
  assert.deepEqual((await commands(page)).at(-1), {command: 'cast.set_device_frame_rate', device_key: 'one', frame_rate: 60, revision: 5});
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await settled('frames');
  await paint(locked, {one: {bit_rate: 12000, frame_rate: 60, refused: [], automatic: {bit_rate: false, frame_rate: false}}});
  assert.deepEqual([await choice('rate').inputValue(), await choice('frames').inputValue()], ['12000', '60']);
  await choice('frames').selectOption('auto');
  assert.equal((await commands(page)).at(-1).frame_rate, 'auto');
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  // The choice stays when this connection could not keep it.
  await page.evaluate(() => fixture.update({cast: {selected: 'one', connected: true}, media_output: {...fixture.state.data.media_output, composite_slower: true}}));
  assert.equal((await state(page)).notice, '60 fps 无法播放，本次使用 30 fps。');
  // An encoder that makes one rate still fills its place, and says why.
  await page.evaluate(() => fixture.update({cast: {frame_rates: [30]}}));
  assert.deepEqual([await names('frames'), await choice('frames').inputValue(), await choice('frames').isDisabled()], [['30 fps'], '30', true]);
  await row.locator('[data-cast-field="frames"] .runtime-settings-select-shell').click();
  assert.equal(await page.evaluate(() => fixture.messages.at(-1)), '本机只能以 30 fps 合成画面。');
});

test('the size of a composited picture is a choice of the device', async t => {
  const page = await openManage(t);
  const row = page.locator('[data-cast-device="one"]'), size = row.locator('[data-cast-choice="size"]');
  const paint = (device, height) => page.evaluate(({device, height}) => fixture.update({cast: {devices: {one: device}, heights: [1080, 720], bit_rates: [8000], frame_rates: [30],
    profiles: {one: {bit_rate: 8000, frame_rate: 30, height: height || 1080, refused: [], automatic: {bit_rate: true, frame_rate: true, height: !height}}}}}), {device, height});
  for (const picture of ['pure', 'transitions']) {
    await paint({...unlocked, picture});
    assert.equal(await size.isVisible(), false, `${picture}: songs keep their own size`);
  }
  await paint(locked);
  assert.deepEqual(await size.evaluate(select => [...select.options].map(option => option.text)), ['自动 · 1080p', '1080p', '720p']);
  assert.equal(await size.inputValue(), 'auto');
  await size.selectOption('720');
  assert.deepEqual((await commands(page)).at(-1), {command: 'cast.set_device_height', device_key: 'one', height: 720, revision: 5});
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await paint(locked, 720);
  assert.equal(await size.inputValue(), '720');
});

test('how a delay is applied stands with the connected device, only while its live output runs', async t => {
  const page = await openManage(t);
  const choice = key => page.locator(`[data-cast-device="${key}"] [data-cast-choice="offset"]`);
  const output = (patch, cast = {}) => page.evaluate(({patch, cast, locked}) => fixture.update({cast: {phase: 'active', connected: true, selected: 'one', output_enabled: true, devices: {one: locked}, ...cast},
    media_output: {...fixture.state.data.media_output, target: 'cast', delivery_mode: 'live', pipeline_level: 'L2', offset_mode: 'splice', ...patch}}), {patch, cast, locked});
  await output({target: 'local'});
  assert.equal(await choice('one').isVisible(), false, 'local playback follows at once');
  await output({delivery_mode: 'file'});
  assert.equal(await choice('one').isVisible(), false, 'a whole song is made again');
  await output({});
  assert.deepEqual([await choice('one').isVisible(), await choice('one').inputValue()], [true, 'splice']);
  await choice('one').selectOption('gradual');
  assert.deepEqual(await page.evaluate(() => { const {path, payload} = fixture.calls.at(-1); return {path, payload}; }), {path: '/api/player/output', payload: {offset_mode: 'gradual'}});
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await output({offset_mode: 'gradual', pipeline_level: null});
  assert.deepEqual([await choice('one').inputValue(), await choice('one').isDisabled()], ['gradual', true]);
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
  await page.locator('#cast-trouble > summary').click();
  await report({frame_rate: 30});
  assert.equal(await page.locator('#cast-mark-problem').isVisible(), false, 'the suggestion takes the place of the question');
  await page.waitForFunction(() => document.activeElement.id === 'cast-safer-apply');
  assert.equal(await page.locator('#cast-safer-apply').innerText(), '改用“30 fps”');
  await page.locator('#cast-safer-apply').click();
  assert.equal((await commands(page)).at(-1).frame_rate, 30);
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(() => document.querySelector('#cast-safer').hidden);
  // The focus goes back to the button that made the suggestion.
  await page.waitForFunction(() => document.activeElement.id === 'cast-mark-problem');
  await report({picture: 'pure'});
  assert.equal(await page.locator('#cast-safer-apply').innerText(), '改用“仅视频”');
  await page.locator('#cast-safer-apply').click();
  const last = (await commands(page)).at(-1);
  assert.deepEqual([last.command, last.device_key, last.picture], ['cast.set_device_picture', 'one', 'pure']);
  await page.evaluate(() => fixture.resolve(structuredClone(fixture.state.data)));
  await page.waitForFunction(() => document.querySelector('#cast-safer').hidden);
  // Another output: the offer no longer fits.
  await report({mode: 'file'});
  assert.equal(await page.locator('#cast-safer-apply').innerText(), '改用“整首”');
  await page.evaluate(() => fixture.update({cast: {effective_mode: 'file'}}));
  assert.equal(await page.locator('#cast-safer').isVisible(), false);
  // Nothing simpler is left.
  await report(null);
  assert.equal(await page.locator('#cast-safer').isVisible(), false);
});

test('a late reply older than a newer locked snapshot does not unlock the row', async t => {
  const page = await openManage(t);
  await device(unlocked)(page);
  await page.locator(MODE).selectOption('file');
  const stale = await page.evaluate(unlocked => ({...structuredClone(fixture.state.data), cast: {...fixture.state.data.cast, devices: {one: {...unlocked, mode: 'file'}}}, state_revision: 6, revision: 6}), unlocked);
  await page.evaluate(locked => { fixture.update({state_revision: 9, revision: 9, cast: {devices: {one: locked}}}); }, locked);
  await page.evaluate(stale => fixture.resolve(stale), stale);
  await page.waitForFunction(selector => !document.querySelector(selector).hasAttribute('aria-busy'), MODE);
  assert.equal(await chosen(page), 'live');
  assert.equal(await page.locator(MODE).isDisabled(), true);
});

test('one row moves between unlocked and locked in place, with the exact look and description', async t => {
  const page = await openManage(t);
  await page.evaluate(selector => { window.modeChoice = document.querySelector(selector); window.liveOption = modeChoice.querySelector('[value="live"]'); }, MODE);
  const snapshot = async () => ({same: await page.evaluate(selector => modeChoice === document.querySelector(selector) && liveOption === modeChoice.querySelector('[value="live"]'), MODE), ...await state(page)});
  for (const [shape, expected] of [[unlocked, ['auto', false, 1]], [locked, ['live', true, 0.48]], [unlocked, ['auto', false, 1]]]) {
    await device(shape)(page);
    const {same, mode} = await snapshot();
    assert.equal(same, true);
    assert.deepEqual([mode.value, mode.disabled, mode.opacity], expected);
  }
});

test('the selected receiver says why a composited picture fell back and what it lacks', async t => {
  const page = await openManage(t);
  await page.evaluate(locked => fixture.update({cast: {connected: true, selected: 'one', devices: {one: locked}},
    media_output: {composite_reason: 'receiver_rejected', receiver_capabilities: {missing: {composited: []}}}}), locked);
  const hint = page.locator('[data-cast-device="one"] .cast-notice > p');
  assert.equal(await hint.textContent(), dictionary.zh['cast.compositeRefused.receiver_rejected']);
  await page.evaluate(() => fixture.update({media_output: {composite_reason: null, receiver_capabilities: {missing: {composited: ['mpeg2']}}}}));
  assert.equal(await hint.textContent(), dictionary.zh['cast.capability.missingComposited'].replace('{list}', dictionary.zh['cast.capability.mpeg2'] || 'cast.capability.mpeg2'));
  await page.evaluate(() => fixture.update({media_output: {composite_reason: null, receiver_capabilities: {missing: {composited: []}}}}));
  assert.equal(await hint.isVisible(), false);
});

test('a focused delivery choice that becomes locked leaves keyboard focus inside the dialog; keys do nothing on it', async t => {
  const page = await openManage(t);
  await device(unlocked)(page);
  await page.locator(MODE).focus();
  await device(locked)(page);
  for (const key of ['Enter', 'Space']) await page.keyboard.press(key);
  assert.equal((await commands(page)).length, 0);
  for (const key of ['Tab', 'Shift+Tab']) {
    await page.keyboard.press(key);
    const inside = await page.evaluate(() => { const active = document.activeElement; return Boolean(active && document.getElementById('cast-modal').contains(active) && !active.disabled); });
    assert.equal(inside, true, `${key} lands on an enabled control in the dialog`);
  }
});
