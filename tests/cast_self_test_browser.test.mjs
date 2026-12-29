// The compatibility test behind the opener of a device row; the row itself is covered in cast_browser.
import assert from 'node:assert/strict';
import { readFileSync, mkdirSync } from 'node:fs';
import test from 'node:test';
import { chromium } from 'playwright';

const read = name => readFileSync(new URL(`../static/${name}`, import.meta.url), 'utf8');
const dictionary = JSON.parse(read('i18n.json')).languages;
// The Host's own formatter, so plural and value templates read here as they do in the app.
const hostText = /\nfunction t\(key[\s\S]*?\r?\n\}/.exec(read('app.js'))[0];
test('cast and compatibility translations retain Unicode and intentional question marks', () => {
  const codecLabels = {'cast.capability.ts':'MPEG-TS','cast.capability.h264':'H.264','cast.capability.mpeg2':'MPEG-2','cast.capability.mp4':'MP4','cast.frames.value':'{count} fps','cast.frames.each':'{count} fps'};
  for (const language of ['zh', 'en', 'ja']) for (const [key, value] of Object.entries(dictionary[language])) {
    if (key.startsWith('cast.') || ['cast.manualAddress','cast.addressConfirmed','cast.manualAddressHint','mediaOutput.dspUnavailable'].includes(key)) {
      assert.doesNotMatch(value, /\?\?|\uFFFD|\?(?!$)/, key);
      if (Object.hasOwn(codecLabels,key)) assert.equal(value,codecLabels[key],key);
      else if (language !== 'en') assert.match(value, /[\u3040-\u9fff]/, key);
      if (key.startsWith('cast.test.cell.')) assert.match(value, /×/, key);
      if (key.startsWith('cast.test.stage.')) assert.doesNotMatch(value, /^S\d/, key);
      // Busy/close reuse cast.working and common.close; no unused cast.test copies.
      assert.ok(!['cast.test.busy', 'cast.test.close'].includes(key), key);
    }
  }
});
async function open(t, width = 700, language = 'zh', hasTouch = true, share = false, save = true) {
  const browser = await chromium.launch({ headless: true });
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width, height: 800 }, hasTouch });
  const errors = []; page.on('pageerror', e => errors.push(e.message)); t.after(() => assert.deepEqual(errors, []));
  const trigger = '<button type="button" class="toolbar-button cast-action" data-cast-compatibility-test>Test</button>';
  await page.setContent(`<style>${read('accent-palette.css')}\n${read('styles.css')}\n${read('ui-surfaces.css')}\n${read('cast-ui.css')}</style><div class="cast-device">${trigger}<button id="cast-close">Close</button></div><button id="cast-open">Manage</button><video id="retained-video"></video>`);
  await page.addScriptTag({ content: read('export-guard.js') });
  await page.addScriptTag({ content: read('cast-self-test.js') });
  await page.addScriptTag({ content: `globalThis.hostText = (state => { ${hostText}; return t; })(${JSON.stringify({ language, translations: dictionary })});` });
  await page.evaluate(({ language, share, save }) => {
    const state = { cast: { phase: 'idle', renderers: [{ device_key: 'one', label: 'Living room' }], self_test: {} } };
    const calls = [], pending = new Map(), errors = [], rejections = new Map(), translations = [];
    let copied = '', saved = false;
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: text => { copied = text; return new Promise(resolve => pending.set('copy', resolve)); } } });
    const report = { diagnostics: { cast_self_test: { schema_version: 1, conclusion: { decision_row: 2 }, cells: [] } }, text: 'Safe diagnostic summary' };
    const controller = BilikaraCastSelfTest.create({
      snapshot: () => state, translate: (key, values) => { translations.push(key); return hostText(key, values); },
      externalScreenChanging: () => false, castBusy: () => false, closeExternalScreen: async () => {}, disconnect: async () => {},
      refresh: async () => controller.render(), error: message => errors.push(message),
      post: async (path, payload) => { calls.push({ path, payload }); return new Promise((resolve, reject) => { pending.set(path.split('/').at(-1), resolve); rejections.set(path.split('/').at(-1), reject); }); },
      getReport: async () => { fixture.reads += 1; const {report, unreadable} = fixture; await fixture.reading; if (unreadable) throw new Error('private native detail'); return report; },
      saveReport: !save ? null : () => new Promise((resolve, reject) => { rejections.set('save', reject); pending.set('save', result => { saved = result !== 'cancelled'; resolve(result || 'saved'); }); }),
      shareReport: share ? anchor => new Promise((resolve,reject) => {
        calls.push({share:true,anchored:anchor===document.querySelector('[data-test-share]')});
        rejections.set('share',reject);pending.set('share',resolve);
      }) : null,
    });
    document.querySelector('[data-cast-compatibility-test]').addEventListener('click', event => controller.open(event.currentTarget, 'one'));
    window.fixture = { state, calls, errors, report, reads: 0, unreadable: false, translations, video: document.querySelector('video'),
      update(test) { Object.assign(state.cast.self_test, test); controller.render(); },
      resolve(action, result) { const resolve = pending.get(action); if (!resolve) throw new Error(`Not pending: ${action}`); pending.delete(action); resolve(result); },
      reject(action) { rejections.get(action)(new Error('private native detail')); },
      copied: () => copied, saved: () => saved,
      timeout() { setTimeout(() => { this.update({ cell: 'file_b', question: true }); }, 60000); },
    };
  }, { language, share, save });
  await page.locator('[data-cast-compatibility-test]').click();
  return page;
}

for (const language of ['zh', 'en', 'ja']) test(`self-test reuses shared close and busy labels ${language}`, async t => {
  const page = await open(t, 700, language);
  assert.equal(await page.locator('[data-test-close]').getAttribute('aria-label'), dictionary[language]['common.close']);
  await page.locator('[data-test-start]').click();
  assert.equal(await page.locator('[data-test-start]').innerText(), dictionary[language]['cast.working']);
  const translated = await page.evaluate(() => fixture.translations);
  assert.equal(translated.includes('cast.test.close') || translated.includes('cast.test.busy'), false);
  assert.ok(translated.includes('common.close') && translated.includes('cast.working'));
  await page.evaluate(() => fixture.resolve('start'));
  await page.waitForFunction(() => !document.querySelector('[data-test-start]').hasAttribute('aria-busy'));
});

test('closing compatibility dialog restores Manage focus when its receiver row disappears', async t => {
  const page = await open(t);
  for (const method of ['button', 'escape']) {
    await page.locator('.cast-device').evaluate(node => { fixture.detachedRow = node; node.remove(); });
    if (method === 'button') await page.locator('[data-test-close]').click();
    else await page.keyboard.press('Escape');
    assert.equal(await page.locator('#cast-self-test').evaluate(node => node.open), false);
    assert.equal(await page.evaluate(() => document.activeElement === document.getElementById('cast-open')), true, method);
    if (method === 'button') {
      await page.evaluate(() => document.body.prepend(fixture.detachedRow));
      await page.locator('[data-cast-compatibility-test]').click();
    }
  }
});

test('compatibility dialog guards async actions, preserves drafts, copies and saves', async t => {
  const page = await open(t);
  await page.clock.install();
  await page.locator('[data-test-device]').selectOption('one');
  await page.locator('[data-test-start]').click();
  await page.waitForFunction(() => fixture.calls.length === 1);
  assert.equal(await page.locator('[data-test-start]').getAttribute('aria-busy'), 'true');
  assert.equal(await page.locator('[data-test-start]').isDisabled(), true);
  await page.clock.fastForward(500);
  assert.equal(await page.locator('[data-test-start]').getAttribute('aria-busy'), 'true');
  await page.locator('[data-test-start]').dispatchEvent('click');
  assert.equal(await page.evaluate(() => fixture.calls.length), 1);
  await page.evaluate(() => { fixture.update({ generation: 1, running: true, stage: 's6', cell: 'file_a', question_id: 4, question: true, ask_sync: true }); fixture.resolve('start'); });
  await page.locator('input[name="cast-test-video"][value="normal"]').check();
  await page.locator('input[name="cast-test-audio"][value="yes"]').check();
  await page.locator('input[name="cast-test-synchronized"][value="yes"]').check();
  await page.evaluate(() => fixture.update({ stage: 's6' }));
  assert.equal(await page.locator('input[name="cast-test-video"][value="normal"]').isChecked(), true);
  await page.locator('[data-test-submit]').click();
  await page.waitForFunction(() => fixture.calls.length === 2);
  assert.equal(await page.locator('[data-test-submit]').getAttribute('aria-busy'), 'true');
  const answer = await page.evaluate(() => fixture.calls.at(-1).payload);
  assert.deepEqual(answer, { generation: 1, cell: 'file_a', question_id: 4, answers: { video: 'normal', audio: 'yes', synchronized: 'yes' } });
  await page.evaluate(() => { fixture.update({ question: false }); fixture.resolve('answer'); });
  await page.evaluate(() => fixture.update({ running: false, report_available: true, stage: 's7' }));
  await page.waitForFunction(() => document.querySelector('[data-test-summary]').textContent.includes('Safe diagnostic'));
  await page.locator('[data-test-copy]').click();
  await page.waitForFunction(() => fixture.copied().length > 0);
  assert.equal(await page.locator('[data-test-copy]').getAttribute('aria-busy'), 'true');
  assert.equal(await page.evaluate(() => fixture.copied()), 'Safe diagnostic summary\n\n' + JSON.stringify({ diagnostics: { cast_self_test: { schema_version: 1, conclusion: { decision_row: 2 }, cells: [] } } }, null, 2));
  await page.evaluate(() => fixture.resolve('copy'));
  await page.waitForFunction(text => document.querySelector('[data-test-export-status]').textContent === text, dictionary.zh['cast.test.copied']);
  await page.locator('[data-test-save]').click();
  assert.equal(await page.locator('[data-test-save]').getAttribute('aria-busy'), 'true');
  await page.evaluate(() => fixture.resolve('save'));
  await page.waitForFunction(() => fixture.saved());
  await page.waitForFunction(text => document.querySelector('[data-test-export-status]').textContent === text, dictionary.zh['cast.test.saved']);
  assert.equal(await page.evaluate(() => fixture.video === document.querySelector('video')), true);
  assert.deepEqual(await page.evaluate(() => fixture.errors), []);
});

test('numbered pictures ask what was seen and answer for picture and size', async t => {
  const page = await open(t);
  const shown = () => page.evaluate(() => [...document.querySelectorAll('[data-answer]')].filter(n => n.getClientRects().length).map(n => n.dataset.answer));
  const ask = update => page.evaluate(update => fixture.update({ generation: 1, running: true, stage: 's6', question: true, ask_sync: false, ...update }), update);
  const answer = async () => {
    await page.locator('[data-test-submit]').click();
    const { payload } = await page.evaluate(() => fixture.calls.at(-1));
    await page.evaluate(() => fixture.resolve('answer'));
    return payload.answers;
  };
  await ask({ cell: 'composited', question_id: 1, numbers: 2, silent: false });
  assert.deepEqual(await shown(), ['numbers', 'audio']);
  // While a question waits it stands alone, and both actions stand in one row.
  assert.equal(await page.locator('[data-test-intro]').isVisible(), false);
  assert.equal(await page.locator('[data-test-retention]').isVisible(), false);
  assert.equal(await page.locator('[data-test-now]').isVisible(), false);
  const [cancel, submit] = await Promise.all(['cancel', 'submit'].map(name => page.locator(`[data-test-${name}]`).boundingBox()));
  assert.ok(Math.abs(cancel.y - submit.y) < 1 && Math.abs(cancel.width - submit.width) < 1 && cancel.x < submit.x, JSON.stringify([cancel, submit]));
  await page.locator('[data-answer="numbers"] [value="one"]').check();
  assert.equal(await page.locator('[data-test-submit]').isDisabled(), true, 'sound is not answered yet');
  await page.locator('[data-answer="audio"] [value="yes"]').check();
  assert.deepEqual(await answer(), { video: 'normal', audio: 'yes', synchronized: 'unanswered', numbers: 1 });
  await ask({ question_id: 2 });
  await page.locator('[data-answer="numbers"] [value="both"]').check();
  await page.locator('[data-answer="audio"] [value="yes"]').check();
  assert.equal((await answer()).numbers, 2);
  // Without a song: no sound to ask about; a single number has no second one.
  await ask({ question_id: 3, numbers: 1, silent: true });
  assert.deepEqual(await shown(), ['numbers']);
  assert.equal(await page.locator('[data-answer="numbers"] [value="both"]').isVisible(), false);
  await page.locator('[data-answer="numbers"] [value="none"]').check();
  assert.deepEqual(await answer(), { video: 'black', audio: 'unanswered', synchronized: 'unanswered' });
  // A song asks for the picture itself, as before.
  await ask({ cell: 'live_a', question_id: 4, silent: true });
  assert.deepEqual(await shown(), ['video', 'audio']);
});

test('before each part the dialog says to look at the television and what will appear', async t => {
  const page = await open(t, 390), words = key => dictionary.zh[`cast.test.${key}`];
  const read = async update => {
    await page.evaluate(update => fixture.update({ generation: 1, running: true, stage: 's6', question: false, showing: false, ...update }), update);
    return page.evaluate(() => ({ look: document.querySelector('[data-test-now]').classList.contains('is-look'), screen: document.querySelector('[data-test-screen]').getClientRects().length > 0,
      text: ['', '-detail', '-wait'].map(name => document.querySelector(`[data-test-status${name}]`)).filter(n => n.getClientRects().length).map(n => n.textContent) }));
  };
  assert.deepEqual(await read({ stage: 's1' }), { look: false, screen: false, text: [words('preparing'), words('stage.s1')] });
  assert.deepEqual(await read({ cell: 'composited' }), { look: false, screen: false, text: [words('next')] });
  const look = (...lines) => ({ look: true, screen: true, text: [words('look'), lines.map(words).join('\n'), words('look.wait')] });
  assert.deepEqual(await read({ cell: 'composited', showing: true, numbers: 2, silent: false }), look('look.numbers', 'look.sound'));
  assert.deepEqual(await read({ cell: 'composited', showing: true, numbers: 1, silent: true }), look('look.number'));
  assert.deepEqual(await read({ cell: 'live_a', showing: true }), look('look.song', 'look.both'));
  assert.deepEqual(await read({ cell: 'file_mp4_a', showing: true }), look('look.again', 'look.both'));
  assert.deepEqual(await read({ cell: 'file_b', showing: true }), look('look.sample', 'look.both'));
  // The question takes the place of the call, and an answer ends both.
  assert.deepEqual((await read({ cell: 'file_b', showing: true, question: true, question_id: 7 })).text, []);
  assert.deepEqual((await read({ cell: 'file_b' })).text, [words('next')]);
});

test('the end says one thing: a song that did not play is not called a success', async t => {
  const page = await open(t, 390);
  const facts = { composited: true, size_change: true, live: true, file: true, mp4: null };
  await page.evaluate(facts => {
    Object.assign(fixture.report.diagnostics.cast_self_test, { receiver: facts, conclusion: { decision_row: 4 }, cells: [{ cell: 'live_a', skip_reason: null }, { cell: 'live_b', skip_reason: null }] });
    fixture.update({ generation: 1, running: true, stage: 's7', cell: 'file_b', handoff_available: true, registration_attempted: true, registered: true });
  }, facts);
  // The verdict is there while the choice is offered, without the report's details.
  const verdict = text => dictionary.zh['cast.test.verdict'].replace('{found}', text);
  await page.waitForFunction(text => document.querySelector('[data-test-status]').textContent === text, verdict(dictionary.zh['cast.test.songOnly']));
  assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('#cast-self-test footer button')].filter(n => n.getClientRects().length).map(n => n.textContent)),
    [dictionary.zh['cast.test.finish'], dictionary.zh['cast.test.continue']]);
  for (const hidden of ['details', 'machine', 'registration', 'retention', 'device']) assert.equal(await page.locator(`[data-test-${hidden}]`).isVisible(), false, hidden);
  await page.evaluate(() => { fixture.report.diagnostics.cast_self_test.conclusion.decision_row = 2; fixture.update({ running: false, handoff_available: false, report_available: true }); });
  await page.waitForFunction(text => document.querySelector('[data-test-status]').textContent === text, verdict(dictionary.zh['cast.compatibility.all']));
  // What Automatic never takes is named once, unless this machine is too slow for it.
  const invite = page.locator('[data-test-invite]');
  assert.equal(await invite.textContent(), dictionary.zh['cast.compatibility.tryComposited']);
  assert.equal(await invite.isVisible(), true);
  await page.evaluate(() => { fixture.state.cast.machine = {refused: ['composited']}; fixture.update({}); });
  await invite.waitFor({state: 'hidden'});
  // Without a cached song only the sample was played, and no song is blamed.
  await page.evaluate(() => { Object.assign(fixture.report.diagnostics.cast_self_test, { conclusion: { decision_row: 4 }, cells: [{ cell: 'live_a', skip_reason: 'no_cached_song' }, { cell: 'file_a', skip_reason: 'no_cached_song' }, { cell: 'live_b', skip_reason: null }] }); fixture.update({ generation: 2 }); });
  await page.waitForFunction(text => document.querySelector('[data-test-result]').textContent === text, dictionary.zh['cast.test.result.sample']);
  assert.equal(await page.locator('[data-test-status]').textContent(), verdict(dictionary.zh['cast.compatibility.all']));
  // The raw facts wait behind one row, closed.
  assert.equal(await page.locator('[data-test-details]').isVisible(), true);
  assert.equal(await page.locator('[data-test-summary]').isVisible(), false);
  // Beside the verdict stands the device it is about; another one can be chosen.
  assert.equal(await page.locator('[data-test-device]').isVisible(), true);
});

test('the test takes the place of the dialog it was opened from', async t => {
  const page = await open(t, 390);
  await page.evaluate(() => document.body.insertAdjacentHTML('afterbegin', '<div id="cast-modal"><div class="cast-card">Devices</div></div>'));
  const shown = () => page.locator('#cast-modal .cast-card').evaluate(node => getComputedStyle(node).visibility);
  assert.equal(await shown(), 'hidden');
  await page.locator('[data-test-close]').click();
  assert.equal(await shown(), 'visible');
});

test('the result names what works here and how fast this machine is', async t => {
  const page = await open(t);
  await page.evaluate(() => {
    fixture.report.diagnostics.cast_self_test.receiver = { composited: true, size_change: false, live: true, file: null, mp4: null };
    fixture.report.diagnostics.cast_self_test.environment = { machine: { encoder: 'mpeg2_software', height: 720, fps: 30, speed_milli: 5228, speed: 'ample' } };
    fixture.update({ generation: 1, running: false, report_available: true });
  });
  await page.waitForFunction(text => document.querySelector('[data-test-status]').textContent === text, dictionary.zh['cast.test.verdict'].replace('{found}', dictionary.zh['cast.compatibility.all']));
  const texts = await page.evaluate(dictionary => {
    const translate = (key, values = {}) => Object.entries(values).reduce((text, [name, value]) => text.replaceAll(`{${name}}`, value), dictionary[key]);
    const { receiver, environment } = fixture.report.diagnostics.cast_self_test;
    return [BilikaraCastSelfTest.findings(translate, receiver), BilikaraCastSelfTest.machine(translate, environment.machine), BilikaraCastSelfTest.machine(translate, { ...environment.machine, encoder: 'videotoolbox', height: 1080 }), BilikaraCastSelfTest.machine(translate, null), BilikaraCastSelfTest.findings(translate, null)];
  }, dictionary.zh);
  assert.deepEqual(texts, ['全部可用',
    // MPEG-2 stays at 30.
    '本机合成：软件编码，720P 30 fps，约为播放速度的 5.2 倍。可以使用“完整合成”。',
    '本机合成：硬件编码，1080P 30 fps，约为播放速度的 5.2 倍。性能充足，可以使用“完整合成”和 60 fps。', dictionary.zh['cast.machine.none'], '']);
  assert.equal(await page.locator('[data-test-machine]').isVisible(), true);
});

test('a phone names its chip and what its encoder manages', async t => {
  const page = await open(t);
  const of = value => page.evaluate(([dictionary, value]) => {
    const translate = (key, values = {}) => Object.entries(values).reduce((text, [name, value]) => text.replaceAll(`{${name}}`, value), dictionary[key]);
    return BilikaraCastSelfTest.machine(translate, value);
  }, [dictionary.zh, value]);
  assert.equal(await of({ chip: 'QTI SM8550', hardware: true, fps30: true, fps60: true, speed: 'ample' }), '本机：QTI SM8550。支持 1080P 60 fps 硬件编码。性能充足，可以使用“完整合成”和 60 fps。');
  assert.equal(await of({ chip: 'kirin990', hardware: null, fps30: true, fps60: null, speed: 'enough' }), '本机：kirin990。支持 1080P 30 fps 编码。可以使用“完整合成”。');
  assert.equal(await of({ chip: '', hardware: null, fps30: null, fps60: null, speed: null }), dictionary.zh['cast.machine.unknown']);
  assert.equal(await of({ chip: 'chip', hardware: false, fps30: true, fps60: false, speed: 'too_slow' }), '本机：chip。' + dictionary.zh['cast.machine.too_slow']);
});

test('server question timeout advances without a fabricated answer and cancel stays guarded', async t => {
  const page = await open(t);
  await page.clock.install();
  await page.evaluate(() => { fixture.update({ generation: 1, running: true, stage: 's6', cell: 'file_a', question: true }); fixture.timeout(); });
  await page.clock.fastForward(60000);
  assert.equal(await page.evaluate(() => fixture.state.cast.self_test.cell), 'file_b');
  assert.deepEqual(await page.evaluate(() => fixture.calls), []);
  await page.locator('[data-test-cancel]').click();
  assert.equal(await page.locator('[data-test-cancel]').getAttribute('aria-busy'), 'true');
  await page.evaluate(() => { fixture.update({ running: false, question: false }); fixture.resolve('cancel'); });
  await page.waitForFunction(() => !document.querySelector('[data-test-cancel]').hasAttribute('aria-busy'));
  assert.equal(await page.locator('[data-test-questions]').isVisible(), false);
});

test('save cancellation and failure restore controls without leaking native details', async t => {
  const page = await open(t);
  await page.evaluate(() => fixture.update({ generation: 1, report_available: true }));
  await page.waitForFunction(() => !document.querySelector('[data-test-save]').disabled);
  await page.locator('[data-test-save]').click();
  await page.evaluate(() => fixture.resolve('save', 'cancelled'));
  await page.waitForFunction(() => !document.querySelector('[data-test-save]').hasAttribute('aria-busy'));
  assert.equal(await page.evaluate(() => fixture.saved()), false);
  assert.deepEqual(await page.evaluate(() => fixture.errors), []);
  await page.locator('[data-test-save]').click();
  await page.evaluate(() => fixture.reject('save'));
  await page.waitForFunction(text => document.querySelector('[data-test-export-status]').textContent === text, dictionary.zh['cast.test.saveFailed']);
  assert.deepEqual(await page.evaluate(() => fixture.errors), []);
  assert.equal(await page.locator('[data-test-save]').isDisabled(), false);
  assert.equal(await page.locator('[data-test-share]').isVisible(), false,'share is absent without a platform adapter');
});

test('a page that cannot save a file offers only copying and system sharing', async t => {
  const page = await open(t, 360, 'zh', true, true, false);
  await page.evaluate(() => fixture.update({ generation: 1, report_available: true }));
  await page.locator('[data-test-share]').waitFor();
  assert.equal(await page.locator('[data-test-copy]').isVisible(), true);
  assert.equal(await page.locator('[data-test-save]').isVisible(), false);
});

test('native report sharing retains its anchor, guards sibling actions and distinguishes cancel/failure', async t => {
  const page = await open(t,320,'ja',true,true);
  await page.evaluate(()=>fixture.update({generation:1,report_available:true}));
  await page.waitForFunction(()=>!document.querySelector('[data-test-share]').disabled);
  for(const result of ['cancelled','shared','failed']){
    await page.locator('[data-test-share]').click();
    assert.equal(await page.locator('[data-test-share]').getAttribute('aria-busy'),'true');
    assert.equal(await page.locator('[data-test-save]').isDisabled(),true);
    assert.equal(await page.locator('[data-test-copy]').isDisabled(),true);
    assert.ok(await page.evaluate(()=>fixture.calls.at(-1).anchored));
    const count=await page.evaluate(()=>fixture.calls.length);
    await page.locator('[data-test-share]').dispatchEvent('click');
    assert.equal(await page.evaluate(()=>fixture.calls.length),count);
    if(result==='failed')await page.evaluate(()=>fixture.reject('share'));
    else await page.evaluate(result=>fixture.resolve('share',result),result);
    await page.waitForFunction(()=>!document.querySelector('[data-test-share]').hasAttribute('aria-busy'));
    assert.equal(await page.locator('[data-test-export-status]').textContent(),result==='cancelled'?'':dictionary.ja[result==='shared'?'cast.test.shared':'cast.test.shareFailed']);
    assert.doesNotMatch(await page.locator('body').innerText(),/private native detail/);
  }
  const layout=await page.locator('#cast-self-test footer button:visible').evaluateAll(nodes=>nodes.map(n=>{const r=n.getBoundingClientRect();return {h:r.height,l:r.left,r:r.right};}));
  assert.ok(layout.every(r=>r.h>=44&&r.l>=0&&r.r<=321),JSON.stringify(layout));
});

test('device-row self-test reuses its prepared renderer without a second QR authorization input', async t => {
  const page = await open(t);
  assert.equal(await page.locator('[data-test-device]').inputValue(), 'one');
  assert.equal(await page.locator('input[type=url]').count(), 0);
  assert.deepEqual(await page.locator('[data-test-device] option').evaluateAll(options => options.map(option => option.value)), ['', 'one']);
  await page.locator('[data-test-start]').click();
  await page.waitForFunction(() => fixture.calls.length === 1);
  assert.deepEqual(await page.evaluate(() => fixture.calls), [{path:'/api/cast/self-test/start', payload:{generation:undefined,device_key:'one'}}]);
  assert.deepEqual(await page.evaluate(() => fixture.errors), []);
  await page.evaluate(() => fixture.resolve('start'));
  await page.waitForFunction(() => !document.querySelector('[data-test-start]').hasAttribute('aria-busy'));
  assert.equal(await page.locator('[data-test-start]').isDisabled(), false);
});

test('a finished test belongs to its receiver and never shows under another one', async t => {
  const page = await open(t);
  await page.evaluate(() => { fixture.state.cast.renderers.push({device_key: 'two', label: 'Bedroom'}); fixture.state.cast.selected = 'one';
    fixture.update({generation: 1, running: true, stage: 's1'});
    // Another receiver was connected since: the Host says which one it tested.
    fixture.update({running: false, report_available: true, device_key: 'one'}); fixture.state.cast.selected = 'two'; fixture.update({registration_attempted: true, purek_room_unmatched: true}); });
  await page.waitForFunction(() => document.querySelector('[data-test-summary]').textContent === 'Safe diagnostic summary');
  const context = () => page.locator('[data-test-room]').isVisible();
  assert.equal(await context(), true);
  const seen = () => page.evaluate(() => ({summary: document.querySelector('[data-test-details]').hidden, result: document.querySelector('[data-test-result]').textContent !== '',
    copy: document.querySelector('[data-test-copy]').hidden, status: document.querySelector('[data-test-status]').textContent, start: document.querySelector('[data-test-start]').textContent}));
  const text = key => dictionary.zh[`cast.test.${key}`];
  const finished = {summary: false, result: true, copy: false, status: text('complete'), start: text('retest')};
  assert.deepEqual(await seen(), finished);
  await page.locator('[data-test-device]').selectOption('two');
  assert.deepEqual(await seen(), {summary: true, result: false, copy: true, status: '', start: text('start')});
  assert.equal(await context(), false, 'nor what happened during its test');
  await page.locator('[data-test-device]').selectOption('one');
  assert.deepEqual(await seen(), finished);
  // A start that is refused leaves the result with the receiver it came from.
  await page.locator('[data-test-device]').selectOption('two');
  await page.locator('[data-test-start]').click(); await page.waitForFunction(() => fixture.calls.length === 1);
  await page.evaluate(() => fixture.reject('start')); await page.waitForFunction(() => !document.querySelector('[data-test-start]').hasAttribute('aria-busy'));
  assert.deepEqual(await seen(), {summary: true, result: false, copy: true, status: '', start: text('start')});
  await page.locator('[data-test-device]').selectOption('one');
  assert.deepEqual(await seen(), finished);
});

const lastResult = page => page.evaluate(() => ({summary: document.querySelector('[data-test-summary]').textContent, copy: !document.querySelector('[data-test-copy]').hidden,
  tip: document.querySelector('[data-test-export-status]').textContent, start: document.querySelector('[data-test-start]').textContent}));
const settledStart = page => page.waitForFunction(() => !document.querySelector('[data-test-start]').hasAttribute('aria-busy'));
const testText = key => dictionary.zh[`cast.test.${key}`];

test('a test whose start reply was lost never shows or copies the one before', async t => {
  const page = await open(t);
  const finish = () => page.evaluate(() => fixture.update({running: false, report_available: true}));
  await page.evaluate(() => { fixture.state.cast.renderers.push({device_key: 'two', label: 'Bedroom'});
    fixture.report = {...fixture.report, text: 'Living room report'};
    fixture.update({generation: 1, running: true, device_key: 'one'}); });
  await finish(); await page.waitForFunction(() => document.querySelector('[data-test-summary]').textContent === 'Living room report');
  await page.locator('[data-test-copy]').click(); await page.evaluate(() => fixture.resolve('copy'));
  await page.waitForFunction(() => document.querySelector('[data-test-export-status]').textContent);
  assert.equal(await page.evaluate(() => fixture.copied().split('\n')[0]), 'Living room report');
  // The Host began the next test, and its answer never arrived.
  await page.locator('[data-test-device]').selectOption('two'); await page.locator('[data-test-start]').click();
  await page.waitForFunction(() => fixture.calls.length === 1);
  await page.evaluate(() => { fixture.report = {...fixture.report, text: 'Bedroom report'}; fixture.unreadable = true;
    fixture.update({generation: 2, running: true, report_available: false, device_key: 'two'}); fixture.reject('start'); });
  await settledStart(page); await finish(); await page.waitForFunction(() => fixture.errors.length === 2 && fixture.reads === 2);
  assert.deepEqual(await lastResult(page), {summary: '', copy: true, tip: '', start: testText('retest')});
  await page.locator('[data-test-copy]').click();
  await page.waitForFunction(text => document.querySelector('[data-test-export-status]').textContent === text, testText('copyFailed'));
  assert.equal(await page.evaluate(() => fixture.copied().split('\n')[0]), 'Living room report', 'nothing was copied since');
  // Another test began while the report was read once more: it is not handed on.
  await page.evaluate(() => { fixture.unreadable = false; fixture.reading = new Promise(resolve => { fixture.release = resolve; }); });
  await page.locator('[data-test-copy]').click(); await page.waitForFunction(() => fixture.reads === 4);
  await page.evaluate(() => { fixture.update({generation: 3, running: true, report_available: false}); fixture.release(); });
  await page.waitForFunction(() => !document.querySelector('[data-test-copy]').hasAttribute('aria-busy'));
  assert.equal(await page.evaluate(() => fixture.copied().split('\n')[0]), 'Living room report');
  // That one cannot be read either; the next visit asks again.
  await page.evaluate(() => { fixture.unreadable = true; }); await finish(); await page.waitForFunction(() => fixture.reads === 5 && fixture.errors.length === 3);
  assert.deepEqual(await lastResult(page), {summary: '', copy: true, tip: '', start: testText('retest')});
  await page.locator('[data-test-close]').click(); await page.evaluate(() => { fixture.unreadable = false; fixture.state.cast.selected = 'two'; });
  await page.locator('[data-cast-compatibility-test]').click();
  await page.locator('[data-test-device]').selectOption('two');
  await page.waitForFunction(() => document.querySelector('[data-test-summary]').textContent === 'Bedroom report');
});

test('a search that found no receiver keeps its result apart from the receivers', async t => {
  const page = await open(t);
  const choose = value => page.locator('[data-test-device]').selectOption(value);
  const run = async (generation, device_key) => {
    await choose(''); await page.locator('[data-test-start]').click(); await page.waitForFunction(count => fixture.calls.length === count, generation);
    await page.evaluate(([generation, device_key]) => { fixture.update({generation, running: true, report_available: false, device_key: null}); fixture.resolve('start', {}); fixture.found = device_key; }, [generation, device_key]);
    await settledStart(page);
    await page.evaluate(() => fixture.update({running: false, report_available: true, device_key: fixture.found}));
    await page.waitForFunction(() => document.querySelector('[data-test-summary]').textContent);
  };
  const shown = {summary: 'Safe diagnostic summary', copy: true, tip: '', start: testText('retest')}, none = {summary: '', copy: false, tip: '', start: testText('start')};
  await page.evaluate(() => { fixture.state.cast.renderers.push({device_key: 'two', label: 'Bedroom'}); fixture.update({generation: 0}); });
  await run(1, null);
  assert.deepEqual(await lastResult(page), shown, 'no receiver');
  await choose('two'); assert.deepEqual(await lastResult(page), none);
  await choose(''); assert.deepEqual(await lastResult(page), shown);
  await page.locator('[data-test-copy]').click(); assert.equal(await page.evaluate(() => fixture.copied().split('\n')[0]), 'Safe diagnostic summary');
  await page.evaluate(() => fixture.resolve('copy')); await page.waitForFunction(() => document.querySelector('[data-test-export-status]').textContent);
  await run(2, 'two');
  assert.deepEqual(await lastResult(page), shown, 'found one');
  await choose('two'); assert.deepEqual(await lastResult(page), shown);
  await choose('one'); assert.deepEqual(await lastResult(page), none);
});

test('a result that names no receiver never shows under one', async t => {
  const page = await open(t);
  const choose = value => page.locator('[data-test-device]').selectOption(value);
  const shown = {summary: 'NO TARGET', copy: true, tip: '', start: testText('retest')}, none = {summary: '', copy: false, tip: '', start: testText('start')};
  await page.evaluate(() => { fixture.report = {...fixture.report, text: 'NO TARGET'}; fixture.state.cast.renderers.push({device_key: 'two', label: 'Bedroom'});
    fixture.update({generation: 1, running: false, report_available: false, device_key: null}); });
  // The search found none, and the page never heard that its start was accepted.
  await choose(''); await page.locator('[data-test-start]').click(); await page.waitForFunction(() => fixture.calls.length === 1);
  await page.evaluate(() => { fixture.update({generation: 2, running: true}); fixture.reject('start'); });
  await settledStart(page); await page.evaluate(() => fixture.update({running: false, report_available: true}));
  await page.waitForFunction(() => document.querySelector('[data-test-summary]').textContent === 'NO TARGET');
  for (const device of ['one', 'two']) { await choose(device); assert.deepEqual(await lastResult(page), none, device); }
  await choose(''); assert.deepEqual(await lastResult(page), shown);
  // Opened from a receiver's own row, too.
  await page.locator('[data-test-close]').click(); await page.locator('[data-cast-compatibility-test]').click();
  assert.equal(await page.locator('[data-test-device]').inputValue(), 'one'); assert.deepEqual(await lastResult(page), none);
});

for (const says of [true, false]) test(`a page opened after the test ${says ? 'keeps a result without a receiver to the search' : 'still shows the result of a Host that names no receiver'}`, async t => {
  const page = await open(t);
  await page.locator('[data-test-close]').click();
  await page.evaluate(says => { fixture.report = {...fixture.report, text: 'NO TARGET'};
    fixture.update({generation: 2, running: false, report_available: true, ...(says ? {device_key: null} : {})}); }, says);
  await page.locator('[data-cast-compatibility-test]').click(); await page.waitForFunction(() => fixture.reads === 1);
  const shown = {summary: 'NO TARGET', copy: true, tip: '', start: testText('retest')};
  assert.equal(await page.locator('[data-test-device]').inputValue(), 'one');
  assert.deepEqual(await lastResult(page), says ? {summary: '', copy: false, tip: '', start: testText('start')} : shown);
  await page.locator('[data-test-device]').selectOption(''); assert.deepEqual(await lastResult(page), shown);
});

for (const language of ['zh', 'en', 'ja']) test(`a start this machine refused never reads as ready ${language}`, async t => {
  const page = await open(t, 700, language);
  const status = async value => { if (value !== undefined) await page.locator('[data-test-device]').selectOption(value);
    return page.locator('[data-test-status]').textContent(); };
  const text = key => dictionary[language][`cast.test.${key}`];
  // An ordinary cast that failed the same way has not refused a test.
  await page.evaluate(() => { fixture.state.cast.error_code = 'cast_platform_unavailable'; fixture.update({generation: 0, running: false, stage: null, report_available: false}); });
  assert.equal(await status('one'), '');
  await page.evaluate(() => fixture.update({generation: 1, running: false, stage: null, report_available: true, device_key: null}));
  assert.equal(await page.locator('[data-test-platform]').innerText(), dictionary[language]['cast.error.cast_platform_unavailable']);
  for (const device of ['one', '']) assert.equal(await status(device), text('notStarted'), device);
  // Without the error a receiver starts from nothing again.
  await page.evaluate(() => { fixture.state.cast.error_code = null; fixture.update({}); });
  assert.equal(await status('one'), ''); assert.equal(await status(''), text('notStarted'));
  await page.evaluate(() => fixture.update({stage: 's7'})); assert.equal(await status(''), text('complete'));
});

test('a report that could not be read is asked for again on the next visit', async t => {
  const page = await open(t);
  await page.evaluate(() => { fixture.unreadable = true; fixture.state.cast.selected = 'one';
    fixture.update({generation: 1, running: true, stage: 's1'}); fixture.update({running: false, report_available: true}); });
  await page.waitForFunction(() => fixture.errors.length === 1);
  await page.evaluate(() => { fixture.update({}); fixture.update({}); });
  assert.equal(await page.evaluate(() => fixture.reads), 1, 'an open dialog does not keep asking');
  await page.locator('[data-test-close]').click();
  await page.evaluate(() => { fixture.unreadable = false; }); await page.locator('[data-cast-compatibility-test]').click();
  await page.waitForFunction(() => document.querySelector('[data-test-summary]').textContent === 'Safe diagnostic summary');
});

test('a receiver says whether its results last, and a hidden question is not answered', async t => {
  const page = await open(t);
  await page.evaluate(() => { fixture.state.cast.renderers[0].preferences_persisted = true; fixture.state.cast.renderers.push({device_key: 'two', label: 'Bedroom', preferences_persisted: false}); fixture.update({}); });
  const note = page.locator('[data-test-retention]');
  assert.equal(await note.isVisible(), false, 'kept results need no words');
  await page.locator('[data-test-device]').selectOption('two'); assert.equal(await note.innerText(), dictionary.zh['cast.test.thisRun']);
  await page.locator('[data-test-device]').selectOption(''); assert.equal(await note.isVisible(), false);
  await page.locator('[data-test-device]').selectOption('one');
  await page.evaluate(() => fixture.update({ generation: 1, running: true, stage: 's6', cell: 'file_a', question_id: 4, question: true, ask_sync: true }));
  for (const [name, value] of [['video', 'normal'], ['audio', 'yes'], ['synchronized', 'no'], ['video', 'black']]) await page.locator(`input[name="cast-test-${name}"][value="${value}"]`).check();
  await page.locator('[data-test-submit]').click();
  assert.deepEqual(await page.evaluate(() => fixture.calls.at(-1).payload.answers), { video: 'black', audio: 'yes', synchronized: 'unanswered' });
});

test('a connection-only self-test explains why it never played media', async t => {
  const page = await open(t, 390);
  await page.evaluate(() => {
    const report = fixture.report.diagnostics.cast_self_test;
    report.conclusion.decision_row = 11;
    report.cells = [
      {cell:'file_a', skip_reason:'no_cached_song'},
      {cell:'file_b', skip_reason:'sample_unavailable'},
    ];
    fixture.update({generation:1, report_available:true});
  });
  await page.waitForFunction(text => document.querySelector('[data-test-platform]').textContent === text,
    dictionary.zh['cast.test.noTestMedia']);
  assert.equal(await page.locator('[data-test-platform]').isVisible(), true);
});

const remaining = {
  zh: n => `还剩 ${n} 秒，未回答会自动继续。`, ja: n => `残り ${n} 秒。未回答の場合は自動で進みます。`,
  en: n => `${n} ${n === 1 ? 'second' : 'seconds'} left. Unanswered questions continue automatically.`,
};
for (const way of ['close button', 'press outside', 'Escape']) test(`a finished test ends with the ${way}, and nothing is cast`, async t => {
  const page = await open(t, 390), dialog = page.locator('#cast-self-test');
  const leave = async () => {
    if (way === 'close button') return page.locator('[data-test-close]').click();
    if (way === 'Escape') return page.keyboard.press('Escape');
    const box = await dialog.boundingBox(); return page.mouse.click(box.x + box.width / 2, box.y / 2);
  };
  await page.evaluate(() => fixture.update({ generation: 2, running: true, stage: 's6', cell: 'live_a', showing: true }));
  assert.equal(await page.locator('[data-test-close]').isDisabled(), true, 'a running one is cancelled by its own button');
  await page.evaluate(() => fixture.update({ stage: 's7', handoff_available: true }));
  assert.equal(await page.locator('[data-test-close]').isDisabled(), false);
  await leave();
  await page.waitForFunction(() => fixture.calls.length === 1);
  assert.deepEqual(await page.evaluate(() => fixture.calls), [{ path: '/api/cast/self-test/handoff', payload: { generation: 2, start_casting: false } }]);
  assert.equal(await dialog.isVisible(), true, 'until the Host has let the receiver go');
  await page.evaluate(() => { fixture.update({ running: false, handoff_available: false, report_available: true }); fixture.resolve('handoff'); });
  await dialog.waitFor({ state: 'hidden' });
});

for (const language of ['zh', 'en', 'ja']) test(`short question deadline and handoff choice ${language}`, async t => {
  const page = await open(t, 700, language);
  await page.clock.install();
  await page.evaluate(() => fixture.update({ generation: 2, running: true, stage: 's6', cell: 'file_b', question_id: 9, question: true, question_deadline_ms: Date.now() + 3000 }));
  assert.equal(await page.locator('[data-test-countdown-text]').textContent(), remaining[language](3));
  const announcement = await page.locator('[data-test-countdown-live]').textContent();
  await page.clock.fastForward(1000);
  assert.equal(await page.locator('[data-test-countdown-text]').textContent(), remaining[language](2));
  assert.equal(await page.locator('[data-test-countdown-live]').textContent(), announcement, 'polite announcement does not update every second');
  await page.clock.fastForward(1000);
  assert.equal(await page.locator('[data-test-countdown-text]').textContent(), remaining[language](1));
  await page.clock.fastForward(1000);
  assert.equal(await page.locator('[data-test-countdown-text]').textContent(), remaining[language](0));
  assert.deepEqual(await page.evaluate(() => fixture.calls), []);
  await page.evaluate(() => fixture.update({ question: false, stage: 's7', handoff_available: true }));
  assert.equal(await page.locator('[data-test-countdown]').isVisible(), false);
  await page.locator('[data-test-continue]').click();
  await page.locator('[data-test-continue]').dispatchEvent('click');
  assert.deepEqual(await page.evaluate(() => fixture.calls), [{ path: '/api/cast/self-test/handoff', payload: { generation: 2, start_casting: true } }]);
  assert.equal(await page.locator('[data-test-finish]').isDisabled(), true);
  await page.evaluate(() => { fixture.update({ running: false, handoff_available: false }); fixture.resolve('handoff'); });
  await page.evaluate(() => { fixture.report.diagnostics.cast_self_test.cells = [{ cell: 'file_b', skip_reason: 'platform_unavailable' }, { cell: 'live_b', skip_reason: 'platform_unavailable' }]; fixture.update({ report_available: true }); });
  await page.waitForFunction(() => !document.querySelector('[data-test-platform]').hidden);
  assert.ok((await page.locator('[data-test-platform]').textContent()).includes(dictionary[language]['cast.test.platformUnavailable']));
  await page.locator('[data-test-close]').click();
  assert.equal(await page.locator('[data-cast-compatibility-test]').evaluate(node => node === document.activeElement), true);
});

test('self-test reuses shared controls in all themes and interaction states', { timeout: 90000 }, async t => {
  const page = await open(t, 1100, 'en', false);
  await page.evaluate(() => {
    const dialog = document.querySelector('#cast-self-test'); dialog.close(); dialog.show();
    fixture.update({ generation: 1, report_available: true });
    const reference = document.createElement('div');
    reference.className = 'source-action-row';
    reference.style.cssText = 'position:fixed;left:800px;top:20px;display:grid;width:250px;gap:12px';
    reference.innerHTML = '<button class="toolbar-button" id="reference-secondary">Secondary</button><button class="next-button" id="reference-primary">Primary</button><select class="confirm-source" id="reference-select"><option>Target</option></select>';
    document.body.append(reference);
  });
  await page.waitForFunction(() => !document.querySelector('[data-test-copy]').disabled);
  // Controls of other steps, beside those of the result.
  await page.evaluate(() => { document.querySelector('[data-test-submit]').hidden = document.querySelector('[data-test-device-label]').hidden = false; });
  const metrics = node => {
    const css = getComputedStyle(node);
    return Object.fromEntries(['backgroundColor', 'backgroundImage', 'color', 'borderTopWidth', 'borderTopStyle', 'borderTopColor', 'height', 'fontSize', 'fontWeight', 'borderRadius', 'outlineColor', 'outlineWidth', 'boxShadow', 'opacity'].map(key => [key, css[key]]));
  };
  async function observe(selector, interaction) {
    const control = page.locator(selector);
    await page.mouse.move(1090, 790);
    await page.evaluate(() => document.activeElement?.blur());
    await control.evaluate((node, disabled) => { node.disabled = disabled; }, interaction === 'disabled');
    if (interaction === 'hover') await control.hover();
    if (interaction === 'focus') await control.focus();
    if (interaction === 'pressed') { await control.hover(); await page.mouse.down(); }
    await control.evaluate(async node => {
      getComputedStyle(node).backgroundColor;
      await Promise.all(node.getAnimations().map(animation => animation.finished.catch(() => {})));
    });
    const result = await control.evaluate(metrics);
    if (interaction === 'pressed') { await page.mouse.move(1090, 790); await page.mouse.up(); }
    await control.evaluate(node => { node.disabled = false; });
    return result;
  }
  const backgrounds = [];
  for (const theme of ['light', 'dark', 'blue']) {
    await page.evaluate(theme => { document.documentElement.dataset.theme = theme; }, theme);
    for (const [target, reference] of [['[data-cast-compatibility-test]', '#reference-secondary'], ['[data-test-copy]', '#reference-secondary'], ['[data-test-start]', '#reference-secondary'], ['[data-test-save]', '#reference-secondary'], ['[data-test-submit]', '#reference-primary'], ['[data-test-device]', '#reference-select']]) {
      for (const interaction of ['normal', 'hover', 'focus', 'pressed', 'disabled']) {
        assert.deepEqual(await observe(target, interaction), await observe(reference, interaction), `${theme}: ${target} ${interaction}`);
      }
    }
    backgrounds.push((await observe('[data-test-copy]', 'normal')).backgroundColor);
    const primary = await observe('[data-test-submit]', 'normal');
    assert.ok(!['transparent', 'rgba(0, 0, 0, 0)'].includes(primary.backgroundColor), `${theme}: primary fill must be visible`);
    const close = await page.locator('[data-test-close]').evaluate(node => {
      const rect = node.getBoundingClientRect(), icon = node.querySelector('svg').getBoundingClientRect();
      return { width: rect.width, height: rect.height, contained: icon.left >= rect.left && icon.right <= rect.right && icon.top >= rect.top && icon.bottom <= rect.bottom };
    });
    assert.deepEqual(close, { width: 32, height: 32, contained: true });
  }
  assert.equal(new Set(backgrounds).size, 3, 'secondary surfaces follow the selected theme');
});

for (const width of [700, 360, 320]) for (const language of ['zh', 'en', 'ja']) {
  test(`compatibility questions fit ${width}px ${language}`, async t => {
    const page = await open(t, width, language);
    await page.evaluate(() => fixture.update({ generation: 1, running: true, stage: 's6', cell: 'live_b', question: true, ask_sync: true }));
    await page.locator('input[name="cast-test-video"][value="normal"]').check();
    const bounds = await page.locator('#cast-self-test').evaluate(dialog => {
      const rect = dialog.getBoundingClientRect();
      return { left: rect.left, right: rect.right, width: innerWidth, overflow: dialog.scrollWidth - dialog.clientWidth,
        buttons: [...dialog.querySelectorAll('footer button, [data-test-submit]')].filter(b => b.getClientRects().length).map(b => b.getBoundingClientRect().height),
        backdrop: getComputedStyle(dialog, '::backdrop').backgroundColor,
        blocks: [...dialog.children].filter(e => e.getClientRects().length).map(e => ({ top: e.getBoundingClientRect().top, bottom: e.getBoundingClientRect().bottom })),
      };
    });
    assert.ok(bounds.left >= 0 && bounds.right <= bounds.width, JSON.stringify(bounds));
    assert.ok(bounds.overflow <= 1, JSON.stringify(bounds));
    assert.ok(bounds.buttons.every(h => h >= 44), JSON.stringify(bounds));
    assert.equal(bounds.backdrop, 'rgba(0, 0, 0, 0)');
    for (let i=1;i<bounds.blocks.length;i++) assert.ok(bounds.blocks[i].top >= bounds.blocks[i-1].bottom, JSON.stringify(bounds.blocks));
    if (width === 320 && language === 'ja') { mkdirSync(new URL('../.tmp/self-test-browser/', import.meta.url), { recursive: true }); await page.screenshot({ path: new URL('../.tmp/self-test-browser/320-ja.png', import.meta.url).pathname.replace(/^\/([A-Z]:)/, '$1'), fullPage: true }); }
  });
}

// A question closes after 60 seconds: every answer and the submit action must be reachable without
// scrolling, separate blocks keep the dialog's own rhythm, and answers follow the theme accent.
for (const [width, height, language] of [[1440, 900, 'zh'], [700, 600, 'zh'], [393, 740, 'ja'], [360, 740, 'zh'], [360, 740, 'ja'], [360, 740, 'en']]) {
  test(`timed compatibility question keeps its submit action in view ${width}x${height} ${language}`, async t => {
    const page = await open(t, width, language, width < 700);
    await page.setViewportSize({ width, height });
    await page.evaluate(() => {
      fixture.state.selected = 'one'; fixture.state.cast.selected = 'one';
      fixture.update({ generation: 1, running: true, stage: 's6', cell: 'live_b', question: true, ask_sync: true,
        registration_attempted: true, registered: true, preferences_persisted: true, question_deadline_ms: Date.now() + 50000 });
    });
    await page.locator('input[name="cast-test-video"][value="normal"]').check();
    const measure = () => page.locator('#cast-self-test').evaluate(dialog => {
      const box = selector => dialog.querySelector(selector).getBoundingClientRect(), frame = dialog.getBoundingClientRect();
      const probe = document.createElement('i'); probe.style.color = 'var(--accent)'; dialog.append(probe); const accent = getComputedStyle(probe).color; probe.remove();
      const fields = [...dialog.querySelectorAll('fieldset:not([hidden])')];
      const lines = name => new Set([...dialog.querySelectorAll(`[data-answer="${name}"]:not([hidden]) label`)].map(label => label.getBoundingClientRect().top)).size;
      return { scrolled: dialog.scrollTop, lines: ['audio', 'synchronized'].map(lines), submit: box('[data-test-submit]').bottom, bottom: frame.bottom,
        countdownGap: box('[data-test-countdown]').top - fields.at(-1).getBoundingClientRect().bottom,
        fieldGaps: fields.slice(1).map((field, index) => field.getBoundingClientRect().top - fields[index].getBoundingClientRect().bottom),
        legendInset: fields.map(field => getComputedStyle(field.querySelector('legend')).paddingLeft),
        rows: [...new Set(fields.flatMap(field => [...field.querySelectorAll('label:not([hidden])')]).map(label => label.getBoundingClientRect().height))],
        radios: [...new Set([...dialog.querySelectorAll('input[type=radio]')].map(input => getComputedStyle(input).accentColor))], accent };
    });
    const check = layout => {
      assert.ok(layout.lines.every(count => count <= 1), JSON.stringify(layout));
      assert.ok(layout.scrolled === 0 && layout.submit <= layout.bottom, JSON.stringify(layout));
      assert.ok([layout.countdownGap, ...layout.fieldGaps].every(gap => Math.abs(gap - 12) < 1), JSON.stringify(layout));
      assert.ok(layout.legendInset.every(value => value === '0px'), JSON.stringify(layout));
      assert.deepEqual(layout.radios, [layout.accent]);
      assert.deepEqual(layout.rows, [width < 700 ? 44 : 32], 'touch keeps its full rows');
    };
    check(await measure());
    // A composited test asks for the numbers it showed instead of the picture.
    await page.evaluate(() => fixture.update({ cell: 'composited', question_id: 2, numbers: 2, silent: false, ask_sync: false }));
    check(await measure());
    // The finished run offers its two choices in one row, below their explanation.
    await page.evaluate(() => fixture.update({ question: false, handoff_available: true }));
    const handoff = await page.locator('#cast-self-test').evaluate(dialog => {
      const hint = dialog.querySelector('[data-test-handoff]').getBoundingClientRect();
      const nodes = ['finish', 'continue'].map(name => dialog.querySelector(`[data-test-${name}]`)), buttons = nodes.map(node => node.getBoundingClientRect());
      const lines = node => { const range = document.createRange(); range.selectNodeContents(node); return new Set([...range.getClientRects()].map(rect => Math.round(rect.top))).size; };
      return { lines: nodes.map(lines), gap: buttons[0].top - hint.bottom, sameRow: buttons[0].top === buttons[1].top, widths: buttons.map(button => button.width) };
    });
    assert.ok(handoff.gap >= 12 && handoff.gap <= 24 && handoff.sameRow && handoff.widths.every(width => width >= 100), JSON.stringify(handoff));
    assert.deepEqual(handoff.lines, [1, 1], 'a short label never breaks');
  });
}

// P10 review N1: a prepared Pure K room that is not the selected device is
// stated explicitly instead of silently testing ordinary DLNA.
for (const language of ['zh', 'en', 'ja']) test(`unmatched prepared room is reported ${language}`, async t => {
  const page = await open(t, 360, language);
  const note = page.locator('[data-test-room]');
  assert.equal(await note.isVisible(), false);
  await page.evaluate(() => fixture.update({ generation: 1, running: true, stage: 's1', purek_room_unmatched: true }));
  assert.equal(await note.isVisible(), true);
  assert.equal(await note.textContent(), dictionary[language]['cast.test.roomUnmatched']);
  // It stays with the finished report and clears on a matched run.
  await page.evaluate(() => fixture.update({ running: false, report_available: true }));
  assert.equal(await note.isVisible(), true);
  await page.evaluate(() => fixture.update({ generation: 2, running: true, purek_room_unmatched: false }));
  assert.equal(await note.isVisible(), false);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
});
