// The first page of the phone apps, before the Host answers. The real page and
// sheets run without the shell; only the state of the start is set here.
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';
import {chromium, webkit} from 'playwright';

const root = new URL('../static/', import.meta.url), origin = 'http://startup.test';
const types = {html: 'text/html', js: 'text/javascript', json: 'application/json', css: 'text/css'};

for (const engine of [chromium, webkit]) for (const name of ['android-alpha', 'ios-startup'])
  test(`${engine.name()} ${name} shows only the name until a start fails or takes long`, {timeout: 60000}, async t => {
    const browser = await engine.launch(); t.after(() => browser.close());
    const open = async scripts => {
      const page = await browser.newPage({viewport: {width: 360, height: 640}, locale: 'zh-CN'});
      await page.route('**/*', async route => {
        const file = new URL(route.request().url()).pathname.slice(1), type = types[file.split('.').at(-1)];
        if (!type || !/^[a-z0-9.-]+$/i.test(file) || type === types.js && !scripts) return route.fulfill({status: 404});
        return route.fulfill({body: await readFile(new URL(file, root)), contentType: `${type}; charset=utf-8`});
      });
      await page.goto(`${origin}/${name}.html`);
      return page;
    };
    const view = page => page.evaluate(() => {
      const shown = node => { const box = node.getBoundingClientRect(); return getComputedStyle(node).visibility === 'visible' && box.height > 0; };
      return {brand: shown(document.querySelector('.startup-brand')), status: shown(document.getElementById('bootstrap-status')),
        details: [...document.querySelectorAll('.startup-detail')].map(shown), scrolls: document.documentElement.scrollHeight > innerHeight,
        wide: document.documentElement.scrollWidth > innerWidth};
    });
    const details = async page => (await view(page)).details;
    // Without a script nothing answers, so this is the page of any start.
    const quiet = await open(false), first = await view(quiet);
    assert.deepEqual({...first, details: new Set(first.details)}, {brand: true, status: true, details: new Set([false]), scrolls: false, wide: false});
    // Too long, or a script that never ran: the guidance comes by itself.
    // WebKit misses about every fifth change that a frame can step over, so it lies
    // inside an animation that already runs and stays for many frames.
    assert.deepEqual(await quiet.evaluate(() => [...new Set(document.getAnimations().map(({effect}) => {
      const {delay, duration} = effect.getTiming(), held = effect.getKeyframes().at(-2).computedOffset;
      return `${delay} ${duration * held} ${duration * (1 - held) >= 500}`;
    }))]), ['0 4000 true']);
    await quiet.waitForFunction(() => getComputedStyle(document.querySelector('.startup-brand')).visibility === 'hidden', null, {timeout: 8000});
    await quiet.evaluate(() => Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished)));
    assert.ok((await details(quiet)).every(Boolean), JSON.stringify(await view(quiet)));
    // No shell answers here, which the page reports as a failed start at once.
    const failed = await open(true);
    await failed.waitForFunction(() => document.documentElement.className === 'startup-failed', null, {timeout: 3000});
    const after = await view(failed);
    assert.equal(after.brand, false); assert.ok(after.details.every(Boolean), JSON.stringify(after)); assert.equal(after.wide, false);
    assert.match(await failed.locator('#bootstrap-status').textContent(), /失败/);
  });
