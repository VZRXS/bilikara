// Desktop Host visual refinements: fullscreen, rating header geometry and the
// optional playback ambience, on the actual native Host with real styles.
import assert from 'node:assert/strict';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import test, { before } from 'node:test';
import { chromium } from 'playwright';
import { root } from './desktop_construction_support.mjs';
import { buildNativeAlpha } from './native_runtime_artifacts.mjs';
import { RunningHost, isolatedEnvironment } from './native_host_support.mjs';

const nativeLimit = process.platform !== 'linux' && 'Linux Chromium fixtures; Windows/macOS native WebViews remain separate';
let alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
before(async () => { if (process.platform === 'linux') alpha ||= await buildNativeAlpha(); }, { timeout: 300000 });

async function open(t, { playableMedia = false } = {}) {
  mkdirSync(path.join(root, '.tmp'), { recursive: true });
  const home = mkdtempSync(path.join(root, '.tmp/Desktop polish 中文 & '));
  const video = path.join(home, 'video.mp4'), audio = path.join(home, 'audio.m4a');
  if (playableMedia) {
    copyFileSync(path.join(root, 'tests/fixtures/bbdown/video-reordered-start.mp4'), video);
    copyFileSync(path.join(root, 'tests/fixtures/bbdown/audio.m4a'), audio);
  } else {
    writeFileSync(video, Buffer.from('layout video bytes')); writeFileSync(audio, Buffer.from('layout audio bytes'));
  }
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
  if (playableMedia) await page.waitForFunction(() => {
    const session = state.hostPlaybackSession;
    return isCurrentHostPlaybackSession(session, session?.video, session?.audio)
      && session?.video?.dataset?.playerItemId === state.data.current_item.id;
  });
  t.after(() => assert.deepEqual(errors, []));
  return page;
}

const headingState = page => page.evaluate(() => {
  const heading = document.querySelector('.player-panel > .panel-head .stage-title-block');
  const context = document.getElementById('stage-context');
  const titleVisible = heading.querySelector('#current-title').getBoundingClientRect().width > 0;
  return { heading: titleVisible ? getComputedStyle(heading).display : 'none',
    context: context.getBoundingClientRect().width > 0 && getComputedStyle(context).display !== 'none' };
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

test('desktop rating keeps its title and close row before shared scope tabs in every language', { skip: nativeLimit, timeout: 90000 }, async t => {
  const page = await open(t);
  await page.locator('#work-rail-queue').click();
  await page.locator('#open-rating-button').waitFor({ state: 'visible' });
  await page.waitForFunction(() => !document.getElementById('open-rating-button').disabled);
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => setLanguage(language), language);
    await page.locator('#open-rating-button').click();
    const modal = page.locator('.rating-modal:not(.closing)');
    await modal.waitFor({ state: 'visible' });
    // Measure the settled header: wall time can advance before the compositor
    // finishes its scale animation, making the header/content gap look smaller.
    await modal.locator('.rating-card').evaluate(async card => {
      await Promise.all(card.getAnimations().map(animation => animation.finished));
    });
    const geometry = await modal.evaluate(node => {
      const box = element => { const r = element.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom }; };
      const tabs = node.querySelector('.rating-tabs'), close = node.querySelector('.rating-close'), card = node.querySelector('.rating-card');
      const header = node.querySelector('.rating-header'), title = header.querySelector('h2'), content = node.querySelector('[data-rating-content]');
      return { headerFirst: node.querySelector('.rating-body').firstElementChild === header,
        tabsSecond: header.nextElementSibling === tabs, closeInHeader: header.contains(close),
        header: box(header), tabs: box(tabs), close: box(close), card: box(card), content: box(content),
        labelled: card.getAttribute('aria-labelledby') === title.id && Boolean(title.textContent.trim()),
        tabHeights: [...tabs.children].map(tab => tab.getBoundingClientRect().height),
        title: node.querySelector('.rating-song-title')?.textContent || '' };
    });
    assert.equal(geometry.headerFirst && geometry.tabsSecond && geometry.closeInHeader, true, `${language}: header, scope and content retain their DOM/focus order`);
    assert.equal(geometry.labelled, true, `${language}: the stable heading names the dialog`);
    const overlaps = geometry.tabs.left < geometry.close.right && geometry.close.left < geometry.tabs.right
      && geometry.tabs.top < geometry.close.bottom && geometry.close.top < geometry.tabs.bottom;
    assert.equal(overlaps, false, `${language}: rating switch and close action overlap ${JSON.stringify(geometry)}`);
    assert.ok(geometry.tabs.top - geometry.header.bottom >= 11.5, `${language}: header has the shared 12px content gap`);
    assert.ok(geometry.content.top - geometry.tabs.bottom >= 11.5, `${language}: song details follow the scope tabs`);
    assert.ok(geometry.tabHeights.every(height => Math.abs(height - 48) < 0.5), `${language}: rating uses shared segmented targets`);
    assert.ok(geometry.close.right <= geometry.card.right && geometry.close.top >= geometry.card.top, `${language}: close stays inside the card`);
    assert.ok(geometry.title.length > 0, `${language}: the dialog names its song`);
    await page.keyboard.press('Escape');
    await modal.waitFor({ state: 'hidden' });
  }
});

test('playback ambience loads covers only when enabled and keeps the cache-state badge', { skip: nativeLimit, timeout: 90000 }, async t => {
  const page = await open(t, { playableMedia: true });
  const held = await page.evaluate(() => {
    // The real native startup already selects fixture-first. A transition
    // freezes that current item as its primary until its countdown completes.
    // Hold the clock steady while independently inspecting appearance choices.
    state.eventSource?.close();
    fetchState = async () => false;
    for (const [index, item] of [state.data.current_item, ...state.data.playlist].entries()) {
      item.cover_url = `https://i0.hdslb.com/bfs/archive/fixture-${index}.jpg`;
      item.cache_status = 'ready';
    }
    showSongTransitionOverlayForData(state.data);
    clearLocalAdvanceDelay({ hideOverlay: false });
    return { current: state.data.current_item.id, primary: state.localAdvanceOverlayPrimaryItem?.id,
      following: state.localAdvanceOverlayFollowItems?.map(item => item.id) };
  });
  assert.deepEqual(held, { current: 'fixture-first', primary: 'fixture-first', following: ['fixture-second', 'fixture-third'] });
  const renderUpNext = () => page.evaluate(() => {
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
  assert.equal(on.modelCover, 'https://i0.hdslb.com/bfs/archive/fixture-0.jpg', 'an active transition keeps its frozen current song');
  assert.deepEqual(on.rowCovers, ['https://i0.hdslb.com/bfs/archive/fixture-1.jpg', 'https://i0.hdslb.com/bfs/archive/fixture-2.jpg']);
  assert.ok(on.sources.filter(Boolean).length >= 2, 'covers load once ambience is on');
  assert.equal(on.lazy, true);
  assert.equal(on.badgeState, 'ready');
  assert.equal(on.badge, on.reference, 'the up-next badge keeps the shared cache-state surface');
  // The fixture's covers fail to load, so the row is given its state here.
  const line = await page.evaluate(() => {
    const row = elements.playerFrame.querySelector('.player-delay-list-row + .player-delay-list-row');
    row.classList.add('has-cover');
    const { borderRadius, boxShadow } = getComputedStyle(row);
    return { borderRadius, drawn: boxShadow !== 'none' };
  });
  assert.deepEqual(line, { borderRadius: '0px', drawn: true }, 'the line between rows with covers is straight');

  await page.evaluate(() => new Promise(resolve => clearLocalAdvanceDelay({ resetInFlight: true, onOverlayHidden: resolve })));
  const next = await renderUpNext();
  assert.equal(next.modelCover, 'https://i0.hdslb.com/bfs/archive/fixture-1.jpg', 'without an active hold the first waiting song is primary');
  assert.deepEqual(next.rowCovers, ['https://i0.hdslb.com/bfs/archive/fixture-2.jpg']);
  assert.ok(next.sources.filter(Boolean).length >= 2);
  assert.equal(next.badgeState, 'ready');
  assert.equal(next.badge, next.reference);

  await page.evaluate(() => applyPlaybackAmbience(false));
  const again = await renderUpNext();
  assert.ok(again.sources.every(source => source === null), 'turning ambience off clears cover sources');
});
