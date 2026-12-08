import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';
import {transform} from 'esbuild';

const read = name => readFileSync(new URL(`../static/${name}`, import.meta.url));
const text = name => read(name).toString('utf8');

function diceModule() {
  const window = {};
  vm.runInNewContext(text('gatcha-dice.js'), {window});
  return window.BilikaraGatchaDice;
}

test('pixel dice frame table matches the Aseprite JSON and every theme sprite strip', () => {
  // Plain copies: vm-realm arrays have a different prototype for strict comparison.
  const {frames, themes} = JSON.parse(JSON.stringify(diceModule()));
  const sheet = JSON.parse(text('pic/gatcha-dice.json'));
  const tags = Object.fromEntries(sheet.meta.frameTags.map(tag => [tag.name, [tag.from, tag.to]]));
  assert.deepEqual(tags.idle, [frames.idle, frames.idle]);
  assert.deepEqual(tags.tumble, [frames.tumbleFirst, frames.tumbleFirst + frames.tumbleFrames - 1]);
  for (let face = 1; face <= 6; face += 1) {
    const first = frames.settleFirst + (face - 1) * frames.settleMs.length;
    assert.deepEqual(tags[`settle-${face}`], [first, first + frames.settleMs.length - 1], `settle-${face}`);
    assert.deepEqual(sheet.frames.slice(first, first + frames.settleMs.length).map(frame => frame.duration), frames.settleMs);
  }
  for (let index = frames.tumbleFirst; index < frames.tumbleFirst + frames.tumbleFrames; index += 1) {
    assert.equal(sheet.frames[index].duration, frames.tumbleMs);
  }
  const count = sheet.frames.length;
  sheet.frames.forEach((frame, index) => assert.deepEqual(frame.frame, {x: index * frames.size, y: 0, w: frames.size, h: frames.size}));
  assert.deepEqual(themes, ['light', 'dark', 'blue']);
  for (const theme of themes) {
    const png = read(`pic/gatcha-dice-${theme}.png`);
    assert.equal(png.toString('latin1', 12, 16), 'IHDR', theme);
    assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [count * frames.size, frames.size], theme);
    assert.ok(png.length < 16 * 1024, `${theme} sprite stays small`);
  }
});

test('pixel dice script needs no syntax lowering for Chromium 83 WebViews', async () => {
  const source = text('gatcha-dice.js');
  const options = {loader: 'js', charset: 'utf8', legalComments: 'inline'};
  const legacy = await transform(source, {...options, target: 'chrome83'});
  const modern = await transform(source, {...options, target: 'esnext'});
  assert.equal(legacy.code, modern.code);
  assert.doesNotMatch(source, /\?\?=|\|\|=|&&=|\.at\(|replaceAll|structuredClone|#[a-z]\w*\s*[(=;]/);
});

test('Host and Remote share one decorative dice stage, stylesheet and script', () => {
  for (const [page, client] of [['index.html', 'app.js'], ['remote.html', 'remote.js']]) {
    const markup = text(page);
    assert.match(markup, /<link rel="stylesheet" href="\/gatcha-dice\.css" \/>/, page);
    const script = markup.indexOf('<script src="/gatcha-dice.js" defer></script>');
    assert.ok(script > 0 && script < markup.indexOf(`<script src="/${client}" defer></script>`), page);
    const stage = markup.match(/<div id="gatcha-dice" class="gatcha-dice" aria-hidden="true">\s*<span class="gatcha-dice-fallback">🎲<\/span>\s*<\/div>/);
    assert.ok(stage, page);
    assert.equal((markup.match(/id="gatcha-dice"/g) || []).length, 1, page);
    assert.ok(markup.indexOf('id="gatcha-dice"') < markup.indexOf('id="gatcha-init-view"'), page);
    assert.doesNotMatch(markup, /class="gatcha-icon"/, page);
    const source = text(client);
    assert.match(source, /window\.BilikaraGatchaDice\?\.create\?\.\(/, client);
    // Without the component the draw awaits nothing extra (no unobserved rejection window).
    assert.match(source, /if \(dice\)[\s\S]{0,12}await dice\.play\(request, \{/, client);
    assert.doesNotMatch(source, /await dice\?\.play/, client);
    assert.match(source, /focusIsLocal/, client);
    assert.match(source, /dice\?\.reveal\(elements\.gatchaResultView\?\.querySelector\("\.gatcha-result-copy"\)\)/, client);
    assert.match(source, /t\("gatcha\.drawSlow"\)/, client);
    assert.match(source, /event\?\.detail === 0 && document\.activeElement === control/, client);
  }
  const languages = JSON.parse(text('i18n.json')).languages;
  for (const language of ['zh', 'en', 'ja']) assert.ok(languages[language]['gatcha.drawSlow'], language);
  const css = text('gatcha-dice.css');
  assert.match(css, /@media \(prefers-reduced-motion: reduce\)\s*\{[^}]*\.gatcha-dice \{ transition: none; \}\s*\.is-gatcha-pixel-pop \{ animation: gatcha-fade-in 160ms linear both; \}/);
  assert.match(css, /image-rendering: pixelated;/);
  assert.doesNotMatch(css, /perspective|rotate[XYZ]?\(/);
  const sync = readFileSync(new URL('../scripts/sync_internet_remote_assets.ps1', import.meta.url), 'utf8');
  for (const asset of ['gatcha-dice.js', 'gatcha-dice.css']) assert.match(sync, new RegExp(`"${asset.replace('.', '\\.')}"`));
});

// A fake DOM for the component: counts frame and timer requests, toggles
// visibility and records every phase transition.
async function fakeDice() {
  const listeners = [];
  const style = {getPropertyValue: name => ({'--gatcha-dice-scale': '3'}[name] || '')};
  const context2d = {clearRect() {}, fillRect() {}, drawImage() {}, imageSmoothingEnabled: true};
  const canvas = {className: '', style: {}, width: 0, height: 0, setAttribute() {}, getContext: () => context2d, remove() {}};
  const classes = new Set(), phases = [], counters = {frames: 0, timers: 0};
  let shown = true;
  const dataset = new Proxy({}, {set(target, key, value) { if (key === 'dicePhase') phases.push(value); target[key] = value; return true; }});
  const stage = {
    dataset, isConnected: true, appendChild() {}, querySelector: () => null,
    getClientRects: () => (shown ? [1] : []), getBoundingClientRect: () => (shown ? {width: 300, height: 138} : {width: 0, height: 0}),
    classList: {toggle(name, on) { if (on) classes.add(name); else classes.delete(name); }, contains: name => classes.has(name)},
  };
  let now = 0;
  const env = {reduce: false};
  class FakeImage { set src(value) { this._src = value; setTimeout(() => this.onload(), 0); } }
  const window = {matchMedia: () => ({matches: env.reduce}), devicePixelRatio: 1, addEventListener: (...args) => listeners.push(args)};
  vm.runInNewContext(text('gatcha-dice.js'), {
    window, Image: FakeImage, getComputedStyle: () => style, performance: {now: () => now},
    requestAnimationFrame: callback => { counters.frames += 1; return setTimeout(() => { now += 16; callback(now); }, 0); },
    setTimeout: (callback, ms) => { counters.timers += 1; return setTimeout(callback, ms); }, clearTimeout, Promise,
    document: {createElement: () => canvas, hidden: false, documentElement: {getAttribute: () => 'dark'}},
  });
  const dice = window.BilikaraGatchaDice.create(stage);
  await new Promise(resolve => setTimeout(resolve, 5));
  const setVisible = value => {
    shown = value;
    // No ResizeObserver in this fake: the component falls back to window resize.
    for (const [type, listener] of listeners) if (type === 'resize') listener();
  };
  const until = async predicate => { while (!predicate()) await new Promise(resolve => setTimeout(resolve, 1)); };
  return {dice, stage, classes, phases, counters, env, setVisible, until};
}

test('pixel dice play() waits for the request, loops while it is pending and never rejects', async () => {
  const {dice, stage, classes, env, until} = await fakeDice();
  assert.equal(stage.dataset.diceReady, 'true');
  assert.equal(stage.dataset.diceTheme, 'dark');

  let release;
  const slow = new Promise(resolve => { release = resolve; });
  const played = dice.play(slow);
  await until(() => stage.dataset.dicePhase === 'hold');
  release({ok: true});
  await played;
  assert.equal(stage.dataset.dicePhase, 'done');
  assert.ok(Number(stage.dataset.diceLoops) >= 1);
  assert.equal(classes.has('is-dimmed'), false);

  await dice.play(Promise.reject(new Error('draw failed')));
  assert.equal(stage.dataset.dicePhase, 'failed');
  assert.equal(classes.has('is-dimmed'), true);

  env.reduce = true;
  await dice.play(Promise.resolve({ok: true}));
  assert.equal(classes.has('is-dimmed'), false);
  assert.equal(stage.dataset.dicePhase, 'done');
});

test('a hidden stage pauses the slow-draw loop without frames or timers, resumes when shown and lands without animation', async () => {
  const {dice, stage, phases, counters, setVisible, until} = await fakeDice();
  let release;
  const played = dice.play(new Promise(resolve => { release = resolve; }));
  await until(() => stage.dataset.dicePhase === 'hold');
  setVisible(false);
  await until(() => stage.dataset.dicePhase === 'paused');
  const loops = stage.dataset.diceLoops, before = {...counters};
  await new Promise(resolve => setTimeout(resolve, 300));
  assert.ok(counters.frames - before.frames <= 1, `no frame loop while hidden: ${JSON.stringify([before, counters])}`);
  assert.ok(counters.timers - before.timers <= 1, `no timer loop while hidden: ${JSON.stringify([before, counters])}`);
  assert.equal(stage.dataset.diceLoops, loops);

  setVisible(true);
  await until(() => stage.dataset.dicePhase === 'hold');
  setVisible(false);
  await until(() => stage.dataset.dicePhase === 'paused');
  const settledFrom = phases.length;
  release({ok: true});
  await played;
  assert.deepEqual(phases.slice(settledFrom), ['done'], 'a result that arrives while hidden is shown without settle frames');

  // A draw that starts hidden never schedules the throw either.
  const fail = dice.play(Promise.reject(new Error('hidden failure')));
  await fail;
  assert.deepEqual(phases.slice(-2), ['still', 'failed']);
  assert.equal(stage.classList.contains('is-dimmed'), true);
});

test('reset() clears a failure dim for the idle view but never interrupts a draw', async () => {
  const {dice, stage, classes, until} = await fakeDice();
  await dice.play(Promise.reject(new Error('draw failed')));
  assert.equal(classes.has('is-dimmed'), true);
  dice.reset();
  assert.equal(classes.has('is-dimmed'), false);
  assert.equal(stage.dataset.dicePhase, 'idle');

  let release;
  const played = dice.play(new Promise(resolve => { release = resolve; }));
  await until(() => stage.dataset.dicePhase === 'hold');
  dice.reset();
  assert.equal(stage.dataset.dicePhase, 'hold');
  release({ok: true});
  await played;
  assert.equal(stage.dataset.dicePhase, 'done');
});
