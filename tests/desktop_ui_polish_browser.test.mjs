// Desktop Host visual refinements: fullscreen, rating header geometry and the
// optional playback ambience, on the actual native Host with real styles.
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import test, { before } from 'node:test';
import { chromium } from 'playwright';
import { root } from './desktop_construction_support.mjs';
import { buildNativeAlpha } from './native_runtime_artifacts.mjs';
import { RunningHost, isolatedEnvironment } from './native_host_support.mjs';

const nativeLimit = process.platform !== 'linux' && 'Linux Chromium fixtures; Windows/macOS native WebViews remain separate';
let alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
before(async () => { if (process.platform === 'linux') alpha ||= await buildNativeAlpha(); }, { timeout: 300000 });

async function open(t) {
  mkdirSync(path.join(root, '.tmp'), { recursive: true });
  const home = mkdtempSync(path.join(root, '.tmp/Desktop polish 中文 & '));
  const video = path.join(home, 'video.mp4'), audio = path.join(home, 'audio.m4a');
  writeFileSync(video, Buffer.from('layout video bytes')); writeFileSync(audio, Buffer.from('layout audio bytes'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally { try { await host?.close(); } finally { rmSync(home, { recursive: true, force: true }); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static'), video, audio, '3'], isolatedEnvironment(home), true);
  browser = await chromium.launch({ headless: true });
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await context.addCookies([...host.cookies].map(([name, value]) => ({ name, value, url: host.base })));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base);
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.current_item && state.data.playlist?.length >= 1);
  await page.evaluate(() => { document.documentElement.dataset.hostPlatform = 'desktop'; render(); });
  t.after(() => assert.deepEqual(errors, []));
  return page;
}

const headingState = page => page.evaluate(() => {
  const heading = document.querySelector('.player-panel > .panel-head .host-peer-heading');
  const context = document.getElementById('stage-context');
  return { heading: getComputedStyle(heading).display, context: context.getBoundingClientRect().width > 0 && getComputedStyle(context).display !== 'none' };
});

test('desktop fullscreen hides the stage heading and singer line on native and DOM paths', { skip: nativeLimit, timeout: 90000 }, async t => {
  const page = await open(t);
  assert.deepEqual(await headingState(page), { heading: 'grid', context: true }, 'windowed stage shows the singer line');
  // Native shell path: the Tauri window marks the panel instead of DOM fullscreen.
  await page.evaluate(() => document.querySelector('.player-panel').classList.add('is-tauri-fullscreen'));
  assert.deepEqual(await headingState(page), { heading: 'none', context: false }, 'native fullscreen');
  await page.evaluate(() => document.querySelector('.player-panel').classList.remove('is-tauri-fullscreen'));
  assert.deepEqual(await headingState(page), { heading: 'grid', context: true });
  // Browser path: a real user gesture enters DOM fullscreen on the same panel.
  await page.evaluate(() => {
    const trigger = Object.assign(document.createElement('button'), { id: 'fixture-fullscreen', textContent: 'fullscreen' });
    trigger.style.cssText = 'position:fixed;left:0;top:0;z-index:2147483647';
    trigger.onclick = () => document.querySelector('.player-panel').requestFullscreen();
    document.body.appendChild(trigger);
  });
  await page.locator('#fixture-fullscreen').click();
  await page.waitForFunction(() => document.fullscreenElement === document.querySelector('.player-panel'));
  assert.deepEqual(await headingState(page), { heading: 'none', context: false }, 'DOM fullscreen');
  await page.evaluate(() => document.exitFullscreen());
  await page.waitForFunction(() => !document.fullscreenElement);
  assert.deepEqual(await headingState(page), { heading: 'grid', context: true });
});

test('desktop rating switch leads the dialog without meeting the close action in every language', { skip: nativeLimit, timeout: 90000 }, async t => {
  const page = await open(t);
  await page.locator('#work-rail-queue').click();
  await page.locator('#open-rating-button').waitFor({ state: 'visible' });
  await page.waitForFunction(() => !document.getElementById('open-rating-button').disabled);
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => setLanguage(language), language);
    await page.locator('#open-rating-button').click();
    const modal = page.locator('.rating-modal:not(.closing)');
    await modal.waitFor({ state: 'visible' });
    await page.waitForTimeout(260);
    const geometry = await modal.evaluate(node => {
      const box = element => { const r = element.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom }; };
      const tabs = node.querySelector('.rating-tabs'), close = node.querySelector('.rating-close'), card = node.querySelector('.rating-card');
      return { first: node.querySelector('.rating-body').firstElementChild === tabs, tabs: box(tabs), close: box(close), card: box(card),
        title: node.querySelector('.rating-song-title')?.textContent || '' };
    });
    assert.equal(geometry.first, true, `${language}: switch leads DOM/focus order`);
    const overlaps = geometry.tabs.left < geometry.close.right && geometry.close.left < geometry.tabs.right
      && geometry.tabs.top < geometry.close.bottom && geometry.close.top < geometry.tabs.bottom;
    assert.equal(overlaps, false, `${language}: rating switch and close action overlap ${JSON.stringify(geometry)}`);
    assert.ok(geometry.close.left - geometry.tabs.right >= 8, `${language}: at least an 8px gap before the close action`);
    assert.ok(geometry.close.right <= geometry.card.right && geometry.close.top >= geometry.card.top, `${language}: close stays inside the card`);
    assert.ok(geometry.title.length > 0, `${language}: the dialog names its song`);
    await page.keyboard.press('Escape');
    await modal.waitFor({ state: 'hidden' });
  }
});

test('playback ambience loads covers only when enabled and keeps the cache-state badge', { skip: nativeLimit, timeout: 90000 }, async t => {
  const page = await open(t);
  const renderUpNext = () => page.evaluate(() => {
    for (const [index, item] of [state.data.current_item, ...state.data.playlist].entries()) {
      item.cover_url = `https://i0.hdslb.com/bfs/archive/fixture-${index}.jpg`;
      item.cache_status = 'ready';
    }
    const model = { ...presentationOverlayModel(), visible: true, deadline: Date.now() + 60000, durationMs: 60000 };
    const overlay = presentationRendererApi().renderScene(elements.playerFrame, { overlay: model });
    const images = [...overlay.querySelectorAll('img.player-delay-cover, img.player-delay-backdrop')];
    const badge = overlay.querySelector('.player-delay-now-row > .player-delay-play-icon');
    const reference = overlay.querySelector('.player-delay-list-row .player-delay-list-index');
    const paint = node => { const style = getComputedStyle(node); return [style.backgroundColor, style.borderTopColor, style.color].join('|'); };
    return { modelCover: model.cover, rowCovers: model.rows.map(row => row.cover),
      sources: images.map(image => image.getAttribute('src')), lazy: images.every(image => image.loading === 'lazy'),
      shown: images.filter(image => !image.hidden).length, badgeState: badge.dataset.cacheState,
      badge: paint(badge), reference: reference && paint(reference) };
  });
  const off = await renderUpNext();
  assert.equal(off.modelCover, '');
  assert.ok(off.rowCovers.every(cover => cover === ''), 'models carry no cover while ambience is off');
  assert.ok(off.sources.every(source => source === null), 'hidden cover images never receive a source');
  assert.equal(off.shown, 0);
  assert.equal(off.lazy, true);

  await page.evaluate(() => applyPlaybackAmbience(true));
  assert.equal(await page.evaluate(() => localStorage.getItem('bilikara.ui.playbackAmbience')), 'true');
  const on = await renderUpNext();
  assert.match(on.modelCover, /fixture-1\.jpg$/, 'the up-next primary is the first waiting song');
  assert.ok(on.sources.filter(Boolean).length >= 2, 'covers load once ambience is on');
  assert.equal(on.lazy, true);
  assert.equal(on.badgeState, 'ready');
  assert.equal(on.badge, on.reference, 'the up-next badge keeps the shared cache-state surface');

  await page.evaluate(() => applyPlaybackAmbience(false));
  const again = await renderUpNext();
  assert.ok(again.sources.every(source => source === null), 'turning ambience off clears cover sources');
});
