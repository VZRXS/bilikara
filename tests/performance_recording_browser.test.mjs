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
  await page.locator('[data-host-workspace="settings"]').click();
  for (const width of [700,1600]) {
    await page.setViewportSize({width,height:950});
    for (const lang of ['zh','en','ja']) {
      await page.evaluate(language => setLanguage(language),lang);
      const row = page.locator('#performance-diagnostics-row');
      await row.scrollIntoViewIfNeeded();
      const metrics = await row.evaluate(el => {
        const button = el.querySelector('button'), label = el.querySelector('label');
        const rect = button.getBoundingClientRect(), bounds = el.getBoundingClientRect();
        const copy = getComputedStyle(document.getElementById('diagnostic-copy-button'));
        return {surface:getComputedStyle(button).backgroundColor, peerSurface:copy.backgroundColor,
          height:rect.height, rightGap:bounds.right - rect.right, labelCase:getComputedStyle(label).textTransform,
          labelSpacing:getComputedStyle(label).letterSpacing, overflow:el.scrollWidth - el.clientWidth,
          pressed:button.getAttribute('aria-pressed')};
      });
      assert.equal(metrics.surface,metrics.peerSurface);
      assert.equal(metrics.height,30);
      assert.ok(metrics.rightGap >= -1 && metrics.rightGap < 2,JSON.stringify(metrics));
      assert.ok(metrics.overflow <= 1);
      assert.equal(metrics.labelCase,'none');
      assert.ok(['normal','0px'].includes(metrics.labelSpacing));
      assert.equal(metrics.pressed,'false');
    }
  }
  await page.waitForFunction(() => document.documentElement.dataset.hostColumns === 'two');
  await page.evaluate(() => {
    window.retainedVideo = document.createElement('video');
    elements.playerFrame.append(window.retainedVideo);
  });
  await page.locator('#performance-record-button').click();
  const read = () => page.evaluate(() => ({
    columns:document.documentElement.dataset.hostColumns,
    width:elements.playerPanel.style.getPropertyValue('--stage-frame-inline-size'),
    rendered:elements.playerFrame.getBoundingClientRect().width,
    node:elements.playerFrame.contains(window.retainedVideo),
  }));
  const wide = await read();
  assert.equal(await page.locator('#performance-record-button').getAttribute('aria-pressed'),'true');
  assert.ok(wide.rendered > 0);
  await page.setViewportSize({width:800,height:700});
  await page.waitForFunction(() => document.documentElement.dataset.hostColumns === 'compact');
  const narrow = await read();
  assert.notEqual(narrow.width,wide.width);
  assert.notEqual(narrow.rendered,wide.rendered);
  await page.locator('label[for="performance-freeze"]').click();
  await page.setViewportSize({width:1600,height:950});
  await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const frozen = await read();
  assert.equal(frozen.width,narrow.width);
  assert.equal(frozen.columns,'compact');
  const duringFreeze = await page.evaluate(() => {
    const recording = state.performanceRecording;
    const count = recording.counts.measure, skips = recording.counts.frozen_skips;
    schedulePersistentStageMeasurement();
    measurePersistentStage();
    return {countDelta:recording.counts.measure - count, skipsDelta:recording.counts.frozen_skips - skips,
      resizeSkips:skips};
  });
  assert.equal(duringFreeze.countDelta,0);
  assert.equal(duringFreeze.skipsDelta,2);
  assert.ok(duringFreeze.resizeSkips > 0);
  await page.locator('label[for="performance-freeze"]').click();
  await page.waitForFunction(() => document.documentElement.dataset.hostColumns === 'two');
  assert.deepEqual(await read(),wide);
  await page.evaluate(() => { window.retainedRecording = state.performanceRecording; });
  await page.emulateMedia({reducedMotion:'reduce'});
  await page.locator('#work-rail-queue').click();
  await page.locator('#performance-record-button').waitFor({state:'hidden'});
  assert.equal(await page.evaluate(() => Boolean(state.performanceRecording) && state.performanceRecording === window.retainedRecording),true);
  await page.locator('#work-rail-settings').click();
  await page.locator('#performance-record-button').waitFor({state:'visible'});
  await page.locator('#performance-record-button').click();
  const record = await page.evaluate(() => diagnosticBrowserInfo().playback_performance);
  assert.equal(record.schema_version,1);
  assert.equal(record.recording,false);
  assert.equal(record.frozen,false);
  assert.ok(record.sample.environment.some(e => e.frozen));
  assert.ok(record.sample.layout.counts.columns_changes >= 2);
  assert.ok(record.sample.layout.counts.frame_changes >= 2);
  assert.ok(record.sample.layout.counts.stage_resize > 0);
  assert.equal(await page.locator('#performance-record-button').getAttribute('aria-pressed'),'false');
  const changes = record.sample.layout.measurements.filter(m => m.changed);
  assert.equal(record.sample.layout.transition_count,changes.length);
  for (const [i, change] of changes.entries()) {
    assert.ok(Math.abs(change.at_ms + change.duration_ms - record.sample.layout.transitions[i].at_ms) < .02);
  }
});
