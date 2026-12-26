import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { chromium } from 'playwright';
import { root } from './desktop_construction_support.mjs';
import { RunningHost, HttpClient, isolatedEnvironment } from './native_host_support.mjs';
import { buildNativeAlpha, buildNativeHost } from './native_runtime_artifacts.mjs';

function contrast(a, b) {
  const luminance = color => color.match(/\d+/g).slice(0,3).map(Number)
    .map(value => value / 255)
    .reduce((sum, value, index) => sum + [0.2126,0.7152,0.0722][index] *
      (value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4), 0);
  const levels = [luminance(a),luminance(b)].sort((x,y) => y-x);
  return (levels[0]+0.05)/(levels[1]+0.05);
}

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
    const clear = page.locator('#pool-contributor-clear');
    assert.equal(await save.isDisabled(), true);
    assert.equal(await clear.isVisible(), false, 'without a key there is nothing to clear');
    await input.fill('   ');
    assert.equal(await save.isDisabled(), true, 'whitespace alone cannot be saved');
    await input.fill(key);
    for (const theme of ['light','dark','blue']) {
      await page.evaluate(theme => applyTheme(theme), theme);
      const visuals = await page.locator('#pool-contributor-form').evaluate(async form => {
        await new Promise(requestAnimationFrame);
        await Promise.allSettled(form.getAnimations({subtree:true}).map(animation => animation.finished));
        const box = node => {
          const {top,right,bottom,left,height}=node.getBoundingClientRect();
          return {top,right,bottom,left,height};
        };
        const field=form.querySelector('input'), status=document.getElementById(field.getAttribute('aria-describedby'));
        const heading=form.closest('.settings-section').querySelector('.settings-section-heading');
        const controls=[...form.querySelectorAll('button')], primary=getComputedStyle(controls[0]);
        const surface=getComputedStyle(form.closest('html[data-host-layout="portrait"] .settings-section') || form);
        const group=form.querySelector('.settings-field-actions'), supporting=getComputedStyle(status);
        // The shell is what is seen of the compact field: its edge, height and focus.
        const shell=field.parentElement, fieldBorder=getComputedStyle(shell).boxShadow;
        field.focus();
        const fieldFocus=getComputedStyle(shell);
        const focus={color:fieldFocus.outlineColor, style:fieldFocus.outlineStyle, width:fieldFocus.outlineWidth, offset:fieldFocus.outlineOffset, active:field===document.activeElement && field.matches(':focus-visible')};
        field.blur();
        return {field:box(shell), controls:controls.map(box), group:box(group), status:box(status),
          inHeading:heading.contains(status), title:box(heading.querySelector('h3')), heading:box(heading),
          surface:surface.backgroundColor, statusColor:supporting.color, statusWeight:supporting.fontWeight,
          foreground:primary.color, background:primary.backgroundColor, statusSize:supporting.fontSize,
          fieldBorder, focus};
      });
      assert.deepEqual([visuals.field.height, ...visuals.controls.map(control=>control.height)], [34, 32]);
      assert.ok(visuals.controls[0].left>=visuals.field.right && Math.abs(visuals.controls[0].top-visuals.field.top-1)<=.5, 'the field and its action share one row');
      assert.ok(visuals.controls.every(control => control.left>=visuals.group.left-.5 && control.right<=visuals.group.right+.5));
      assert.ok(visuals.inHeading && visuals.status.top>=visuals.heading.top-.5 && visuals.status.bottom<=visuals.heading.bottom+.5);
      assert.ok(visuals.status.right<=visuals.heading.right+.5 && visuals.status.bottom<=visuals.field.top);
      assert.ok(visuals.status.left>=visuals.title.right-.5 || visuals.status.top>=visuals.title.bottom-.5);
      assert.equal(visuals.statusSize,'14px');
      assert.equal(visuals.statusWeight,'400');
      if (theme === 'light') {
        assert.equal(visuals.background,'rgb(208, 90, 63)');
        assert.equal(visuals.foreground,'rgb(255, 255, 255)');
        assert.equal(contrast(visuals.foreground,visuals.background).toFixed(2),'4.03');
      } else assert.ok(contrast(visuals.foreground,visuals.background)>=4.5,`${theme} primary action contrast ${visuals.foreground} on ${visuals.background}`);
      assert.ok(contrast(visuals.statusColor,visuals.surface)>=4.5,`${theme} status contrast ${visuals.statusColor} on ${visuals.surface}`);
      assert.ok(contrast(visuals.fieldBorder,visuals.surface)>=3,`${theme} field boundary contrast`);
      assert.equal(visuals.focus.style,'solid');
      assert.deepEqual([visuals.focus.width,visuals.focus.offset,visuals.focus.active],['1px','-1px',true]);
      assert.ok(contrast(visuals.focus.color,visuals.surface)>=3,`${theme} field focus contrast`);
    }
    if (!phone) {
      const project = page.getByRole('link',{name:'VZRXS/bilikara'});
      assert.equal(await project.getAttribute('href'),'https://github.com/VZRXS/bilikara');
      assert.equal(await page.locator('#developer-mode-trigger').isVisible(),false);
      await project.evaluate(link => link.addEventListener('click', event => {
        link.dataset.keyboardActivation = String(event.detail === 0);
        event.preventDefault();
      }, {once:true}));
      await project.press('Enter');
      assert.equal(await project.getAttribute('data-keyboard-activation'),'true');
      await host.api('/api/session-users/add',{name:'VZRXS'});
      await page.evaluate(()=>fetchState());
      const developer=page.locator('#developer-mode-trigger');
      await developer.click();
      await page.locator('#bilikara-secret-modal').waitFor({state:'visible'});
      await page.locator('#bilikara-secret-close').click();
      assert.equal(await developer.evaluate(button=>document.activeElement===button),true);
    }
    let release;
    const saveGate = new Promise(resolve => { release = resolve; });
    let writes = 0;
    await page.route('**/api/catalog/contributor-key', async route => {
      if (route.request().method() === 'POST') {
        await route.fulfill({status:500,json:{ok:false}});
      } else await route.continue();
    });
    await save.click();
    await status('poolContributor.failed');
    assert.equal(await input.inputValue(),key,'a failed save keeps the masked draft');
    assert.equal(await save.isEnabled(),true);
    await page.unroute('**/api/catalog/contributor-key');
    await page.route('**/api/catalog/contributor-key', async route => {
      if (route.request().method() === 'POST') { writes++; await saveGate; }
      await route.continue();
    });
    const idleSize = await save.boundingBox();
    await save.click();
    try {
      assert.equal(await save.isDisabled(), true);
      assert.equal(await save.getAttribute('aria-busy'), 'true');
      const busySize = await save.boundingBox();
      const size = box => [box.width, box.height].map(length => Math.round(length * 100) / 100);
      assert.deepEqual(size(busySize),size(idleSize),'the busy label keeps the button size');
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
    assert.equal(await save.isDisabled(),true);
    assert.equal(await clear.isEnabled(),true);
    assert.deepEqual([(await clear.boundingBox()).height, await clear.evaluate(node => {const title = node.closest('.settings-section-heading').getBoundingClientRect(), box = node.getBoundingClientRect(); return title.height < 26 && Math.abs(title.right - box.right) < 1 && getComputedStyle(node).backgroundColor !== 'rgba(0, 0, 0, 0)';})], [32, true], 'a small action at the end of the title, which stays one line high');
    await clear.click();
    await status('poolContributor.unset');
    await clear.waitFor({state:'hidden'});
    assert.deepEqual(await host.api(route), {configured:false});
    assert.equal(Buffer.concat(hostOutput).includes(Buffer.from(key)), false);
  });
}
