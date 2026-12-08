import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { chromium } from 'playwright';
import { root } from './desktop_construction_support.mjs';
import { RunningHost, HttpClient, isolatedEnvironment } from './native_host_support.mjs';
import { buildNativeAlpha, buildNativeHost } from './native_runtime_artifacts.mjs';

for (const phone of [false, true]) {
  test(`catalog contributor settings, ${phone ? 'phone' : 'desktop'} Host`, {timeout:120000}, async t => {
    const executable = phone
      ? process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha()
      : process.env.BILIKARA_TEST_NATIVE_HOST_BINARY || await buildNativeHost();
    const home = await mkdtemp(path.join(tmpdir(), 'catalog-contributor-'));
    const data = path.join(home, 'data');
    await mkdir(data);
    if (!phone) await writeFile(path.join(data, '.bilikara-desktop-rust-preview'), 'desktop-rust-preview-v1\n');
    let host, browser;
    t.after(async () => {
      try { await browser?.close(); }
      finally {
        try { await host?.close(); }
        finally { await rm(home, {recursive:true, force:true}); }
      }
    });
    const assets = path.join(root, 'static');
    const args = phone ? [data, assets] : ['--headless','--port','0','--data-dir',data,'--static-dir',assets];
    host = await RunningHost.start(executable, home, args, isolatedEnvironment(home), phone);
    const hostOutput = [];
    for (const stream of [host.process.stdout, host.process.stderr]) stream.on('data', chunk => hostOutput.push(chunk));
    browser = await chromium.launch({headless:true, executablePath:process.env.BILIKARA_BROWSER_EXECUTABLE,
      args:['--disable-background-networking']});
    const context = await browser.newContext({viewport:phone ? {width:390,height:844} : {width:700,height:650},
      locale:'zh-CN', isMobile:phone, hasTouch:phone, reducedMotion:'reduce'});
    await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
    await context.addInitScript(phone => {
      localStorage.setItem('bilikara.update.automatic','false');
      if (phone) window.BilikaraHostWindow = {postMessage(raw) {
        if (raw === 'enter' || raw === 'exit') return;
        const {id} = JSON.parse(raw);
        queueMicrotask(() => this.onmessage({data:JSON.stringify({id, ok:true, data:{layout:'auto',orientation:'system'}})}));
      }};
    }, phone);
    const page = await context.newPage();
    page.setDefaultTimeout(10000);
    await page.goto(host.bootstrapUrl);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.capabilities?.native_host);
    if (phone) {
      await page.locator('[data-android-page="my"]').click();
      await page.locator('#android-open-settings').click();
    } else {
      await page.locator('#work-rail-settings').click();
    }
    const status = state => page.waitForFunction(key => document.getElementById('pool-contributor-status').dataset.i18n === key, state);
    await status('poolContributor.unset');
    const input = page.locator('#pool-contributor-key');
    await input.scrollIntoViewIfNeeded();
    assert.equal(await input.getAttribute('type'), 'password');
    const box = await input.boundingBox();
    assert.ok(box && box.height >= 44 && box.x >= 0 && box.x + box.width <= page.viewportSize().width);
    const key = 'browser-contributor-fixture';
    const save = page.locator('#pool-contributor-save');
    let release;
    const saveGate = new Promise(resolve => { release = resolve; });
    let writes = 0;
    await page.route('**/api/catalog/contributor-key', async route => {
      if (route.request().method() === 'POST') { writes++; await saveGate; }
      await route.continue();
    });
    await input.fill(key);
    await save.click();
    try {
      assert.equal(await save.isDisabled(), true);
      assert.equal(await save.getAttribute('aria-busy'), 'true');
      await page.locator('#pool-contributor-form').evaluate(form => form.requestSubmit());
    } finally { release(); }
    await status('poolContributor.set');
    assert.equal(writes, 1);
    assert.equal(await save.getAttribute('aria-busy'), null);
    assert.equal(await input.inputValue(), '');
    const route = '/api/catalog/contributor-key';
    assert.deepEqual(await host.api(route), {configured:true});
    const remote = new HttpClient(host.base);
    await remote.request('/remote');
    assert.equal((await remote.request(route)).status, 403);
    assert.equal(await page.evaluate(key => [localStorage, sessionStorage].some(store => JSON.stringify(store).includes(key)), key), false);
    await page.locator('#pool-contributor-clear').click();
    await status('poolContributor.unset');
    assert.deepEqual(await host.api(route), {configured:false});
    assert.equal(Buffer.concat(hostOutput).includes(Buffer.from(key)), false);
  });
}
