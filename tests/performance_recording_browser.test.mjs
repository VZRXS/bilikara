import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';
import {chromium} from 'playwright';

test('Host records committed geometry and keeps its video through freeze and thaw', {timeout:30000}, async t => {
  const browser = await chromium.launch({headless:true});
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:1600,height:950}});
  // Serve repository assets offline. Only the Tauri monitor response is simulated.
  await page.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== 'http://localhost' || url.pathname.startsWith('/api/')) return route.abort();
    const file = url.pathname === '/' ? 'index.html' : url.pathname.slice(1);
    const types = {js:'text/javascript',css:'text/css',json:'application/json',html:'text/html'};
    try {
      const body = await readFile(new URL('../static/' + file, import.meta.url));
      await route.fulfill({body,contentType:types[file.split('.').at(-1)] || 'application/octet-stream'});
    } catch { await route.abort(); }
  });
  await page.addInitScript(() => {
    window.__TAURI__ = {core:{invoke:async cmd => {
      if (cmd === 'performance_environment') return {
        displays:[], current_monitor:[0,0], webview2_version:'140.1', size:[1600,950], position:[0,0], scale:1
      };
      return null;
    }}};
  });
  await page.goto('http://localhost/');
  await page.waitForFunction(() => document.documentElement.dataset.hostColumns === 'two');
  await page.evaluate(() => {
    window.retainedVideo = document.createElement('video');
    elements.playerFrame.append(window.retainedVideo);
    document.getElementById('performance-record-button').click();
  });
  const read = () => page.evaluate(() => ({
    columns:document.documentElement.dataset.hostColumns,
    width:elements.playerPanel.style.getPropertyValue('--stage-frame-inline-size'),
    rendered:elements.playerFrame.getBoundingClientRect().width,
    node:elements.playerFrame.contains(window.retainedVideo),
  }));
  const wide = await read();
  assert.ok(wide.rendered > 0);
  await page.setViewportSize({width:800,height:700});
  await page.waitForFunction(() => document.documentElement.dataset.hostColumns === 'compact');
  const narrow = await read();
  assert.notEqual(narrow.width,wide.width);
  assert.notEqual(narrow.rendered,wide.rendered);
  await page.evaluate(() => document.getElementById('performance-freeze').click());
  await page.setViewportSize({width:1600,height:950});
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const frozen = await read();
  assert.equal(frozen.width,narrow.width);
  assert.equal(frozen.columns,'compact');
  await page.evaluate(() => document.getElementById('performance-freeze').click());
  await page.waitForFunction(() => document.documentElement.dataset.hostColumns === 'two');
  assert.deepEqual(await read(),wide);
  const record = await page.evaluate(() => {
    document.getElementById('performance-record-button').click();
    return diagnosticBrowserInfo().playback_performance;
  });
  assert.equal(record.schema_version,1);
  assert.equal(record.recording,false);
  assert.equal(record.frozen,false);
  assert.ok(record.sample.environment.some(e => e.frozen));
  assert.ok(record.sample.layout.counts.columns_changes >= 2);
  assert.ok(record.sample.layout.counts.frame_changes >= 2);
  assert.ok(record.sample.layout.counts.stage_resize > 0);
});
