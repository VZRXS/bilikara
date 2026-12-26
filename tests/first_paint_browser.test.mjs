import assert from 'node:assert/strict';
import {existsSync, readFileSync} from 'node:fs';
import {createServer} from 'node:http';
import path from 'node:path';
import test from 'node:test';
import {chromium, webkit} from 'playwright';

// What a client sees while the page's own deferred scripts are still on their way.
const types = {'.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript', '.json': 'application/json', '.png': 'image/png'};
async function serve(t) {
  const held = [], state = {hold: true, held};
  const server = createServer((req, res) => {
    const name = new URL(req.url, 'http://fixture').pathname.slice(1), file = path.resolve('static', name);
    const send = () => existsSync(file) && types[path.extname(file)] ? res.setHeader('Content-Type', types[path.extname(file)]).end(state.html && name.endsWith('.html') ? state.html(readFileSync(file, 'utf8')) : readFileSync(file)) : res.writeHead(404).end();
    if (state.hold && (state.holding ?? /^(?:app|remote|controller)\.js$/).test(name)) held.push(send); else send();
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => new Promise(resolve => { server.closeAllConnections(); server.close(resolve); }));
  state.release = () => { state.hold = false; for (const send of held.splice(0)) send(); };
  state.origin = `http://127.0.0.1:${server.address().port}`;
  return state;
}
const look = page => page.evaluate(() => {
  const words = [...document.querySelectorAll('[data-i18n]')].filter(node => node.getClientRects().length && /\p{Script=Han}/u.test(node.textContent));
  return {theme: document.documentElement.dataset.theme, lang: document.documentElement.lang, words: words.length,
    painted: words.filter(node => getComputedStyle(node).webkitTextFillColor !== 'rgba(0, 0, 0, 0)').length};
});

// The browser paints nothing before the stylesheets of the head are in.
const paintable = page => page.waitForFunction(() => document.querySelectorAll('body [data-i18n]').length > 4
  && [...document.querySelectorAll('head link[rel="stylesheet"]')].every(link => link.sheet));

for (const [name, engine] of [['chromium', chromium], ['webkit', webkit]]) {
  test(`${name}: the saved theme and language own the first paint`, {timeout: 60_000}, async t => {
    const browser = await engine.launch({headless: true}); t.after(() => browser.close());
    for (const entry of ['remote.html', 'index.html', 'controller.html']) {
      for (const [theme, language] of [['dark', 'ja'], ['blue', 'zh']]) {
        const fixture = await serve(t), context = await browser.newContext({viewport: {width: 1280, height: 800}});
        await context.addInitScript(([theme, language]) => { localStorage.setItem('bilikara.ui.theme', theme); localStorage.setItem('bilikara.ui.language', language); }, [theme, language]);
        const page = await context.newPage(), note = `${entry} ${theme} ${language}`;
        await page.goto(`${fixture.origin}/${entry}`, {waitUntil: 'commit'});
        await paintable(page);
        const first = await look(page);
        assert.equal(first.theme, theme, note);
        assert.ok(first.words > 0, note);
        // Chinese markup is right for a Chinese client and unpainted for others.
        assert.equal(first.painted, language === 'zh' ? first.words : 0, note);
        fixture.release();
        await page.waitForFunction(() => !document.documentElement.hasAttribute('data-awaiting-language'));
        const then = await look(page);
        if (language === 'ja') assert.equal(then.lang, 'ja', note);
        assert.equal(then.painted, then.words, note);
        await context.close();
      }
    }
  });
}

// Unstyled, the closed dialogs are open and take focus and typing that the stylesheet then drops.
for (const [name, engine] of [['chromium', chromium], ['webkit', webkit]]) test(`${name}: no page offers its controls before its stylesheets`, {timeout: 30_000}, async t => {
  const browser = await engine.launch({headless: true}); t.after(() => browser.close());
  for (const entry of ['remote.html', 'index.html', 'controller.html']) {
    const fixture = await serve(t), page = await browser.newPage(); fixture.holding = /^ui-surfaces\.css$/;
    await page.goto(`${fixture.origin}/${entry}`, {waitUntil: 'commit'});
    const controls = () => page.locator('body :is(input, button, canvas)').count();
    while (!fixture.held.length) await page.waitForTimeout(20);
    await page.waitForTimeout(400); assert.equal(await controls(), 0, entry);
    fixture.release(); await page.waitForFunction(() => document.querySelector('body :is(input, button, canvas)')); await page.close();
  }
});

test("the App's theme and language on its bundled Remote replace the stored ones", {timeout: 30_000}, async t => {
  const fixture = await serve(t), browser = await chromium.launch({headless: true}); t.after(() => browser.close());
  fixture.html = text => text.replace('<html ', '<html data-remote-builtin="android" data-theme="blue" data-app-theme="blue" data-app-language="en" ');
  const page = await browser.newPage();
  await page.addInitScript(() => { localStorage.setItem('bilikara.ui.theme', 'dark'); localStorage.setItem('bilikara.ui.language', 'ja'); });
  await page.goto(`${fixture.origin}/remote.html`, {waitUntil: 'commit'}); await paintable(page);
  const {theme, lang, painted} = await look(page);
  assert.deepEqual({theme, lang, painted}, {theme: 'blue', lang: 'en', painted: 0});
});

test('a page that never starts shows its words after a while', {timeout: 30_000}, async t => {
  const fixture = await serve(t), browser = await chromium.launch({headless: true}); t.after(() => browser.close());
  const page = await browser.newPage(); await page.clock.install();
  await page.addInitScript(() => localStorage.setItem('bilikara.ui.language', 'en'));
  await page.goto(`${fixture.origin}/remote.html`, {waitUntil: 'commit'}); await paintable(page);
  assert.equal((await look(page)).painted, 0);
  // What somebody types is not of the markup.
  assert.deepEqual(await page.locator('#remote-identity-input').evaluate(input => [getComputedStyle(input), getComputedStyle(input, '::placeholder')]
    .map(style => /, 0\)$/.test(style.webkitTextFillColor))), [false, true]);
  await page.clock.fastForward(3000);
  const {words, painted} = await look(page);
  assert.ok(words > 0); assert.equal(painted, words);
});
