import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';

test('Remote reconnect controls wait for a live LAN snapshot and fit a 360px menu', {timeout:45000}, async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:360,height:740}, serviceWorkers:'block'});
  const origin = 'http://remote.test';
  const assets = path.join(root, 'static');
  const snapshot = {state_revision:5, remote_session_id:'fixture', session_users:['Singer'], playlist:[]};
  let hostAvailable = true;
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    if (url.pathname.startsWith('/api/')) {
      if (!hostAvailable) return route.fulfill({status:503, json:{ok:false}});
      const data = url.pathname === '/api/remote-identity'
        ? {registered:true, name:'Singer', session_id:'fixture'} : snapshot;
      return route.fulfill({json:{ok:true, data}});
    }
    const asset = path.resolve(assets, '.' + (url.pathname === '/remote' ? '/remote.html' : url.pathname));
    return asset.startsWith(assets + path.sep) && existsSync(asset) ? route.fulfill({path:asset}) : route.abort();
  });
  await page.addInitScript(() => {
    window.streams = [];
    window.EventSource = class extends EventTarget {
      constructor() { super(); streams.push(this); this.readyState = 1; }
      close() { this.readyState = 2; }
    };
  });
  const emit = (type, data) => page.evaluate(([type,data]) => {
    streams[streams.length-1].dispatchEvent(new MessageEvent(type,{data:JSON.stringify(data)}));
  }, [type,data]);
  await page.goto(origin + '/remote');
  await page.waitForFunction(() => streams.length > 0);
  await emit('state',snapshot);
  const menu = page.locator('#remote-menu-reconnect');
  const issue = page.locator('#remote-issue-reconnect');
  await page.locator('#remote-menu-toggle').click();
  assert.equal(await menu.boundingBox(),null);
  assert.equal(await issue.boundingBox(),null);
  hostAvailable = false;
  await emit('error');
  await issue.waitFor({state:'visible'});
  await page.locator('#remote-menu-toggle').click();
  const hits = await issue.evaluate(button => {
    const toast = button.closest('.app-toast').getBoundingClientRect();
    const dock = document.getElementById('playback-dock');
    const bar = dock.getBoundingClientRect();
    const x = Math.max(toast.left,bar.left) + 12;
    const y = (Math.max(toast.top,bar.top) + Math.min(toast.bottom,bar.bottom)) / 2;
    const action = button.getBoundingClientRect();
    return {
      overlap:x < Math.min(toast.right,bar.right) && y > Math.max(toast.top,bar.top) && y < Math.min(toast.bottom,bar.bottom),
      playback:dock.contains(document.elementFromPoint(x,y)),
      reconnect:button.contains(document.elementFromPoint(action.x+action.width/2,action.y+action.height/2)),
    };
  });
  assert.deepEqual(hits,{overlap:true, playback:true, reconnect:true});
  await page.locator('#remote-menu-toggle').click();
  for (const language of ['en','zh','ja']) {
    await page.evaluate(language => setLanguage(language), language);
    const label = await page.evaluate(() => t('remote.reconnect'));
    assert.notEqual(label,'remote.reconnect');
    for (const button of [issue,menu]) {
      assert.equal(await button.innerText(),label);
      const bounds = await button.boundingBox();
      assert.equal(bounds.height,30,language + ' ' + label);
      assert.ok(bounds.x >= 0 && bounds.x + bounds.width <= 360);
    }
  }
  const previous = await page.evaluate(() => streams.length);
  await menu.click();
  assert.equal(await page.evaluate(() => streams.length),previous+1);
  assert.equal(await page.evaluate(() => streams[streams.length-2].readyState),2);
  for (const button of [menu,issue]) {
    assert.equal(await button.getAttribute('aria-busy'),'true');
    assert.equal(await button.isDisabled(),true);
    assert.equal(await button.innerText(),await page.evaluate(() => t('remote.reconnecting')));
    await button.evaluate(node => node.click());
  }
  assert.equal(await page.evaluate(() => streams.length),previous+1);
  await emit('state',{...snapshot,state_revision:4});
  assert.equal(await menu.isDisabled(),true);
  await emit('error');
  await page.waitForFunction(() => !document.querySelector('#remote-issue-reconnect').disabled);
  await issue.click();
  await emit('state',snapshot);
  await issue.waitFor({state:'hidden'});
  assert.equal(await menu.getAttribute('aria-busy'),null);
  assert.equal(await menu.boundingBox(),null);
  assert.equal(await issue.boundingBox(),null);
});
