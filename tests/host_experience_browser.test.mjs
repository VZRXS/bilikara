import {assertFocusBoundary} from './browser/focus_boundary.mjs';
import {openHostSettingControl} from './browser/host_tool_navigation.mjs';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import test, { before } from 'node:test';
import { chromium, webkit } from 'playwright';
import { root, runNative } from './desktop_construction_support.mjs';
import { buildNativeAlpha, buildNativeHost } from './native_runtime_artifacts.mjs';
import { RunningHost, isolatedEnvironment, removeAfterHosts } from './native_host_support.mjs';
import { watchStateReload } from './browser_state_reload.mjs';
import { atRest, inputSeen, watchInput } from './browser/input.mjs';
import { useShippedFont } from './browser/native_page.mjs';

const require = createRequire(import.meta.url);
const ratingDialog = require('./browser/remote_rating_dialog.cjs');
let alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY, desktop;
before(async () => {
  if (process.platform !== 'linux') return;
  mkdirSync(path.join(root, '.tmp'), { recursive: true });
  alpha ||= await buildNativeAlpha();
  desktop = process.env.BILIKARA_TEST_NATIVE_HOST_BINARY || await buildNativeHost();
}, { timeout: 300000 });

async function open(t, engine, role = 'host', input = {}, desktopEntry = false, hostPlatform = 'desktop') {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Host experience 中文 & '));
  let host, browser;
  t.after(async () => {
    try {
      await browser?.close();
    } finally {
      try { await host?.close(); }
      finally { rmSync(home, {recursive: true, force: true}); }
    }
  });
  host = await RunningHost.start(desktopEntry ? desktop : alpha, home, desktopEntry
    ? ['--data-dir', path.join(home, 'data'), '--static-dir', path.join(root, 'static')]
    : [home, path.join(root, 'static')], isolatedEnvironment(home), !desktopEntry);
  await host.api('/api/session-users/add', { name: 'Alice' });
  browser = await engine.launch({ headless: true });
  const context = await browser.newContext({ ...input, viewport: role === 'host'
    ? { width: 1920, height: 1080 } : { width: 440, height: 956 } });
  if (role === 'host') await context.addCookies([...host.cookies].map(([name, value]) => ({ name, value, url: host.base })));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (role === 'host' && !desktopEntry && ['/', '/index.html'].includes(url.pathname)) {
      const response = await route.fetch();
      return route.fulfill({response, body:(await response.text()).replace('data-host-platform="android"', `data-host-platform="${hostPlatform}"`)});
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  const reloadWithState = watchStateReload(page, engine.name(), host.base, error => errors.push(error.message));
  await page.goto(host.base + (role === 'remote' ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.session_user_entries?.length === 1);
  if (role === 'remote') {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', { name: 'Alice', claim: true })));
    await page.locator('#remote-identity-modal').waitFor({ state: 'hidden' });
  }
  t.after(() => assert.deepEqual(errors, []));
  return { page, home, host, reloadWithState };
}

// Shared contrast helpers (from the UI line test helpers; no aesthetic assertions).
async function controlContrast(action, backdrop = null) {
  return action.evaluate(async (button, backdrop) => {
    await Promise.allSettled(button.getAnimations().map(animation => animation.finished));
    const css = getComputedStyle(button), box = button.getBoundingClientRect();
    const luminance = color => {
      const [r, g, b] = color.match(/\d+/g).map(Number).map(v => v / 255)
        .map(v => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const values = [luminance(css.color), luminance(backdrop || css.backgroundColor)].sort((a, b) => a - b);
    return {
      ratio: (values[1] + 0.05) / (values[0] + 0.05), color: css.color, fill: css.backgroundColor,
      size: css.fontSize, width: box.width, height: box.height,
      accent: getComputedStyle(document.documentElement).getPropertyValue('--accent').trim().toLowerCase(),
    };
  }, backdrop);
}

async function paintedBackdrop(label, {sampleParentGap = false} = {}) {
  await label.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
  const surface = sampleParentGap ? label.locator('..') : label;
  const point = sampleParentGap && await label.evaluate(node => {
    const row = node.parentElement.getBoundingClientRect(), box = node.getBoundingClientRect();
    // Sample the gap beside the readout, clear of both the digits and the slider track.
    return {x: Math.floor(box.left - row.left) - 2, y: Math.floor(box.top - row.top + box.height / 2)};
  });
  const png = await surface.screenshot(sampleParentGap ? {scale: 'css'} : {});
  return label.page().evaluate(async ({encoded, point}) => {
    const bytes = Uint8Array.from(atob(encoded), char => char.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes], {type: 'image/png'}));
    const canvas = document.createElement('canvas');
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const context = canvas.getContext('2d');
    context.drawImage(bitmap, 0, 0);
    bitmap.close();
    if (point) {
      const [r, g, b, alpha] = context.getImageData(point.x, point.y, 1, 1).data;
      if (alpha !== 255) throw new Error('Expected an opaque pixel in the volume control gap');
      return `rgb(${r}, ${g}, ${b})`;
    }
    // The most frequent interior pixel samples the surface around a label or icon.
    // Ignore the border, rounded corners and antialiased strokes.
    const insetX = Math.floor(canvas.width / 5), insetY = Math.floor(canvas.height / 5);
    const pixels = context.getImageData(insetX, insetY, canvas.width - 2 * insetX, canvas.height - 2 * insetY).data;
    const counts = new Map();
    let mostFrequent = '', maximum = 0;
    for (let i = 0; i < pixels.length; i += 4) {
      const rgb = `rgb(${pixels[i]}, ${pixels[i + 1]}, ${pixels[i + 2]})`;
      const count = (counts.get(rgb) || 0) + 1;
      counts.set(rgb, count);
      if (count > maximum) { maximum = count; mostFrequent = rgb; }
    }
    return mostFrequent;
  }, {encoded: png.toString('base64'), point});
}

const nativeLimit = process.platform !== 'linux'
  && 'Linux Chromium/WebKit interaction fixtures; Windows/macOS native WebViews remain separate';

for (const engine of [chromium, webkit]) {
  test(`${engine.name()} Remote restores keyboard focus after closing scan assistance [UR-029]`, {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const { page } = await open(t, engine, 'remote');
    await page.setViewportSize({ width: 320, height: 568 });
    const menu = page.locator('#remote-menu-toggle');
    await menu.click();
    await page.locator('#ktv-menu-toggle').click();
    const scan = page.locator('#ktv-menu-scan');
    await page.waitForFunction(() => !document.querySelector('#ktv-menu-scan').disabled);
    await scan.focus();
    await page.keyboard.press('Enter');
    const dialog = page.locator('#ktv-remote-modal');
    await dialog.waitFor({ state: 'visible' });
    await page.locator('#ktv-remote-close').focus();
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'hidden' });
    await page.waitForFunction(() => document.activeElement === document.querySelector('#remote-menu-toggle'),
      undefined, { timeout: 2500 });
    const box = await menu.boundingBox();
    assert.ok(box && box.width > 0 && box.height > 0);
    assert.equal(await menu.evaluate(el => {
      const r = el.getBoundingClientRect();
      return el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
    }), true);
    await page.keyboard.press('Enter');
    assert.equal(await menu.getAttribute('aria-expanded'), 'true');
  });
}

test('Remote scan assistance opens without a transparent reduced-motion frame [UR-037]', {
  skip: nativeLimit, timeout: 45000,
}, async t => {
  const { page } = await open(t, chromium, 'remote');
  for (const reducedMotion of ['no-preference', 'reduce']) {
    await page.emulateMedia({ reducedMotion });
    await page.locator('#remote-menu-toggle').click();
    const scan = page.locator('#ktv-menu-scan');
    if (!await scan.isVisible()) await page.locator('#ktv-menu-toggle').click();
    await page.waitForFunction(() => !document.getElementById('ktv-menu-scan').disabled);
    const first = await scan.evaluate(button => new Promise(resolve => {
      const dialog = document.getElementById('ktv-remote-modal');
      const observer = new MutationObserver(() => {
        if (!dialog.open) return;
        observer.disconnect();
        resolve({
          opacity: Number(getComputedStyle(dialog).opacity),
          width: dialog.getBoundingClientRect().width, layout: dialog.offsetWidth,
          durations: dialog.getAnimations().map(a => a.effect.getTiming().duration),
        });
      });
      observer.observe(dialog, { attributes: true, attributeFilter: ['open'] });
      button.click();
    }));
    if (reducedMotion === 'reduce') {
      assert.equal(first.opacity, 1);
      assert.ok(Math.abs(first.width - first.layout) < 1);
    } else {
      assert.ok(first.durations.some(duration => duration > 1));
    }
    await page.locator('#ktv-remote-close').click();
    await page.locator('#ktv-remote-modal').waitFor({ state: 'hidden' });
  }
});

test('Remote rating card and backdrop honor reduced motion on their first frame [UR-038]', {
  skip: nativeLimit, timeout: 45000,
}, async t => {
  const { page } = await open(t, chromium, 'remote');
  await page.locator('#playback-dock').click();
  await page.waitForFunction(() => !playbackSheetGesture.active);
  for (const reducedMotion of ['no-preference', 'reduce']) {
    await page.emulateMedia({ reducedMotion });
    const first = await page.evaluate(() => {
      const item = {id: 'rating-motion', bvid: 'BV0000000001', display_title: 'Fixture song'};
      state.data.current_item = item;
      renderCurrentItem(item);
      renderCurrentRatingButton(item);
      elements.openRatingButton.click();
      const root = document.querySelector('.rating-modal:not(.closing)');
      const card = root.querySelector('.rating-card');
      const backdrop = root.querySelector('.rating-modal-backdrop');
      const duration = node => node.getAnimations().map(a => a.effect.getTiming().duration);
      return {
        cardOpacity: Number(getComputedStyle(card).opacity), backdropOpacity: Number(getComputedStyle(backdrop).opacity),
        width: card.getBoundingClientRect().width, layout: card.offsetWidth,
        cardMotion: duration(card), backdropMotion: duration(backdrop),
      };
    });
    if (reducedMotion === 'reduce') {
      assert.equal(first.cardOpacity, 1);
      assert.ok(Math.abs(first.width - first.layout) < 1);
      assert.equal(first.backdropOpacity, 1);
    } else {
      assert.ok(first.cardMotion.some(ms => ms > 1));
      assert.ok(first.backdropMotion.some(ms => ms > 1));
    }
    await page.locator('.rating-modal .rating-close').click();
    await page.locator('.rating-modal').waitFor({ state: 'hidden' });
  }
});

test('Remote rating keeps its save action on one line beside a long secondary action', {
  skip: nativeLimit, timeout: 60000,
}, async t => {
  const { page } = await open(t, chromium, 'remote');
  await page.locator('#playback-dock').click();
  await page.waitForFunction(() => !playbackSheetGesture.active);
  for (const width of [320, 360, 393]) {
    await page.setViewportSize({ width, height: 800 });
    for (const language of ['zh', 'en', 'ja']) {
      const actions = await page.evaluate(async language => {
        await setLanguage(language);
        const item = { id: 'rating-actions', bvid: 'BV0000000001', owner_mid: 42, owner_uid: 42, display_title: 'Fixture song' };
        state.data.current_item = item;
        renderCurrentItem(item);
        openRatingPrompt(item, { manual: true });
        await new Promise(requestAnimationFrame);
        const root = document.querySelector('.rating-modal:not(.closing)');
        const add = root.querySelector('[data-rating-add-up]');
        add.textContent = t('rating.addUp');
        const lines = node => { const range = document.createRange(); range.selectNodeContents(node); return new Set([...range.getClientRects()].map(rect => Math.round(rect.top))).size; };
        const save = root.querySelector('[data-rating-submit]');
        const result = { lines: lines(save), clipped: [save, add].some(node => node.scrollWidth > node.clientWidth + 1), height: save.offsetHeight, inside: save.parentElement.scrollWidth <= save.parentElement.clientWidth + 1 };
        closeRatingPrompt({ submit: false });
        return result;
      }, language);
      const name = `${width}px ${language} ${JSON.stringify(actions)}`;
      assert.equal(actions.lines, 1, name);
      assert.ok(!actions.clipped && actions.inside && actions.height >= 44, name);
      await page.waitForFunction(() => !document.querySelector('.rating-modal'));
    }
  }
});

test('Remote song detail duration stays readable with a single outer blur [UR-022]', {
  skip: nativeLimit, timeout: 60000,
}, async t => {
  const { page } = await open(t, chromium, 'remote');
  await page.locator('#remote-request-search-tab').click();
  await page.evaluate(() => renderSharedSearchResults([{
    title: 'Fixture song', bvid: 'BV0000000001', url: 'https://www.bilibili.com/video/BV0000000001', duration: 95,
  }]));
  await page.locator('#shared-search-results .search-result-cover').click();
  const chip = page.locator('.song-detail-duration:visible');
  assert.equal(await chip.innerText(), '1:35');
  for (const theme of ['light', 'dark', 'blue']) {
    await page.evaluate(theme => applyTheme(theme), theme);
    const filters = await chip.evaluate(n => [n.closest('.song-detail-card'), n].map(e => getComputedStyle(e).backdropFilter));
    assert.match(filters[0], /blur\(/);
    assert.equal(filters[1], 'none');
    const paint = await controlContrast(chip, await paintedBackdrop(chip));
    assert.ok(paint.ratio >= 4.5, theme + ' duration contrast ' + paint.ratio.toFixed(2));
  }
});

test('Remote dock and queue menus blur only the outer surface [UR-017]', {
  skip: nativeLimit, timeout: 45000,
}, async t => {
  const { page } = await open(t, chromium, 'remote');
  await page.evaluate(() => {
    state.eventSource?.close();
    const song = {id: 'blur-fixture', display_title: 'Fixture song', requester_name: 'Alice'};
    state.data.playlist = [song];
    renderQueue([song]);
  });
  await page.locator('.queue-item .menu-toggle').click();
  for (const theme of ['light', 'dark', 'blue']) {
    await page.evaluate(value => applyTheme(value), theme);
    for (const [panel, child] of [
      ['#playback-dock', '.playback-dock-cover'],
      ['.queue-panel', '.queue-item .menu-content'],
    ]) {
      const surface = page.locator(panel), inner = surface.locator(child);
      assert.ok(await inner.isVisible());
      assert.match(await surface.evaluate(n => getComputedStyle(n).backdropFilter), /blur\(/);
      assert.equal(await inner.evaluate(n => getComputedStyle(n).backdropFilter), 'none', theme + ' ' + child);
    }
  }
});

test('Remote pool opens at full size on the first reduced-motion frame [UR-036]', {
  skip: nativeLimit, timeout: 45000,
}, async t => {
  const { page } = await open(t, chromium, 'remote');
  await page.setViewportSize({ width: 360, height: 740 });
  const dialog = page.locator('#gatcha-pool-config-sheet');
  for (const reducedMotion of ['no-preference', 'reduce']) {
    await page.emulateMedia({ reducedMotion });
    const sample = await page.locator('#gatcha-pool-config-toggle').evaluate(async button => {
      button.click();
      const sheet = document.getElementById('gatcha-pool-config-sheet');
      const panel = sheet.querySelector('.binding-sheet-panel');
      const backdrop = sheet.querySelector('.binding-sheet-backdrop');
      const first = {
        opacity: Number(getComputedStyle(panel).opacity),
        backdrop: Number(getComputedStyle(backdrop).opacity),
        width: panel.getBoundingClientRect().width, layout: panel.offsetWidth,
      };
      await new Promise(resolve => requestAnimationFrame(resolve));
      const transforms = panel.getAnimations().filter(a => a.transitionProperty === 'transform');
      return { first, transforms: transforms.map(a => a.effect.getTiming().duration) };
    });
    if (reducedMotion === 'reduce') {
      assert.equal(sample.first.opacity, 1);
      assert.equal(sample.first.backdrop, 1);
      assert.ok(Math.abs(sample.first.width - sample.first.layout) < 1);
      assert.deepEqual(sample.transforms, []);
    } else {
      assert.ok(sample.transforms.some(duration => duration > 1), JSON.stringify(sample));
    }
    await page.locator('#gatcha-pool-config-sheet-close').click();
    await dialog.waitFor({ state: 'hidden' });
  }
});

test('karaoke stats discards late replies and queued refreshes after close', {
  skip: nativeLimit, timeout: 45000,
}, async t => {
  const {page} = await open(t, chromium, 'host', {}, true);
  await page.locator('#work-rail-history').click();
  for (const reducedMotion of ['reduce', 'no-preference']) {
    await page.emulateMedia({reducedMotion});
    for (const fails of [false, true]) {
      const result = await page.evaluate(async fails => {
        const originalFetch = window.fetch;
        const signals = [];
        let release;
        const delayed = new Promise(resolve => { release = resolve; });
        window.fetch = (url, options) => {
          if (!String(url).startsWith('/api/stats/summary?')) return originalFetch(url, options);
          signals.push(options.signal);
          return delayed.then(() => {
            if (fails) throw new Error('late stats failure');
            return Response.json({ok:true, data:{scope:'device', range:'all', totals:{plays:0}}});
          });
        };
        try {
          document.querySelector('#history-stats-button').click();
          const panel = document.querySelector('#play-stats');
          const body = panel.querySelector('.stats-body');
          BilikaraPlayStats.sync({session_played:[]}, {session_played:[{item_id:'new'}]});
          const closed = new Promise(resolve => panel.addEventListener('close', resolve, {once:true}));
          panel.querySelector('[data-act=close]').click();
          await closed;
          release();
          await new Promise(resolve => requestAnimationFrame(resolve));
          return {aborted:signals[0].aborted, requests:signals.length, attached:panel.isConnected, children:body.childNodes.length};
        } finally {
          window.fetch = originalFetch;
        }
      }, fails);
      assert.deepEqual(result, {aborted:true, requests:1, attached:false, children:0}, JSON.stringify({reducedMotion, fails}));
    }
  }
});

// The scope picker replaces the former dropdown: a view tab, then a cover or tag.
async function chooseScope(page, value) {
  const view = value === 'pool' ? 'pool' : value.slice(0, value.indexOf(':'));
  await page.locator(`[data-scope-view="${view}"]`).click();
  if (view !== 'pool') await page.locator(`[data-scope-value="${value}"]`).click();
}

for (const scale of [1, 1.25, 1.5]) {
  test(`desktop Gacha pool geometry at ${scale * 100}% display scaling`, {skip: nativeLimit, timeout: 120000}, async t => {
    const {page} = await open(t, chromium, 'host', {deviceScaleFactor: scale}, true);
    await page.emulateMedia({reducedMotion: 'reduce'});
    const owners = Array.from({length: 24}, (_, i) => ({uid: String(100 + i), name: 'Music library ' + i, count: 50}));
    owners[0].name = 'MusicLibrary'.repeat(12);
    await page.route('**/api/gatcha/pool-config*', route => route.fulfill({json: {ok: true, data: {
      scope: 'pool', uid_options: owners, favlist_folder_options: [{id: '546', title: 'Favorites', count: 8}],
    }}}));
    await page.setViewportSize({width: 700, height: 600});
    await page.locator('#work-rail-random').click();
    await page.waitForSelector('.host-tool-sheet-open');
    const layouts = new Set();
    for (const [width, height] of [[700,600], [1024,768], [1280,800], [1920,1080]]) {
      await page.setViewportSize({width, height});
      for (const lang of ['zh', 'en', 'ja']) {
        await page.evaluate(lang => setLanguage(lang), lang);
        await page.locator('#gatcha-pool-config-toggle').click();
        await page.waitForFunction(() => !elements.poolConfigScope.disabled && !state.poolConfigLoading);
        for (const theme of ['light', 'dark', 'blue']) {
          await page.evaluate(theme => applyTheme(theme), theme);
          const bounds = await page.evaluate(() => {
            const card = document.querySelector('.gatcha-pool-config-card');
            const box = node => {
              const {left, top, right, bottom, height} = node.getBoundingClientRect();
              return {left, top, right, bottom, height};
            };
            const one = selector => box(card.querySelector(selector));
            return {
              layout: document.documentElement.dataset.hostColumns, dpr: devicePixelRatio,
              card: box(card), header: one('.selection-modal-head'), scope: one('[data-gatcha-scope-tabs]'),
              weight: one('#gatcha-pool-weight-label'), slider: one('#gatcha-pool-weight-slider'),
              list: one('.pool-config-source-list'), actions: one('.selection-modal-actions'),
              overflowingOption: [...card.querySelectorAll('.pool-config-option')].some(node => node.scrollWidth > node.clientWidth + 1),
              headings: [...card.querySelectorAll('.pool-config-list-head')].map(head => ({
                title: box(head.querySelector('h3')), tools: box(head.querySelector('.pool-config-bulk-actions')),
                button: box(head.querySelector('button')),
              })),
            };
          });
          layouts.add(bounds.layout);
          const detail = JSON.stringify({width, lang, theme, ...bounds});
          assert.equal(bounds.dpr, scale);
          assert.equal(bounds.scope.height, 48, detail);
          assert.equal(bounds.overflowingOption, false, detail);
          for (const {title, tools, button} of bounds.headings) {
            assert.ok(bounds.slider.bottom <= Math.min(title.top, tools.top) + 0.5, detail);
            assert.ok(title.right <= tools.left + 0.5 || title.bottom <= tools.top + 0.5, detail);
            assert.equal(button.height, 32, detail);
          }
          for (const [upper, lower] of [[bounds.header,bounds.scope], [bounds.scope,bounds.weight],
            [bounds.weight,bounds.slider], [bounds.slider,bounds.list], [bounds.list,bounds.actions]]) {
            assert.ok(upper.bottom <= lower.top + 0.5, detail);
          }
          assert.ok(bounds.card.left >= 0 && bounds.card.right <= width && bounds.card.top >= 0
            && bounds.actions.bottom <= height && bounds.list.height > 0, detail);
          await chooseScope(page, 'tag:宝可梦系列');
          assert.equal(await page.locator('#gatcha-pool-weight-slider').boundingBox(), null);
          assert.equal(await page.locator('#gatcha-pool-source-list').boundingBox(), null);
          // Tags replace the personal pool in the same scroll owner; no empty
          // band is left between the list, its summary and the actions.
          const picked = await page.locator('.gatcha-pool-config-card').evaluate(node => {
            const box = selector => node.querySelector(selector).getBoundingClientRect();
            const panel = box('[data-gatcha-scope-panel]'), summary = box('[data-gatcha-scope-summary]'), actions = box('.selection-modal-actions');
            return {card: node.getBoundingClientRect().bottom, panel: panel.height, listGap: summary.top - panel.bottom,
              actionGap: actions.top - summary.bottom, actions: actions.bottom};
          });
          assert.ok(picked.panel > 0 && picked.listGap >= 0 && picked.listGap <= 16
            && picked.actionGap >= 0 && picked.actionGap <= 16 && picked.actions <= height, JSON.stringify(picked));
          await chooseScope(page, 'pool');
        }
        await page.locator('#gatcha-pool-config-modal-cancel').click();
      }
    }
    assert.deepEqual(layouts, new Set(['compact', 'two']));
  });
}

for (const role of ['host', 'remote']) {
  test(role + ' karaoke stats keeps history, stage geometry, periods and accessible slides', {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const {page} = await open(t, chromium, role, {reducedMotion:'reduce',hasTouch:true}, role === 'host');
    let plays = 2, sparse = false, release;
    let pending = new Promise(resolve => { release = resolve; });
    await page.route('**/api/stats/summary?*', async route => {
      await pending;
      const range = new URL(route.request().url()).searchParams.get('range');
      const song = {bvid:'BV1234567890',title:'Karaoke '.repeat(20),count:2,top_singer:'Mika',owner_name:'Test',cover_url:''};
      const king = {singer:'Mika',favorite_song:song,count:2,share:1};
      await route.fulfill({json:{ok:true,data:{range,scope:'device',from:1700000000,to:1702000000,timezone:'Asia/Tokyo',
        totals:{plays,distinct_songs:1,sessions:1,distinct_singers:1,unnamed_plays:1},
        top_songs:[song],karaoke_king:sparse?[]:[king],top_tags:sparse?[]:[{tag:'Rock',count:2,share:1}],
        tag_unavailable:sparse, night_owl:sparse?null:{singer:'Mika',latest_at:1700000000,latest_local_time:'04:59',night_minutes:1439,late_night_count:2,song},
      }}});
    });
    if(role==='remote') await page.setViewportSize({width:360,height:760});
    await page.locator(role==='host'?'#work-rail-history':'#history-view-button').click();
    const entry=page.locator('#history-stats-button'),panel=page.locator('#play-stats');
    if (role === 'remote') {
      await page.evaluate(() => {
        state.eventSource?.close();
        delete state.data.capabilities.stats;
        renderListHeader(state.data.playlist, state.data.history);
      });
      assert.equal(await entry.isVisible(), false);
      for (const supported of [true, false, true]) {
        await page.evaluate(supported => {
          state.data.capabilities.stats = supported;
          renderListHeader(state.data.playlist, state.data.history);
        }, supported);
        assert.equal(await entry.isVisible(), supported);
      }
    }
    await entry.click();
    await panel.locator('.stats-skeleton[aria-busy=true]').waitFor();
    release();
    await panel.locator('[data-card=intro]').waitFor();
    assert.equal(await panel.locator('.sc').count(),6);
    assert.equal(await panel.locator('.chip-few').count(),6);
    assert.equal(await panel.locator('.scope-chip').evaluate(n=>n.tagName),'SPAN');
    assert.equal(await panel.locator('.anon').evaluate(el=>getComputedStyle(el).fontStyle),'italic');
    assert.equal(await panel.locator('.deck-nav, .deck-count').count(),0);
    if(role==='host') {
      const stage=await page.locator('.left-column').boundingBox(), rect=await panel.boundingBox();
      assert.ok(rect.x >= stage.x+stage.width-1);
      assert.equal(await panel.evaluate(el=>el.matches(':modal')),false);
      assert.equal(await panel.locator('.desk-scroll').evaluate(el=>getComputedStyle(el).overflowY),'auto');
      assert.equal(await panel.locator('.deck-hint, .deck, .progress').count(),0);
      assert.ok(rect.height>240);
      assert.ok(await panel.locator('.sc--song .sc-inner').evaluate(el=>getComputedStyle(el).gridTemplateColumns.split(' ').length===2));
      const moon = await panel.locator('.night-moon').boundingBox(), clock = await panel.locator('.night-clock').boundingBox();
      assert.ok(moon.x + moon.width <= clock.x || moon.y + moon.height <= clock.y);
      for (const lang of ['ja','en','zh']) {
        await page.evaluate(lang=>setLanguage(lang),lang);
        assert.ok(await panel.locator('.sc--night').evaluate(card => {
          const range = document.createRange(), moon = card.querySelector('.night-moon').getBoundingClientRect();
          range.selectNodeContents(card.querySelector('.sc-h'));
          const title = range.getBoundingClientRect();
          return title.right <= moon.left || title.top >= moon.bottom;
        }), lang+': the desktop moon covers the night title');
      }
      assert.ok(await panel.locator('.sc--intro').evaluate(card => {
        const eyebrow = card.querySelector('.sc-eb').getBoundingClientRect();
        const stars = [...card.querySelectorAll('.twinkle')].map(star => star.getBoundingClientRect());
        return stars.length > 0 && stars.every(star => star.bottom <= eyebrow.top || star.top >= eyebrow.bottom);
      }));
      await page.setViewportSize({width:700,height:760});
      await page.waitForSelector('.app-shell[data-narrow-tool-layout=overlay] #play-stats');
      for (const theme of ['light','dark','blue']) {
        await page.evaluate(theme=>applyTheme(theme),theme);
        const surface = await panel.evaluate(el=>{
          const style = getComputedStyle(el);
          return {filter:style.backdropFilter, color:style.backgroundColor, rgb:style.getPropertyValue('--modal-surface-rgb').trim()};
        });
        assert.equal(surface.filter,'none',theme);
        assert.equal(surface.color,`rgb(${surface.rgb})`,theme);
      }
    } else {
      assert.equal(await panel.evaluate(el=>el.matches(':modal')),true);
      const hint = panel.locator('.deck-hint');
      const liveCount = panel.locator('.sr-only[aria-live=polite]');
      const shown = async () => {
        await panel.locator('.deck-hint.is-visible').waitFor();
        await page.waitForFunction(()=>getComputedStyle(document.querySelector('#play-stats .deck-hint')).opacity==='1');
      };
      const faded = () => page.waitForFunction(()=>getComputedStyle(document.querySelector('#play-stats .deck-hint')).opacity==='0');
      const staysHidden = async () => {
        await hint.evaluate(n=>new Promise((resolve,reject)=>setTimeout(()=>{
          if (n.classList.contains('is-visible')) reject(new Error('The hint appeared again'));
          else resolve();
        },500)));
        assert.equal(await hint.evaluate(n=>getComputedStyle(n).opacity),'0');
      };
      // Open in desktop mode and reach the final poster without navigating a phone deck.
      await panel.locator('[data-act=close]').click();
      await page.setViewportSize({width:701,height:600});
      await entry.click();
      const desktopList = panel.locator('.desk-scroll');
      await desktopList.locator('.sc--summary').waitFor({state:'attached'});
      assert.equal(await hint.count(),0);
      await desktopList.evaluate(el=>{el.scrollTop=el.scrollHeight;});
      await desktopList.locator('.sc--summary.play').waitFor();
      await page.setViewportSize({width:360,height:760});
      await panel.locator('.sc--summary.is-active').waitFor();
      assert.equal(await liveCount.textContent(),'6 / 6');
      await staysHidden();
      await panel.locator('[data-act=close]').click();
      await entry.click();

      assert.equal(await liveCount.textContent(),'1 / 6');
      assert.deepEqual(await liveCount.evaluate(el=>[el.offsetWidth,el.offsetHeight]),[1,1]);
      await shown();
      const geometry = await hint.evaluate(el=>{
        const chip=el.getBoundingClientRect(), card=el.parentElement.querySelector('.is-active').getBoundingClientRect();
        const x=chip.left+chip.width/2, y=chip.top+chip.height/2;
        return {size:[chip.width,chip.height], offset:[x-card.right,y-(card.top+card.height/2)],
          bottom:el.parentElement.getBoundingClientRect().bottom-card.bottom,
          hit:!!document.elementFromPoint(x,y)?.closest('.deck'), pointer:getComputedStyle(el).pointerEvents,
          motion:[...el.querySelectorAll('path')].map(path=>getComputedStyle(path).animationName),
          fade:getComputedStyle(el).transitionDuration};
      });
      assert.deepEqual(geometry,{size:[32,32],offset:[0,0],bottom:20,hit:true,pointer:'none',motion:['none','none'],fade:'0.12s'});
      assert.equal(await hint.getAttribute('aria-hidden'),'true');
      await panel.locator('[data-range="30d"]').click();
      await panel.locator('.sc--intro.is-active').waitFor();
      await shown();
      await panel.locator('[data-range=all]').click();
      await panel.locator('.sc--intro.is-active').waitFor();
      await shown();
      await page.emulateMedia({reducedMotion:'no-preference'});
      await panel.evaluate(el=>el.getAnimations().find(animation=>animation.animationName==='stats-panel-in')?.finished);
      const motion = await hint.evaluate(async el=>{
        const chevron=el.querySelector('.hint-chevron'), style=getComputedStyle(chevron);
        const hop=chevron.getAnimations()[0];
        hop.pause();
        await hop.ready;
        const position = time => {
          hop.currentTime=240+time;
          return chevron.getBoundingClientRect().x;
        };
        const start=position(0);
        const offsets=[240,440,600,700,1300].map(time=>Number((position(time)-start).toFixed(2)));
        hop.play();
        return {name:style.animationName, duration:style.animationDuration, ease:style.animationTimingFunction,
          fade:getComputedStyle(el).transitionDuration, offsets};
      });
      assert.deepEqual(motion,{name:'stats-hint-hop',duration:'2s',ease:'cubic-bezier(0.3, 0.7, 0.4, 1)',fade:'0.24s',offsets:[6,0,3,0,0]});
      const track=panel.locator('.deck'), box=await track.boundingBox();
      const x=box.x+box.width*.8,y=box.y+box.height*.5;
      await page.mouse.click(x,y);
      assert.equal(await hint.evaluate(el=>getComputedStyle(el).opacity),'1');
      await page.mouse.move(x,y);
      await page.mouse.down();
      await page.mouse.move(x-8,y);
      assert.equal(await hint.evaluate(el=>el.classList.contains('is-visible')),true);
      await page.mouse.move(x-9,y);
      assert.deepEqual(await hint.evaluate(el=>[el.classList.contains('is-visible'),getComputedStyle(el).transitionDuration]),[false,'0.16s']);
      await faded();
      await page.mouse.up();
      assert.equal(await liveCount.textContent(),'1 / 6');
      await panel.locator('[data-range="30d"]').click();
      await panel.locator('.sc--intro.is-active').waitFor();
      await staysHidden();
      await page.emulateMedia({reducedMotion:'reduce'});
      await panel.locator('[data-act=close]').click();
      await entry.click();
      await shown();
      const firstCard = await panel.locator('.sc--intro').elementHandle();
      const cdp=await page.context().newCDPSession(page);
      const swipe = async (x,y,dx) => {
        await cdp.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[{x,y}]});
        for(let step=1;step<=6;step++) await cdp.send('Input.dispatchTouchEvent',{type:'touchMove',touchPoints:[{x:x+dx*step/6,y}]});
        // Rest before lifting: on a slow runner the moves arrive bunched up, and their speed
        // would carry the deck past the next card.
        await page.waitForTimeout(120);
        await cdp.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});
      };
      const chip=await hint.boundingBox();
      await swipe(chip.x+chip.width/2,chip.y+chip.height/2,-box.width*.60);
      await panel.locator('.sc--song.is-active').waitFor();
      await faded();
      await track.press('Home');
      await panel.locator('.sc--intro.is-active').waitFor();
      const secondProgress = panel.locator('[data-go="1"]');
      assert.equal(await secondProgress.evaluate(el=>el.offsetHeight),44);
      await secondProgress.click();
      await panel.locator('.sc--song.is-active').waitFor();
      await faded();
      assert.equal(await liveCount.textContent(),'2 / 6');
      assert.equal(await firstCard.evaluate(el=>el.isConnected),true);
      assert.deepEqual(await panel.locator('.progress .done').evaluateAll(nodes=>nodes.map(n=>n.dataset.go)),['0']);
      await swipe(x,y,-box.width*.60);
      await panel.locator('.sc--tag.is-active').waitFor();
      assert.equal(await panel.locator('[data-range="all"]').getAttribute('aria-pressed'),'true','poster gestures stay in the deck');
      const header=await panel.locator('.stats-head').boundingBox();
      await swipe(header.x+header.width-32,header.y+header.height-5,-100);
      assert.equal(await panel.locator('[data-range="all"]').getAttribute('aria-pressed'),'true','the fixed header excludes range gestures');
      const bottom=await panel.locator('.deck-wrap').boundingBox();
      await swipe(bottom.x+bottom.width-34,bottom.y+bottom.height-10,-100);
      assert.equal(await panel.locator('[data-range="all"]').getAttribute('aria-pressed'),'true','the bottom gutter excludes range gestures');
      await panel.locator('.sc--tag.is-active').waitFor();
      await track.press('End');
      await panel.locator('.sc--summary.is-active').waitFor();
      assert.equal(await liveCount.textContent(),'6 / 6');
      assert.equal(await hint.evaluate(el=>getComputedStyle(el).opacity),'0');
      await panel.locator('[data-act=replay]').click();
      await panel.locator('.sc--intro.is-active').waitFor();
      await staysHidden();
      await track.press('ArrowRight');
      await panel.locator('.sc--song.is-active').waitFor();
      await panel.locator('[data-range="30d"]').click();
      await panel.locator('.sc--song.is-active').waitFor();
      assert.equal(await liveCount.textContent(),'2 / 6','switching range retains the current poster');
      assert.equal(await panel.locator('[data-range="30d"]').getAttribute('aria-pressed'),'true','the segmented control switches range');
      await staysHidden();
      await track.press('ArrowLeft');
      await panel.locator('.sc--intro.is-active').waitFor();
      for(const width of [360,700]) {
        await page.setViewportSize({width,height:760});
        for(const lang of ['zh','en','ja']) {
          await page.evaluate(lang=>setLanguage(lang),lang);
          const colors = new Set();
          for(const theme of ['light','dark','blue']) {
            await page.evaluate(theme=>applyTheme(theme),theme);
            const measure=await panel.evaluate(el=>{
              const cover=el.querySelector('.sc--intro'), number=cover.querySelector('[data-to]');
              return {width:el.clientWidth,scroll:el.scrollWidth,
                gradient:getComputedStyle(cover).backgroundImage, value:number.textContent,
                duration:getComputedStyle(el.querySelector('.is-active .rise')).animationDuration,
                overflowing:[...el.querySelectorAll('.sc-inner')].some(n=>n.scrollWidth>n.clientWidth+1)};
            });
            assert.ok(measure.scroll<=measure.width+1 && !measure.overflowing,JSON.stringify({lang,width,theme,measure}));
            assert.ok(measure.gradient.includes('gradient')); colors.add(measure.gradient);
            assert.equal(measure.value,'2'); assert.equal(measure.duration,'0.12s');
          }
          assert.equal(colors.size,3);
          const nightText = await panel.locator('.sc--night .sc-p').textContent();
          assert.ok(nightText.includes({zh:'唱了《Karaoke',en:'sang “Karaoke',ja:'「Karaoke'}[lang]));
          assert.ok(!nightText.includes('2023'));
          assert.equal(await panel.locator('.scope-chip').textContent(),{zh:'本机',en:'This device',ja:'この端末'}[lang]);
        }
      }
      const intro = await panel.locator('.sc--intro').elementHandle();
      await page.mouse.move(x,y);
      await page.mouse.down();
      await page.setViewportSize({width:701,height:760});
      assert.equal(await intro.evaluate(el=>el.closest('.deck')!==null),true,'the drag retains the deck across a breakpoint');
      await page.mouse.up();
      await panel.locator('.desk-scroll').waitFor();
      assert.equal(await panel.locator('.deck-hint, .deck, .progress').count(),0);
      assert.equal(await intro.evaluate(el=>el===document.querySelector('#play-stats .sc--intro')),true);
      await page.setViewportSize({width:700,height:760});
      await track.waitFor();
      assert.equal(await intro.evaluate(el=>el===document.querySelector('#play-stats .sc--intro')),true);
      await staysHidden();
      sparse=true;
      await panel.locator('[data-range=all]').click();
      await panel.locator('[data-card=summary]').waitFor({state:'attached'});
      assert.equal(await panel.locator('.sc').count(),3);
      plays=0;
      await panel.locator('[data-range="30d"]').click();
      await panel.locator('[data-card=empty]').waitFor();
      assert.equal(await panel.locator('.deck-nav, .deck-hint, .progress:not([hidden])').count(),0);
      assert.equal(await panel.locator('[data-act=to-all]').isVisible(),true);

      // Reopen from a scrolled deck while the next reply is pending, then empty.
      plays=2;
      await panel.locator('[data-act=to-all]').click();
      await secondProgress.click();
      await panel.locator('.sc--song.is-active').waitFor();
      const oldTrack = await panel.locator('.deck').elementHandle();
      plays=0;
      pending = new Promise(resolve => { release = resolve; });
      await panel.locator('[data-act=close]').click();
      assert.equal(await panel.count(),0);
      await entry.click();
      await panel.locator('.stats-skeleton').waitFor();
      await oldTrack.evaluate(async n=>{
        n.dispatchEvent(new Event('scroll'));
        await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
      });
      release();
      await panel.locator('.sc--empty.is-active').waitFor();
      assert.equal(await liveCount.textContent(),'1 / 1');

      await page.emulateMedia({reducedMotion:'no-preference'});
      const exit = await panel.evaluate(el=>{
        el.querySelector('[data-act=close]').click();
        const style=getComputedStyle(el);
        const result=[el.open,!!el.querySelector('.deck'),style.animationName,style.animationDuration];
        document.getElementById('history-stats-button').click();
        return result;
      });
      assert.deepEqual(exit,[true,true,'stats-panel-out','0.16s']);
      await panel.locator('.sc--empty.is-active').waitFor();
      await panel.evaluate(()=>new Promise(r=>setTimeout(r,200)));
      assert.equal(await entry.getAttribute('aria-expanded'),'true');
      await panel.locator('[data-act=close]').click();
      await panel.waitFor({state:'detached'});
      await page.emulateMedia({reducedMotion:'reduce'});
      await entry.click();
      await panel.locator('.sc--empty.is-active').waitFor();
      const emptyBox=await track.boundingBox();
      await swipe(emptyBox.x+emptyBox.width*.8,emptyBox.y+emptyBox.height-24,-110);
      assert.equal(await panel.locator('[data-range="all"]').getAttribute('aria-pressed'),'true','a single poster also excludes range gestures');
      await panel.locator('[data-range="30d"]').click();
      await panel.locator('.sc--empty.is-active').waitFor();
      assert.equal(await panel.locator('[data-range="30d"]').getAttribute('aria-pressed'),'true');
      await cdp.detach();
    }
    await panel.locator('[data-act=close]').click();
    assert.equal(await entry.getAttribute('aria-expanded'),'false');
    assert.equal(await entry.evaluate(n=>n===document.activeElement),true);
  });
  test(role + ' Gacha scope selector saves a category or tag and draws once', {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const {page} = await open(t, chromium, role);
    await page.emulateMedia({reducedMotion: 'reduce'});
    if (role === 'host') await page.locator('#work-rail-random').click();
    else await page.setViewportSize({width: 360, height: 740});
    let saved = {scope: 'pool', uid_weight: 50, excluded_uids: [], excluded_favlist_folders: []}, draws = 0;
    await page.route('**/api/gatcha/pool-config*', route => {
      if (route.request().method() === 'POST') saved = route.request().postDataJSON();
      return route.fulfill({json: {ok: true, data: {...saved, uid_options: [{uid:'123', name:'Fixture UP', count:4}],
        favlist_folder_options: [{id:'456', title:'Fixture folder', count:2}]}}});
    });
    const choices = {'category:vocaloid': 'VOCALOID fixture', 'tag:偶像': 'Idol fixture'};
    let drawGate;
    await page.route('**/api/gatcha/candidate*', async route => {
      draws++;
      await drawGate;
      await route.fulfill({json: {ok: true, data: {bvid: 'BV1234567890', title: choices[saved.scope],
        catalog_stale: true, catalog_reason: draws === 1 ? 'shrink_rejected' : 'shrink_accepted_after_confirm',
        source: 'sheets', url: 'https://www.bilibili.com/video/BV1234567890'}}});
    });
    // This fixture exercises an already logged-in client, including its existing draw guard.
    // The real Host's poll reports a logged-out account. Drain any response
    // already in flight before installing the fixture's account state.
    if (role === 'host') {
      await page.evaluate(() => { fetchState = async () => false; });
      await page.waitForFunction(() => !state.statePollInFlight);
    }
    await page.evaluate(() => {
      state.eventSource?.close();
      state.data.bbdown = {logged_in: true};
      if (typeof renderGatchaWorkspace === 'function') renderGatchaWorkspace();
      else renderGatchaView();
    });
    // Adding and refreshing sources lives in the separate Sources workspace.
    const sourceInput = page.locator(role === 'host' ? '#modal-follow-uid-input' : '#sources-follow-uid-input');
    const originalSourceInput = await sourceInput.elementHandle();
    await sourceInput.evaluate(input => { input.value = '123456'; });
    for (const [choice, title] of Object.entries(choices)) {
      await page.locator('#gatcha-pool-config-toggle').click();
      const select = page.locator('#gatcha-pool-scope');
      const tabs = page.locator('[data-gatcha-scope-tabs]');
      await tabs.waitFor({state: 'visible'});
      assert.equal(await select.inputValue(), saved.scope);
      const geometry = await tabs.evaluate(node => {
        const r = node.getBoundingClientRect();
        return {height: r.height, inside: [...node.children].every(tab => {
          const b = tab.getBoundingClientRect();
          return b.left >= r.left && b.right <= r.right + 1 && b.height === 48;
        })};
      });
      assert.ok(geometry.inside && Math.abs(geometry.height - 48) < 0.5, JSON.stringify(geometry));
      const sections = page.locator('[data-gatcha-personal-pool]');
      const visibleSections = page.locator('[data-gatcha-personal-pool]:visible');
      const weight = page.locator('#gatcha-pool-weight-slider');
      const uid = page.locator('input[name="gatcha-pool-uid"]');
      const folder = page.locator('input[name="gatcha-pool-favlist"]');
      if (saved.scope === 'pool') {
        await weight.focus();
        await weight.press('Home');
        await weight.press('ArrowRight');
        await uid.uncheck();
        // A phone shows one source list at a time.
        const sides = page.locator('.pool-config-sides [role="tab"]');
        if (role !== 'host') await sides.last().click();
        await folder.uncheck();
        if (role !== 'host') await sides.first().click();
      } else {
        assert.equal(await visibleSections.count(), 0);
      }
      const originalUid = await uid.elementHandle();
      await chooseScope(page, choice);
      assert.ok(await sections.count() >= 2);
      assert.equal(await visibleSections.count(), 0);
      assert.ok(await sections.evaluateAll(nodes => nodes.every(node => node.getClientRects().length === 0)));
      await chooseScope(page, 'pool');
      assert.equal(await visibleSections.count(), await sections.count() - 1, 'the switch or one list stays hidden');
      assert.equal(await sourceInput.inputValue(), '123456');
      assert.equal(await sourceInput.evaluate((node, original) => node === original, originalSourceInput), true);
      assert.equal(await uid.evaluate((node, original) => node === original, originalUid), true);
      assert.equal(await weight.inputValue(), '1');
      assert.equal(await uid.isChecked(), false);
      assert.equal(await folder.isChecked(), false);
      await chooseScope(page, choice);
      await page.locator(role === 'host' ? '#gatcha-pool-config-modal-reset' : '#gatcha-pool-config-sheet-reset').click();
      assert.equal(await select.inputValue(), 'pool');
      assert.equal(await weight.inputValue(), '1');
      assert.equal(await uid.isChecked(), false);
      assert.equal(await folder.isChecked(), false);
      assert.equal(await uid.evaluate((node, original) => node === original, originalUid), true);
      await originalUid.dispose();
      await chooseScope(page, choice);
      const save = page.locator(role === 'host' ? '#gatcha-pool-config-modal-save' : '#gatcha-pool-config-sheet-save');
      await save.click();
      await tabs.waitFor({state: 'hidden'});
      assert.equal(saved.scope, choice);
      assert.equal(saved.uid_weight, 1);
      assert.deepEqual(saved.excluded_uids, ['123']);
      assert.deepEqual(saved.excluded_favlist_folders, ['456']);
      const button = page.locator(draws ? '#gatcha-retry-button' : '#gatcha-button');
      const previous = draws;
      let releaseDraw;
      drawGate = new Promise(resolve => { releaseDraw = resolve; });
      const requested = page.waitForRequest(req => new URL(req.url()).pathname === '/api/gatcha/candidate');
      await button.evaluate(node => { node.click(); node.click(); });
      await requested;
      assert.equal(await button.getAttribute('aria-busy'), 'true');
      assert.equal(await button.isDisabled(), true);
      releaseDraw();
      await page.waitForFunction(title => !state.gatchaDrawBusy && state.gatchaCandidate?.title === title, title);
      const notice = await page.evaluate(role => {
        const output = role === 'host' ? elements.gatchaMessage : (elements.toastMessage || elements.appToast);
        return {text: output.textContent, translated: t('gatcha.' + state.gatchaCandidate.catalog_reason)};
      }, role);
      assert.equal(notice.text, notice.translated);
      assert.ok(notice.text && !notice.text.startsWith('gatcha.'));
      assert.equal(draws, previous + 1);
      assert.equal(await button.getAttribute('aria-busy'), null);
    }
    await originalSourceInput.dispose();
  });

  test(role + ' history row menu honors reduced motion at its first painted frame', {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const { page } = await open(t, chromium, role, {}, role === 'host');
    await page.locator(role === 'host' ? '#work-rail-history' : '#history-view-button').click();
    await page.evaluate(() => {
      state.eventSource?.close();
      fetchState = async () => {};
      const entries = [{
        title: 'History fixture', requester_name: 'Alice', request_count: 1,
        original_url: 'https://www.bilibili.com/video/BV0000000001', requested_at: 1700000000,
      }];
      state.data.history = entries;
      renderHistory(entries);
    });
    const row = page.locator('#history-list .history-item').first();
    for (const reducedMotion of ['no-preference', 'reduce']) {
      await page.emulateMedia({ reducedMotion });
      const sample = await row.evaluate(node => {
        const toggle = node.querySelector('.menu-toggle');
        const menu = node.querySelector('.menu-content');
        toggle.click();
        const rect = menu.getBoundingClientRect();
        const opacity = Number(getComputedStyle(menu).opacity);
        const animations = menu.getAnimations().map(a => a.effect.getTiming().duration);
        return { visible: rect.width > 0 && rect.height > 0, animations, opacity };
      });
      assert.equal(sample.visible, true);
      if (reducedMotion === 'reduce') {
        assert.deepEqual(sample.animations, []);
        assert.equal(sample.opacity, 1);
      } else {
        assert.ok(sample.animations.some(duration => duration > 0), 'ordinary opening animation runs');
      }
      await row.locator('.menu-toggle').click();
      await row.locator('.menu-content').waitFor({state: 'hidden'});
    }
  });
}

test('narrow Host Escape cancels a roster rename before closing the workspace', {
  skip: nativeLimit, timeout: 60000,
}, async t => {
  const {page} = await open(t, chromium, 'host', {}, true);
  const usersTab = page.locator('#work-rail-users');
  for (const viewport of [{width: 700, height: 600}, {width: 900, height: 700}]) {
    await page.setViewportSize(viewport);
    await usersTab.click();
    await page.locator('.session-user-mode-button[data-mode="rename"]').click();
    const anchor = page.locator('.session-user-name').filter({hasText: /^Alice$/});
    await anchor.press('Enter');
    const input = page.locator('#session-user-rename-input');
    await input.fill('Unsaved');
    await input.press('Escape');
    await page.locator('.session-user-rename-panel').waitFor({state: 'hidden'});
    assert.ok(await anchor.isVisible(), 'the roster must remain visible after cancelling a rename');
    assert.ok(await anchor.evaluate(node => node === document.activeElement));
    assert.equal(await anchor.innerText(), 'Alice');
    await page.keyboard.press('Escape');
    assert.equal(await anchor.isVisible(), false);
    assert.ok(await usersTab.evaluate(node => node === document.activeElement));
  }
});

test('Remote queue keeps retry hidden during normalization while a stalled track can retry', {
  skip: nativeLimit && !alpha, timeout: 60000,
}, async t => {
  const {page} = await open(t, chromium, 'remote');
  await page.evaluate(() => {
    state.eventSource?.close();
    fetchState = async () => {};
    const item = {display_title: 'Cache fixture', cache_status: 'downloading', cache_activity_at: 10,
      cache_progress: 98, cache_download_current_bytes: 100, cache_download_total_bytes: 100};
    const queueItem = (id, phase) => ({...item, id, item_incarnation_id: 'i-' + id,
      cache_download_tracks: [{key: 'video', phase}, {key: 'audio', phase: 'ready'}]});
    applyStateSnapshot({...state.data, state_revision: currentStateRevision() + 1,
      playlist: [queueItem('validating', 'validating'), queueItem('stalled', 'downloading')]});
  });
  const validating = page.locator('.queue-item[data-id="validating"]');
  const stalled = page.locator('.queue-item[data-id="stalled"] .queue-retry-button');
  await validating.waitFor({state: 'visible'});
  assert.equal(await stalled.isVisible(), false);
  await stalled.waitFor({state: 'visible', timeout: 15000});
  assert.equal(await validating.locator('.queue-retry-button').isVisible(), false);
});

test('native layout fixture publishes readable media after Host artifact recovery', {
  skip: nativeLimit, timeout: 60000,
}, async t => {
  // This checks HTTP/cache lifetime and independent bytes, not codec decoding.
  for (let index = 0; index < 3; index++) {
    const home = mkdtempSync(path.join(root, '.tmp/Layout fixture 中文 & '));
    removeAfterHosts(t, home);
    const video = Buffer.from('independent layout video bytes'), audio = Buffer.from('independent layout audio bytes');
    const videoPath = path.join(home, 'video.mp4'), audioPath = path.join(home, 'audio.m4a');
    writeFileSync(videoPath, video); writeFileSync(audioPath, audio);
    const host = await RunningHost.start(alpha, home,
      [home, path.join(root, 'static'), videoPath, audioPath],
      { ...isolatedEnvironment(home), BILIKARA_NATIVE_FIXTURE_COPY_PAUSE_MS: '350' }, true);
    t.after(() => host.close());
    const snapshot = await host.api('/api/state');
    assert.equal(snapshot.session_flags.startup_choice_pending, false, 'Offline publication finishes before resuming the real cache pump');
    assert.equal(snapshot.current_item.cache_status, 'ready');
    assert.equal(snapshot.playlist.length, 1);
    for (const item of [snapshot.current_item, ...snapshot.playlist]) {
      for (const [url, expected] of [[item.video_media_url, video], ...item.audio_variants.map(v => [v.audio_url, audio])]) {
        const response = await host.request(url);
        assert.equal(response.status, 200, response.body.toString());
        assert.deepEqual(response.body, expected, 'Startup must not retire the fixture before its first media read');
      }
    }
    await host.close();
  }
});

// The link field belongs to Quick Request. Only a request that came from it may
// clear it, and only while the requested link is still in it.
for (const role of ['host', 'remote']) test(`${role} keeps the Quick link field for its own requests, also with parts to choose`, {
  skip: nativeLimit, timeout: 60000,
}, async t => {
  const {page} = await open(t, chromium, role, {reducedMotion: 'reduce'});
  const parts = [1, 2].map(n => ({page: n, part: `Part ${n}`, duration: 60 * n, cid: n}));
  const bodies = [];
  let gate = null;
  await page.context().route('**/api/playlist/add', async route => {
    const body = route.request().postDataJSON();
    bodies.push(body);
    if (gate) await gate;
    if (/multi/.test(body.url) && !body.selected_audio_pages) return route.fulfill({status: 409, json: {ok: false,
      code: 'manual_binding_required', error: 'parts', binding: {title: 'Multi', preferred_page: 1, pages: parts}}});
    if (/again/.test(body.url) && !body.allow_repeat) return route.fulfill({status: 409, json: {ok: false,
      code: 'duplicate_session_request', error: 'again', duplicate_item: {display_title: 'Again'}, active_item: null, session_entry: {requester_name: 'Alice'}}});
    return route.fulfill({json: {ok: true, data: await page.evaluate(() => structuredClone(state.data))}});
  });
  const ui = role === 'host'
    ? {form: '#add-form', confirm: '#binding-modal-confirm', dialog: '#binding-modal', again: '#confirm-ok'}
    : {form: '#request-form', confirm: '#binding-sheet-confirm', dialog: '#binding-sheet', again: '#duplicate-request-dialog button[value="confirm"]'};
  if (role === 'host') await page.evaluate(() => { activateHostWorkspace('request'); activateRequestSubview('quick'); elements.requesterSelect.value = 'Alice'; });
  const field = page.locator('#url-input');
  const added = async count => { for (let i = 0; bodies.length < count; i++) { assert.ok(i < 200, `request ${count}`); await page.waitForTimeout(25); } };
  const chooseParts = async () => {
    await page.locator(ui.dialog).waitFor({state: 'visible'});
    await page.locator(`${ui.dialog} input[name="binding-audio-page"]`).first().check();
    await page.locator(ui.confirm).click();
    await page.locator(ui.dialog).waitFor({state: 'hidden'});
  };
  await field.fill('https://www.bilibili.com/video/BVmulti');
  await page.locator(`${ui.form} button[type="submit"]`).click();
  await chooseParts();
  assert.equal(await field.inputValue(), '', 'a requested link leaves the field, with parts as without');

  // A song asked for elsewhere does not touch a link that somebody typed.
  await field.fill('draft link');
  const elsewhere = url => page.evaluate(([role, url]) => { void (role === 'host'
    ? handleAddByUrl(url, 'tail', {x: 200, y: 200}, 'history') : handleAddByHistory(url, 'tail')); }, [role, url]);
  await elsewhere('https://www.bilibili.com/video/BVmulti');
  await chooseParts();
  assert.equal(await field.inputValue(), 'draft link');
  await elsewhere('https://www.bilibili.com/video/BVagain');
  await page.locator(ui.again).click();
  await page.waitForFunction(role => role === 'host' ? !state.confirmIntent : !state.submitting, role);
  assert.equal(bodies[bodies.length - 1].allow_repeat, true);
  assert.equal(await field.inputValue(), 'draft link');

  // Nor does an answer erase the next link, pasted while the first was read.
  let answer;
  gate = new Promise(resolve => { answer = resolve; });
  const count = bodies.length;
  await field.fill('https://www.bilibili.com/video/BVfirst');
  await page.locator(`${ui.form} button[type="submit"]`).click();
  await added(count + 1);
  await field.fill('https://www.bilibili.com/video/BVsecond');
  answer(); gate = null;
  await page.waitForFunction(form => !document.querySelector(`${form} button[type="submit"]`).disabled, ui.form);
  assert.equal(await field.inputValue(), 'https://www.bilibili.com/video/BVsecond');
});

test('Remote takes a second song while the first one is still being read', {skip: nativeLimit, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'remote', {reducedMotion: 'reduce'});
  const asked = [], held = [];
  await page.context().route('**/api/playlist/add', async route => {
    asked.push(route.request().postDataJSON().url);
    await new Promise(resolve => held.push(resolve));
    await route.fulfill({json: {ok: true, data: await page.evaluate(() => structuredClone(state.data))}});
  });
  const until = async (check, what) => { for (let i = 0; !check(); i++) { assert.ok(i < 200, what); await page.waitForTimeout(25); } };
  await page.evaluate(() => { window.done = []; for (const name of ['one', 'two']) void handleAddByHistory(name, 'tail').then(() => window.done.push(name));
    void addByUrl('three', 'tail', 'search').then(added => window.done.push(['three', added].join())); });
  await until(() => held.length === 1, 'first request');
  await page.waitForTimeout(150);
  assert.deepEqual(asked, ['one'], 'one song is read at a time');
  held[0](); await until(() => held.length === 2, 'second request');
  held[1](); await until(() => held.length === 3, 'third request');
  held[2](); await page.waitForFunction(() => window.done.length === 3);
  assert.deepEqual(asked, ['one', 'two', 'three'], 'none was dropped');
  assert.deepEqual(await page.evaluate(() => window.done), ['one', 'two', 'three,true']);
});

test('Remote messages stay as long as on the Host and name a lost connection', {skip: nativeLimit, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'remote');
  const shown = () => page.locator('#remote-toast-message').textContent();
  assert.deepEqual(await page.evaluate(() => {
    const original = window.setTimeout, times = [];
    window.setTimeout = (task, ms, ...rest) => { times.push(ms); return original(task, ms, ...rest); };
    try { setAppMessage('done'); setAppMessage('refused', true); } finally { window.setTimeout = original; }
    return times;
  }), [3200, 5200]);
  await page.context().route('**/api/playlist/add', route => route.abort('internetdisconnected'));
  await page.locator('#url-input').fill('https://www.bilibili.com/video/BV17x411w7KC');
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => setLanguage(language), language);
    await page.locator('#request-form button[type="submit"]').click();
    const words = await page.evaluate(() => t('remote.connectionOfflineToast'));
    await page.waitForFunction(words => document.getElementById('remote-toast-message').textContent === words, words);
    assert.doesNotMatch(await shown(), /fetch/i);
  }
  for (const message of ['Load failed', 'NetworkError when attempting to fetch resource.']) {
    await page.evaluate(message => setAppMessage(message, true), message);
    assert.equal(await shown(), await page.evaluate(() => t('remote.connectionOfflineToast')));
  }
  await page.evaluate(() => setAppMessage('signal is aborted without reason', true));
  assert.equal(await shown(), await page.evaluate(() => t('error.requestTimeout')));
  // The same refusal is said again on the next press, like on the Host.
  await page.evaluate(() => { openRemoteIdentityRename(); elements.remoteIdentityInput.value = 'x'.repeat(25); });
  for (let press = 0; press < 2; press++) {
    await page.evaluate(() => setAppMessage(''));
    await page.locator('#remote-identity-submit').click();
    assert.equal(await shown(), await page.evaluate(() => t('session.nameLength')), `press ${press + 1}`);
  }
});

test('Remote pitch and delay are off, with the reason, while a receiver plays the song unprocessed', {skip: nativeLimit, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'remote', {reducedMotion: 'reduce'});
  const posts = [];
  await page.context().route('**/api/player/key-shift', route => {
    posts.push(route.request().postDataJSON());
    return route.fulfill({status: 409, json: {ok: false, code: 'stale_item', error: '此歌曲已更换'}});
  });
  await page.evaluate(() => { closeEventStream(); connectStateStream = () => {}; fetchState = async () => false; openPlaybackSheet({animate: false}); });
  const read = output => page.evaluate(output => {
    state.data.media_output = output; state.data.player_settings.key_shift = 2;
    state.data.player_settings.av_delay = {has_local_adjustment: true, lock_button_enabled: true, effective_delay_ms: 50};
    renderRemoteKeyShiftControls('local', state.data.player_settings); renderRemoteAvSyncControls('local', state.data.player_settings);
    return ['remote-key-shift-panel', 'remote-av-sync-panel'].map(id => {
      const panel = document.getElementById(id), help = panel.querySelector('.remote-tooltip-bubble');
      const controls = [...panel.querySelectorAll('.remote-setting-controls :is(button, input)')];
      return {off: controls.every(n => n.disabled), on: controls.every(n => !n.disabled), help: help.textContent,
        described: controls.every(n => n.getAttribute('aria-describedby') === help.id), info: panel.querySelector('.remote-info-button').disabled};
    });
  }, output);
  const words = key => page.evaluate(key => t(key), key);
  for (const language of ['en', 'zh']) {
    await page.evaluate(language => setLanguage(language), language);
    for (const output of [{target: 'cast', pipeline_level: 'L0'}, {target: 'cast', pipeline_level: null}]) {
      const help = await words('mediaOutput.dspUnavailable');
      assert.deepEqual(await read(output), Array(2).fill({off: true, on: false, help, described: true, info: false}), JSON.stringify(output));
    }
    assert.equal((await read({target: 'cast', pipeline_level: 'L0', pipeline_reason: 'long_gop'}))[0].help, await words('mediaOutput.dspUnavailableSource'));
    for (const output of [{target: 'cast', pipeline_level: 'L1'}, {target: 'cast', pipeline_level: 'L2'}, {target: 'local'}]) {
      const [key, delay] = await read(output);
      assert.deepEqual([key.on, key.help, key.described, delay.on, delay.help], [true, await words('player.keyShiftHint'), false, true, await words('player.avSyncHint')], JSON.stringify(output));
    }
  }
  // A pitch belongs to the song on screen; one that arrives after it says nothing.
  await page.evaluate(async () => {
    setAppMessage(''); state.data.current_item = {id: 'song', item_incarnation_id: 'first', display_title: 'Song', cache_status: 'ready'};
    await setRemoteKeyShift(3);
  });
  assert.deepEqual(posts, [{key_shift: 3, expected_item_incarnation_id: 'first'}]);
  assert.equal(await page.locator('#app-toast').isVisible(), false);
});

test('Remote asks for a song from history by the part that was sung', {skip: nativeLimit, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'remote');
  assert.deepEqual(await page.evaluate(() => {
    renderHistory([{key: 'a', display_title: 'Song', requester_name: 'Alice', requested_at: 1, request_count: 1,
      original_url: 'https://www.bilibili.com/video/BV17x411w7KC', resolved_url: 'https://www.bilibili.com/video/BV17x411w7KC?p=2'}]);
    return [...document.querySelectorAll('#history-list button[data-action^="history-"]')].map(n => n.dataset.url);
  }), Array(2).fill('https://www.bilibili.com/video/BV17x411w7KC?p=2'));
});

for (const role of ['host', 'remote']) test(`${role} question about a queue that has changed closes with its reason`, {skip: nativeLimit, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, role, {reducedMotion: 'reduce'});
  let posts = 0;
  await page.context().route(/\/api\/playlist\/(reorder|remove|clear)$/, async route => {
    posts++;
    await route.fulfill({status: 409, json: {ok: false, code: 'queue_changed', error: '队列已更新，请刷新后重试'}});
  });
  const reason = await page.evaluate(() => t('remote.queueChanged'));
  if (role === 'remote') {
    await page.evaluate(() => openReorderConfirmSheet({itemId: 'song', targetIndex: 1, queueVersion: 'old', title: 'Song'}));
    await page.locator('#reorder-confirm-sheet-confirm').click();
    await page.locator('#reorder-confirm-sheet').waitFor({state: 'hidden'});
    assert.equal(await page.locator('#remote-toast-message').textContent(), reason);
  } else for (const intent of [{type: 'reorder-item', itemId: 'song', targetIndex: 1}, {type: 'remove-item', itemId: 'song'}, {type: 'clear-playlist'}]) {
    await page.evaluate(intent => openConfirm({...intent, queueVersion: 'old', message: 'Question', x: 300, y: 300}), intent);
    await page.locator('#confirm-ok').click();
    await page.locator('#confirm-popover').waitFor({state: 'hidden'});
    assert.equal(await page.locator('#app-toast').textContent(), reason);
  }
  assert.equal(posts, role === 'remote' ? 1 : 3);
});

test('the export offers every saved session on the Host and on the Remote', { skip: nativeLimit, timeout: 60000 }, async t => {
  const sessions = Array.from({ length: 12 }, (_, index) => ({ id: `played-20261${String(index + 101).slice(1)}-200000.json`,
    session_started_at: 1790000000 + index * 86400, song_count: 3 }));
  for (const client of ['host', 'remote']) {
    const { page } = await open(t, chromium, client);
    await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); });
    await page.route('**/api/played-sessions', route => route.fulfill({ json: { ok: true, data: sessions } }));
    await page.evaluate(remote => remote ? openHistoryExportDialog() : fetchPlayedSessions(), client === 'remote');
    const source = page.locator(client === 'remote' ? '#history-export-source' : '#confirm-source');
    await page.waitForFunction(select => select.querySelectorAll('optgroup option').length > 0, await source.elementHandle());
    const shown = await source.evaluate(select => ({ ids: [...select.options].map(option => option.value).filter(value => value.startsWith('played-')),
      notes: [...select.options].filter(option => option.disabled).length }));
    assert.deepEqual(shown.ids.sort(), sessions.map(session => session.id).sort(), client);
    assert.equal(shown.notes, 0, 'nothing says that the list is shortened');
  }
});

for (const engine of [chromium, webkit]) test(`${engine.name()} settings show every license from the Host itself`, { skip: nativeLimit, timeout: 60000 }, async t => {
  const { page } = await open(t, engine, 'host');
  await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); activateHostWorkspace('settings'); });
  const button = page.locator('#licenses-button'), dialog = page.locator('#licenses-dialog');
  await button.focus();
  await page.keyboard.press('Enter');
  await dialog.waitFor({ state: 'visible' });
  assert.match(await dialog.locator('.licenses-body').innerText(), /FFmpeg.*LGPL 2\.1.*bilikara-third-party-sources\.zip/su);
  const part = name => dialog.locator(`[data-license="${name}"]`);
  // A text that did not come says so, and opening it again asks once more.
  let refuse = true;
  await page.route('**/licenses/ffmpeg.txt', route => refuse ? route.abort() : route.continue());
  const failed = await page.evaluate(() => t('licenses.failed'));
  await part('ffmpeg').locator('summary').click();
  await part('ffmpeg').getByText(failed).waitFor();
  refuse = false;
  await part('ffmpeg').locator('summary').click();
  await part('ffmpeg').locator('summary').click();
  for (const [name, words] of Object.entries({
    ffmpeg: ['GNU LESSER GENERAL PUBLIC LICENSE', 'END OF TERMS AND CONDITIONS'],
    bilikara: ['Copyright 2026 bilikara contributors', 'Apache License', 'MIT License'],
    notices: ['Signalsmith', 'LGPL-2.1-or-later'],
    components: ['Geraint Luff', 'SIL OPEN FONT LICENSE', 'Mozilla Public License'],
  })) {
    if (name !== 'ffmpeg') await part(name).locator('summary').click();
    await page.waitForFunction(name => document.querySelector(`[data-license="${name}"] pre`).dataset.state === 'ready', name);
    const text = await part(name).locator('pre').textContent();
    for (const word of words) assert.ok(text.includes(word), `${name}: ${word}`);
  }
  // Only the texts scroll; the title and its close button stand still.
  const seen = await dialog.evaluate(node => { const body = node.querySelector('.licenses-body'); body.scrollTop = body.scrollHeight;
    const box = node.getBoundingClientRect(), close = node.querySelector('#licenses-close').getBoundingClientRect();
    return { scrolls: body.scrollTop > 0, wide: body.scrollWidth - body.clientWidth, close: close.top >= box.top && close.bottom < box.bottom }; });
  assert.deepEqual(seen, { scrolls: true, wide: 0, close: true });
  await page.keyboard.press('Escape');
  await dialog.waitFor({ state: 'hidden' });
  assert.equal(await button.evaluate(node => node === document.activeElement), true, 'the focus goes back to the button');
});

test('Host and Remote both say when the earlier sessions cannot be offered for export', { skip: nativeLimit, timeout: 60000 }, async t => {
  for (const client of ['host', 'remote']) {
    const { page } = await open(t, chromium, client);
    await page.route('**/api/played-sessions', route => route.fulfill({ status: 503, json: { ok: false, error: 'busy' } }));
    await page.evaluate(remote => { if (remote) openHistoryExportDialog(); else { activateHostWorkspace('history'); elements.historyExportButton.click(); } }, client === 'remote');
    const words = await page.evaluate(() => t('history.sessionsLoadFailed'));
    await page.locator(client === 'remote' ? '#history-export-status' : '#app-toast').getByText(words).waitFor();
  }
});

for (const [name, engine] of [['Chromium', chromium], ['WebKit', webkit]]) {
  test(`${name} public Remote refuses export before requests and renders localized transfer/list toasts`, {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const {page,home} = await open(t,engine,'remote');
    await page.evaluate(() => {
      fetchState = async () => {}; state.eventSource?.close();
      window.BilikaraRemoteTransport = {mode:'internet'};
      state.listView = 'history'; render();
    });
    let requests = 0;
    page.on('request', request => { if (/\/api\/(played-sessions|playlist\/export)/u.test(request.url())) requests++; });
    await page.locator('#history-export-button').click();
    const toast = page.locator('#app-toast');
    await toast.waitFor({state:'visible'});
    assert.match(await toast.innerText(),/公网 Remote.*不支持导出/u);
    assert.equal(await page.locator('#history-export-dialog').isVisible(),false);
    assert.equal(requests,0);
    const counts=await page.evaluate(()=>{
      const shown=state.data.playlist.length;
      state.data.public_list_limits={playlist:{total:10000,shown},history:{total:1200,shown:state.data.history.length}};
      state.listView='queue';render();
      return {shown,history:state.data.history.length};
    });
    assert.match(await page.locator('#list-count').innerText(),new RegExp(`${counts.shown}/10000`));
    await page.locator('#history-view-button').click();
    assert.match(await page.locator('#list-count').innerText(),new RegExp(`${counts.history}/1200`));
    await page.evaluate(()=>{delete state.data.public_list_limits;render();});
    assert.doesNotMatch(await page.locator('#list-count').innerText(),/1200/u);
    for (const viewport of [{width:440,height:956},{width:1100,height:800}]) {
      await page.setViewportSize(viewport);
      for (const language of ['zh','en','ja']) {
        for (const key of ['internetRemote.messageTooLarge','internetRemote.resultTooLarge',
          'internetRemote.listsLimited','internetRemote.pageLimited','internetRemote.sourceListIncomplete','internetRemote.sourceResultIncomplete']) {
          await page.evaluate(({language,key}) => {
            setLanguage(language);
            // Transport formatting is executed separately against all three
            // dictionaries; this checks its shared event's actual rendered owner.
            window.dispatchEvent(new CustomEvent('remote-operation-message',{detail:{isError:!['internetRemote.listsLimited','internetRemote.pageLimited'].includes(key),
              message:t(key,{limit:512,shown:58,total:80,lists:`${t('internetRemote.queueList')} 540/10000`})}}));
          },{language,key});
          assert.equal(await toast.innerText(),await page.evaluate(key => t(key,{limit:512,shown:58,total:80,lists:`${t('internetRemote.queueList')} 540/10000`}),key));
          assert.equal(await toast.evaluate(node=>node.classList.contains('is-error')),!['internetRemote.listsLimited','internetRemote.pageLimited'].includes(key));
          const box = await toast.boundingBox();
          assert.ok(box.x>=0 && box.x+box.width<=viewport.width && box.y>=0 && box.y+box.height<=viewport.height,JSON.stringify(box));
        }
      }
      await page.evaluate(() => setLanguage('zh'));
      await page.evaluate(() => window.dispatchEvent(new CustomEvent('remote-operation-message',{detail:{isError:false,
        message:t('internetRemote.listsLimited',{lists:`${t('internetRemote.queueList')} 540/10000`})}})));
      await page.screenshot({path:path.join(home,`${name}-${viewport.width}-public-size.png`)});
    }
    assert.equal(await page.title(),'bilikara remote');
    assert.equal(new URL(page.url()).pathname,'/remote');
    assert.equal(requests,0);
    // Returning to the local profile keeps the existing export dialog/input.
    const sessions = page.waitForRequest(request => new URL(request.url()).pathname === '/api/played-sessions');
    await page.evaluate(() => { window.BilikaraRemoteTransport={mode:'local'};openHistoryExportDialog(); });
    await sessions;
    await page.locator('#history-export-dialog').waitFor({state:'visible'});
    await page.waitForFunction(() => !!document.querySelector('#history-export-source'));
    assert.equal(requests,1);
  });

  test(`${name} fullscreen says that the song is paused for as long as it is`, { skip: nativeLimit, timeout: 60000 }, async t => {
    const { page } = await open(t, engine);
    const card = page.locator('#presentation-feedback [data-feedback-category="playback"].is-visible');
    await page.evaluate(() => {
      fetchState = async () => {}; state.eventSource?.close(); setLanguage('zh');
      const item = { id: 'song', item_incarnation_id: 'song', display_title: 'Song', cache_status: 'ready' };
      state.data.current_item = item; shouldHoldCurrentItemForTransition = () => false; networkOutputOwnsPlayback = () => false;
      window.pausedSession = { readyCommitted: true, phase: 'paused', logicalPlayIntent: false };
      Object.defineProperty(state, 'hostPlaybackSession', { configurable: true, get: () => window.pausedSession, set() {} });
      renderPlayer = () => {};
      renderPresentationFeedback();
    });
    // Paused before the picture filled the screen, and nobody presses anything there.
    await page.evaluate(() => { elements.playerPanel.classList.add('is-tauri-fullscreen'); handleFullscreenChange(); });
    await card.waitFor(); assert.equal(await card.locator('.presentation-feedback-label').textContent(), '已暂停');
    await page.waitForTimeout(2600); assert.equal(await card.isVisible(), true, 'longer than any other card');
    // A seek has its place for its time, and then the pause is back.
    await page.evaluate(() => showPresentationOperationFeedback({ kind: 'seek', value: '1:00' }));
    await page.waitForFunction(() => document.querySelector('#presentation-feedback .presentation-feedback-value')?.textContent === '1:00');
    await page.waitForFunction(text => document.querySelector('#presentation-feedback .is-visible .presentation-feedback-label')?.textContent === text, '已暂停', { timeout: 5000 });
    // Resumed, it leaves with the card of the play.
    await page.evaluate(() => { Object.assign(pausedSession, { phase: 'playing', logicalPlayIntent: true, presentationFeedbackPlayPending: true }); renderPresentationFeedback(); });
    assert.equal(await card.isVisible(), true, 'until the song is heard');
    await page.evaluate(() => { pausedSession.presentationFeedbackPlayPending = false; showPresentationOperationFeedback({ kind: 'play', value: '' }); });
    await page.waitForFunction(() => !document.querySelector('#presentation-feedback .is-visible'), null, { timeout: 5000 });
  });

  test(`${name} fullscreen feedback follows acknowledged operations without controls, focus theft or replay`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page, home } = await open(t, engine);
    const screenshots = process.env.BILIKARA_TEST_HOST_EXPERIENCE_EVIDENCE || home;
    mkdirSync(screenshots, { recursive: true });
    await page.evaluate(async () => {
      fetchState = async () => {}; state.eventSource?.close(); setLanguage('zh');
      await setLocalPlayerVolumeAndMuted(.9, false);
    });
    const popup = page.locator('#presentation-feedback');
    assert.equal(await popup.isVisible(), false, 'Ordinary Host operations do not overlay the console');
    await page.evaluate(() => {
      // This exercises native-fullscreen CSS composition, not an OS window transition.
      elements.playerPanel.classList.add('is-tauri-fullscreen');
      document.body.classList.add('is-tauri-fullscreen-active'); handleFullscreenChange();
      const focus = document.createElement('button'); focus.id = 'feedback-focus-probe'; focus.textContent = 'Focus';
      focus.style.cssText = 'position:absolute;left:20px;bottom:20px;z-index:30';
      elements.playerPanel.append(focus); focus.focus();
      // An independent sibling detects accidental root replacement by the popup.
      // The idle player legitimately replaces its own empty frame on render.
      window.feedbackMedia = document.createElement('video'); elements.playerPanel.append(window.feedbackMedia);
      render();
    });
    assert.equal(await popup.isVisible(), false, 'Entering fullscreen does not replay an ordinary-window change');
    await page.evaluate(() => setLocalPlayerVolumeAndMuted(.8, false));
    await page.waitForFunction(() => document.querySelector('#presentation-feedback.is-visible .presentation-feedback-value')?.textContent === '80%');
    // WebKit can return no getAnimations() entries before its first style
    // flush. Wait for the actual endpoint rather than measuring the 3px entry
    // transform and mistaking it for the steady right inset.
    await page.waitForFunction(() => {
      const card = document.querySelector('#presentation-feedback .presentation-feedback-card.is-visible');
      if (!card) return false;
      const style = getComputedStyle(card);
      return style.opacity === '1' && new DOMMatrixReadOnly(style.transform).m41 === 0;
    }, null, { timeout: 1500 });
    const bounds = await popup.locator(".presentation-feedback-card").evaluate(node => {
      const s = getComputedStyle(node), r = node.getBoundingClientRect(), parent = node.parentElement.parentElement.getBoundingClientRect();
      const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
      return { focused: document.activeElement.id, controls: node.querySelectorAll('button,input,a,select').length,
        pointer: s.pointerEvents, blur: s.backdropFilter || s.webkitBackdropFilter, radius: s.borderRadius, shadow: s.boxShadow,
        duration: s.transitionDuration, width: r.width, height: r.height, right: parent.right - r.right,
        center: (r.top + r.bottom) / 2 - (parent.top + parent.bottom) / 2,
        within: r.left >= parent.left && r.right <= parent.right && r.top >= parent.top && r.bottom <= parent.bottom,
        intercepts: hit === node || node.contains(hit), owned: node.parentElement.parentElement === elements.playerPanel,
        media: window.feedbackMedia.isConnected };
    });
    await page.screenshot({ path: path.join(screenshots, `${name}-fullscreen-feedback.png`) });
    assert.equal(bounds.focused, 'feedback-focus-probe'); assert.equal(bounds.controls, 0);
    assert.equal(bounds.pointer, 'none'); assert.equal(bounds.radius, '18px'); assert.match(bounds.blur, /blur\(/);
    assert.equal(bounds.shadow, 'none', 'Passive cards must not cast a shadow onto their neighboring card');
    assert.ok(bounds.duration.split(',').every(duration => duration.trim() === '0.12s'));
    assert.equal(bounds.width, 112); assert.equal(bounds.height, 112);
    assert.ok(Math.abs(bounds.right - 16) <= 1 && Math.abs(bounds.center + 60) <= 1 && bounds.within, JSON.stringify(bounds));
    assert.equal(bounds.intercepts, false); assert.equal(bounds.owned, true); assert.equal(bounds.media, true);
    await page.evaluate(() => dispatchAvDelayAction({ type: 'adjust', delta_ms: 150 }));
    await page.waitForFunction(() => {
      const cards = [...document.querySelectorAll('#presentation-feedback .presentation-feedback-card.is-visible')];
      return cards.length === 2 && cards.every(card => getComputedStyle(card).opacity === '1')
        && cards.find(card => card.dataset.feedbackCategory === 'delay')?.querySelector('.presentation-feedback-value').textContent === '+150ms';
    });
    const stack = await popup.locator('.presentation-feedback-card.is-visible').evaluateAll(nodes => nodes.map(node => {
      const box = node.getBoundingClientRect();
      return { category: node.dataset.feedbackCategory, top: box.top, bottom: box.bottom, shadow: getComputedStyle(node).boxShadow };
    }).sort((a, b) => a.top - b.top));
    assert.deepEqual(stack.map(card => card.category), ['volume', 'delay']);
    assert.ok(stack[1].top - stack[0].bottom >= 7, JSON.stringify(stack));
    assert.ok(stack.every(card => card.shadow === 'none'), JSON.stringify(stack));
    await page.screenshot({ path: path.join(screenshots, `${name}-fullscreen-feedback-two.png`) });
    if (process.env.BILIKARA_TEST_HOST_EXPERIENCE_EVIDENCE) {
      const clip = await popup.locator('.presentation-feedback-card.is-visible').evaluateAll(nodes => {
        const boxes = nodes.map(node => node.getBoundingClientRect());
        const x = Math.min(...boxes.map(box => box.left)) - 8, y = Math.min(...boxes.map(box => box.top)) - 8;
        return { x, y, width: Math.max(...boxes.map(box => box.right)) - x + 8,
          height: Math.max(...boxes.map(box => box.bottom)) - y + 8 };
      });
      await page.screenshot({ path: path.join(screenshots, `${name}-feedback-detail.png`), clip });
    }
    await page.evaluate(() => setLocalPlayerVolumeAndMuted(.85, false));
    // Reopening an expired category becomes visible on the next animation frame.
    await page.waitForFunction(() => document.querySelector('#presentation-feedback [data-feedback-category="volume"].is-visible .presentation-feedback-value')?.textContent === '85%', null, { timeout: 1500 });
    assert.deepEqual(await popup.locator('.presentation-feedback-card.is-visible').evaluateAll(nodes => nodes.map(node => ({
      category: node.dataset.feedbackCategory, top: node.getBoundingClientRect().top,
    })).sort((a, b) => a.top - b.top).map(card => card.category)), ['volume', 'delay'],
    'Repeated volume changes update in place instead of swapping the cards');
    const key = await page.evaluate(() => state.presentationActionFeedback.key);
    await page.evaluate(() => dispatchAvDelayAction({ type: 'unsupported-action' }));
    assert.equal(await page.evaluate(() => state.presentationActionFeedback.key), key, 'Failed requests cannot announce success');
    await page.evaluate(async () => {
      await apiPostStateSnapshot('/api/session-users/add', { name: '用户 gypqj' }); render();
    });
    assert.equal(await popup.locator('[data-feedback-category^=user]').count(), 0);
    assert.equal(await page.evaluate(() => state.presentationActionFeedback.key), key, 'User additions stay out of playback feedback');
    await page.evaluate(async () => {
      const user = state.data.session_user_entries.find(entry => entry.name === '用户 gypqj');
      await apiPostStateSnapshot('/api/session-users/edit', { expected_version: state.data.session_users_version,
        edit: { action: 'rename', user_id: user.id, name: '改名用户' } }); render();
    });
    assert.equal(await popup.locator('[data-feedback-category^=user]').count(), 0);
    const renamed = await page.evaluate(() => state.presentationActionFeedback.key);
    await page.evaluate(async () => {
      const user = state.data.session_user_entries.find(entry => entry.name === '改名用户');
      await apiPostStateSnapshot('/api/session-users/edit', { expected_version: state.data.session_users_version,
        edit: { action: 'reorder', user_ids: [user.id], before_user_id: state.data.session_user_entries[0].id } }); render();
    });
    assert.equal(await page.evaluate(() => state.presentationActionFeedback.key), renamed, 'Sorting is not an add/remove operation');
    await page.evaluate(async () => {
      const user = state.data.session_user_entries.find(entry => entry.name === '改名用户');
      await apiPostStateSnapshot('/api/session-users/edit', { expected_version: state.data.session_users_version,
        edit: { action: 'remove', user_ids: [user.id] } }); render();
    });
    assert.equal(await popup.locator('[data-feedback-category^=user]').count(), 0);
    assert.equal(await page.evaluate(() => state.presentationActionFeedback.key), renamed, 'User edits remain Host toast operations');
    await page.waitForFunction(() => document.querySelector('#presentation-feedback').classList.contains('hidden'), null, { timeout: 4000 });
    const localizedLabels = { zh: '音画延迟锁定', en: 'A/V delay lock', ja: '補正ロック' };
    const compactGeometry = [];
    await useShippedFont(page);
    for (const [language, label] of Object.entries(localizedLabels)) {
      for (const [index, theme] of ['light', 'dark', 'blue'].entries()) {
        await page.evaluate(async ({language, index, theme}) => {
          setLanguage(language); applyTheme(theme); await setLocalPlayerVolumeAndMuted(.6 + index * .05, false);
          await dispatchAvDelayAction({ type: 'toggle_lock' });
        }, {language, index, theme});
        await page.waitForFunction(() => {
          const cards = [...document.querySelectorAll('#presentation-feedback .presentation-feedback-card.is-visible')];
          return cards.length === 2 && cards.every(card => getComputedStyle(card).opacity === '1'
            && new DOMMatrixReadOnly(getComputedStyle(card).transform).m41 === 0);
        });
        const measured = await popup.locator('.presentation-feedback-card.is-visible').evaluateAll(nodes => nodes.map(node => {
          const box = node.getBoundingClientRect(), label = node.querySelector('.presentation-feedback-label');
          const content = [...node.children].filter(child => !child.hidden).map(child => {
            const r = child.getBoundingClientRect(), range = document.createRange(); range.selectNodeContents(child);
            const text = range.getBoundingClientRect();
            return { top: r.top, bottom: r.bottom,
              inside: r.left >= box.left + 6 && r.right <= box.right - 6 && r.top >= box.top + 6 && r.bottom <= box.bottom - 6,
              textInside: !child.textContent || (text.left >= box.left + 6 && text.right <= box.right - 6
                && text.top >= box.top + 6 && text.bottom <= box.bottom - 6) };
          });
          const icon = node.querySelector('svg').getBoundingClientRect();
          const colors = ['--ink', '--accent-text'].map(variable => {
            const probe = document.createElement('span'); probe.style.color = `var(${variable})`;
            node.append(probe); const color = getComputedStyle(probe).color; probe.remove(); return color;
          });
          return { category: node.dataset.feedbackCategory, width: box.width, height: box.height,
            label: label.textContent, labelFont: getComputedStyle(label).fontSize,
            labelLines: Math.round(label.getBoundingClientRect().height / Number.parseFloat(getComputedStyle(label).lineHeight)), icon: [icon.width, icon.height],
            balancedEdges: Math.abs((content[0].top - box.top) - (box.bottom - content.at(-1).bottom)) <= 0.1,
            iconColor: getComputedStyle(node.querySelector('.presentation-feedback-icon')).color,
            labelColor: getComputedStyle(label).color,
            valueColor: getComputedStyle(node.querySelector('.presentation-feedback-value')).color, colors,
            background: getComputedStyle(node).backgroundColor,
            fits: content.every(child => child.inside && child.textInside)
              && content.every((child, i) => i === 0 || child.top >= content[i - 1].bottom) };
        }));
        const background = await page.evaluate(() => {
          const reference = document.createElement('div'); reference.style.backgroundColor = 'var(--modal-card-bg)';
          document.body.append(reference); const color = getComputedStyle(reference).backgroundColor; reference.remove(); return color;
        });
        assert.equal(measured.find(card => card.category === 'delay-lock')?.label, label);
        assert.ok(measured.every(card => card.labelLines === 1), `Short labels keep one line: ${JSON.stringify(measured)}`);
        for (const card of measured) {
          assert.equal(card.width, 112); assert.equal(card.height, 112);
          assert.equal(card.labelFont, '14px'); assert.deepEqual(card.icon, [32, 32]);
          assert.equal(card.balancedEdges, true, 'visible content has equal top and bottom insets');
          assert.equal(card.iconColor, card.colors[0]); assert.equal(card.labelColor, card.colors[0]);
          assert.equal(card.valueColor, card.colors[1], 'only the information value receives the theme accent');
          assert.equal(card.background, background);
          assert.ok(card.fits, `${language}/${theme} fits without clipping: ${JSON.stringify(card)}`);
        }
        compactGeometry.push({ language, theme, cards: measured });
        await page.screenshot({ path: path.join(screenshots, `${name}-fullscreen-feedback-${language}-${theme}.png`) });
      }
    }
    if (process.env.BILIKARA_TEST_HOST_EXPERIENCE_EVIDENCE) {
      writeFileSync(path.join(screenshots, `${name}-feedback-geometry.json`), JSON.stringify({ bounds, stack, compactGeometry }, null, 2));
    }
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const motions = await popup.locator('.presentation-feedback-card.is-visible').evaluateAll(nodes =>
      nodes.map(node => getComputedStyle(node).transitionDuration));
    assert.equal(motions.length, 2, 'Reduced-motion checks run against both visible cards');
    assert.ok(motions.every(durations => durations.split(',').every(duration => duration.trim() === '0s')));
    await page.evaluate(() => {
      elements.playerPanel.classList.remove('is-tauri-fullscreen'); document.body.classList.remove('is-tauri-fullscreen-active');
      handleFullscreenChange(); elements.playerPanel.classList.add('is-tauri-fullscreen');
      document.body.classList.add('is-tauri-fullscreen-active'); render();
    });
    await page.waitForFunction(() => document.querySelector('#presentation-feedback').classList.contains('hidden'), null, { timeout: 2000 });
    assert.equal(await page.evaluate(() => window.feedbackMedia.isConnected), true);
    assert.equal(await page.locator('#feedback-focus-probe').evaluate(node => node === document.activeElement), true);
  });

  test(`${name} desktop minimum-height layout keeps the rail and settings reachable at 700 × 600`, {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const { page } = await open(t, engine, 'host', {}, true);
    await page.setViewportSize({ width: 700, height: 600 });
    await page.evaluate(() => {
      document.body.dataset.tauriPlatform = 'windows';
      elements.windowControls?.classList.remove('hidden');
    });
    const settings = page.locator('[data-host-workspace="settings"]');
    const bounds = await settings.boundingBox();
    assert.ok(bounds && bounds.x >= 0 && bounds.y >= 0 && bounds.x + bounds.width <= 700 && bounds.y + bounds.height <= 600,
      JSON.stringify(bounds));
    await settings.click();
    await page.locator('#host-workspace-settings').waitFor({ state: 'visible' });
    assert.equal(await settings.evaluate(node => node.getAttribute('aria-selected')), 'true');
    assert.equal(await page.locator('[data-android-orientation-mode]').count(), 0,
      'Desktop settings must not contain a manual screen-direction selector');
    assert.equal(await page.evaluate(() => Boolean(window.BilikaraHostLayout)), false,
      'A real desktop entry must not initialize Android phone navigation');
    assert.equal(await page.locator('.player-panel').isVisible(), true);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  });

  for (const role of ['host', 'remote']) test(`${name} ${role} long titles loop left while small overflow returns without duplicating accessible text`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page } = await open(t, engine, role);
    if (role === 'host') await page.setViewportSize({ width: 700, height: 1080 });
    await page.evaluate(role => {
      fetchState = async () => {}; state.eventSource?.close();
      if (role === 'remote') {
        state.data.current_item = { id: 'marquee-song', play_id: 'marquee-song', bvid: 'BV1xx411c7mD',
          display_title: '初始歌曲', requester_name: 'Alice', cache_status: 'pending', duration_seconds: 120 };
        render();
      }
      const container = role === 'host' ? elements.currentTitle : elements.playbackDockTitle;
      const track = role === 'host' ? elements.currentTitleText : elements.playbackDockTitleText;
      container.style.width = '220px'; container.style.maxWidth = '220px';
      const measure = role === 'host' ? measurePersistentStage : syncPlaybackDockMarquees;
      BilikaraTextMarquee.reset(container, track);
      track.textContent = '小'; measure();
      for (let length = 2; length < 100; length++) {
        track.textContent = '小'.repeat(length); measure();
        if (track.scrollWidth > container.clientWidth * 1.2) break;
      }
    }, role);
    const selector = role === 'host' ? '#current-title' : '#playback-dock-title';
    const small = await page.locator(selector).evaluate(node => {
      const track = node.firstElementChild, s = getComputedStyle(track);
      return { available: node.clientWidth, natural: track.scrollWidth,
        animation: s.animationName, loop: node.classList.contains('is-text-marquee-loop'), copies: node.querySelectorAll('.text-marquee-copy').length };
    });
    assert.ok(small.natural > small.available && small.natural < small.available * 2, JSON.stringify(small));
    assert.equal(small.loop, false); assert.equal(small.copies, 0);
    assert.equal(small.animation, role === 'host' ? 'host-current-title-marquee' : 'playback-dock-marquee');
    const long = '长标题 gypqj '.repeat(60);
    await page.evaluate(({role, long}) => {
      const track = role === 'host' ? elements.currentTitleText : elements.playbackDockTitleText;
      track.textContent = long;
      (role === 'host' ? measurePersistentStage : syncPlaybackDockMarquees)();
    }, {role, long});
    const evidence = await page.locator(selector).evaluate(async node => {
      const track = node.firstElementChild, copy = node.querySelector('.text-marquee-copy');
      const animation = track.getAnimations().find(a => a.animationName === 'text-marquee-loop');
      if (!animation) return { animation: getComputedStyle(track).animationName };
      animation.pause();
      const duration = animation.effect.getTiming().duration;
      const x = [];
      for (const fraction of [0, .25, .5, .75, .999]) {
        animation.currentTime = duration * fraction;
        x.push(new DOMMatrixReadOnly(getComputedStyle(track).transform).m41);
      }
      animation.currentTime = duration;
      const end = new DOMMatrixReadOnly(getComputedStyle(track).transform).m41;
      const before = track.getAnimations()[0];
      (node.id === 'current-title' ? measurePersistentStage : syncPlaybackDockMarquees)();
      return { animation: getComputedStyle(track).animationName, x, end, text: track.textContent,
        copy: copy?.textContent, hidden: copy?.getAttribute('aria-hidden'), copies: node.querySelectorAll('.text-marquee-copy').length,
        sameAnimation: track.getAnimations()[0] === before };
    });
    assert.equal(evidence.animation, 'text-marquee-loop');
    assert.equal(evidence.text, long); assert.equal(evidence.copy, long);
    assert.equal(evidence.hidden, 'true'); assert.equal(evidence.copies, 1);
    assert.ok(evidence.x.every((x, index) => !index || x < evidence.x[index - 1]), JSON.stringify(evidence.x));
    assert.ok(Math.abs(evidence.end) <= 1, 'The identical next copy joins the next cycle at the original origin');
    assert.equal(evidence.sameAnimation, true, 'Unchanged measurements do not restart the loop');
    const accessible = await page.locator(selector).ariaSnapshot();
    assert.equal(accessible.split(long.trim()).length - 1, 1, 'Screen readers receive only the canonical title');
    if (role === 'remote') {
      await page.evaluate(long => { state.data.current_item.display_title = long; render(); openPlaybackSheet(); }, long);
      const field = page.locator('[data-playback-metadata-field="title"]');
      await page.waitForFunction(() => document.querySelector('[data-playback-metadata-field="title"]').classList.contains('is-text-marquee-loop'));
      assert.equal(await field.evaluate(node => getComputedStyle(node.firstElementChild).animationName), 'text-marquee-loop');
      assert.equal(await field.evaluate(node => node.querySelectorAll('.text-marquee-copy').length), 1);
      await page.evaluate(() => closePlaybackSheet());
    }
    await page.emulateMedia({ reducedMotion: 'reduce' });
    assert.equal(await page.locator(selector).evaluate(node => getComputedStyle(node.firstElementChild).animationName), 'none');
    await page.evaluate(role => {
      (role === 'host' ? elements.currentTitleText : elements.playbackDockTitleText).textContent = '短标题';
      (role === 'host' ? measurePersistentStage : syncPlaybackDockMarquees)();
    }, role);
    assert.equal(await page.locator(selector).evaluate(node => node.querySelectorAll('.text-marquee-copy').length), 0);
  });

  test(`${name} shared request titles loop only their overflowing remainder and pause outside the viewport`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page } = await open(t, engine);
    const title = '共享卡片长标题 gypqj '.repeat(50);
    await page.evaluate(title => {
      const node = document.createElement('div');
      node.id = 'marquee-card-fixture'; node.className = 'follow-up-name';
      node.style.cssText = 'position:fixed;left:20px;top:20px;width:200px';
      node.textContent = title; document.body.append(node);
    }, title);
    const card = page.locator('#marquee-card-fixture');
    await page.waitForFunction(() => document.querySelector('#marquee-card-fixture .text-marquee-copy')
      && document.querySelector('#marquee-card-fixture').classList.contains('is-card-title-visible'));
    const result = await card.evaluate(node => {
      const [first, remainder] = node.children, track = remainder.firstElementChild;
      return { text: first.textContent + track.textContent, copies: remainder.querySelectorAll('.text-marquee-copy').length,
        loop: getComputedStyle(track).animationName, state: getComputedStyle(track).animationPlayState };
    });
    assert.deepEqual(result, { text: title, copies: 1, loop: 'text-marquee-loop', state: 'running' });
    const remainderText = await card.locator('.request-card-title-track').first().textContent();
    assert.equal((await card.ariaSnapshot()).split(remainderText.trim()).length - 1, 1, 'Only one second-line text is announced');
    await card.evaluate(node => { node.style.top = '-5000px'; });
    await page.waitForFunction(() => getComputedStyle(document.querySelector('#marquee-card-fixture .request-card-title-track')).animationPlayState === 'paused');
    await card.evaluate(node => { node.style.top = '20px'; node.textContent = '短标题'; });
    await page.waitForFunction(() => document.querySelector('#marquee-card-fixture .request-card-title-track')?.textContent === '');
    assert.equal(await card.textContent(), '短标题');
    assert.equal(await card.locator('.text-marquee-copy').count(), 0);
  });

  test(`${name} Host trash help stays accessible when disabled and uses shared animated top-layer help`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page } = await open(t, engine);
    await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); setLanguage('zh'); activateHostWorkspace('users', { inputOrigin: 'programmatic' }); });
    const slot = page.locator('.session-user-trash-slot'), bubble = page.locator('#session-user-trash-help');
    assert.equal(await page.locator('#session-user-trash').isDisabled(), true);
    await slot.focus();
    await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
    const help = await bubble.evaluate(node => {
      const s = getComputedStyle(node), r = node.getBoundingClientRect();
      return { text: node.textContent, topLayer: node.matches(':popover-open'), opacity: s.opacity,
        font: s.fontSize, radius: s.borderRadius, within: r.left >= 8 && r.right <= innerWidth - 8,
        painted: node.contains(document.elementFromPoint(r.left + 10, r.top + 10)) };
    });
    assert.match(help.text, /多选键.*点击此处删除/); assert.match(help.text, /拖到此处/); assert.ok(help.topLayer && help.within && help.painted);
    assert.equal(help.opacity, '1'); assert.equal(help.font, '14px'); assert.equal(help.radius, '12px');
    await page.keyboard.press('Escape');
    await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
    assert.equal(await bubble.evaluate(node => node.matches(':popover-open')), false);
    assert.equal(await page.evaluate(() => state.sessionUserEditor.drag), null);
  });

  test(`${name} Host workspace exit preserves panel and child geometry through rapid tab switches`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page } = await open(t, engine);
    await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); });
    for (const width of [1920, 700]) {
      await page.setViewportSize({ width, height: 1080 });
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      for (const from of ['users', 'settings', 'request', 'queue', 'history', 'random']) {
        await page.evaluate(from => activateHostWorkspace(from, { inputOrigin: 'programmatic' }), from);
        await page.waitForFunction(from => {
          const panel = [...elements.hostWorkspacePanels].find(node => node.dataset.hostWorkspacePanel === from);
          return panel.getBoundingClientRect().width > 0 && !state.hostWorkspaceTransition;
        }, from);
        const evidence = await page.evaluate(from => {
          const panel = [...elements.hostWorkspacePanels].find(node => node.dataset.hostWorkspacePanel === from);
          const geometry = () => [panel, ...panel.children].map(node => {
            const r = node.getBoundingClientRect();
            return { width: r.width, height: r.height, display: getComputedStyle(node).display };
          });
          const before = geometry();
          activateHostWorkspace(from === 'users' ? 'queue' : 'users', { inputOrigin: 'pointer' });
          return { before, after: geometry() };
        }, from);
        for (const [i, before] of evidence.before.entries()) {
          const after = evidence.after[i];
          assert.equal(after.display, before.display, `${width}px ${from} child ${i} display`);
          assert.ok(Math.abs(after.width - before.width) <= 1 && Math.abs(after.height - before.height) <= 1,
            `${width}px ${from} child ${i}: ${JSON.stringify({before, after})}`);
        }
        await page.evaluate(from => activateHostWorkspace(from, { inputOrigin: 'pointer' }), from);
        await page.waitForFunction(() => !state.hostWorkspaceTransition);
        assert.equal(await page.evaluate(() => document.querySelectorAll('.is-tool-transition-out').length), 0);
      }
    }
  });

  test(`${name} Host user selection and drag previews retain shape and visible first insertion marks`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page, host } = await open(t, engine);
    await host.api('/api/session-users/add', { name: '第二位 用户' });
    await page.waitForFunction(() => state.sessionUserEditor.entries.length === 2);
    await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); activateHostWorkspace('users'); });
    for (const mode of ['', 'select']) {
      const result = await page.evaluate(mode => {
        const editor = state.sessionUserEditor; editor.setMode(mode);
        const [first, second] = editor.list.querySelectorAll('.session-user-badge');
        if (mode) { editor.selected.add(first.dataset.userId); editor.sync(); }
        const inset = first.getBoundingClientRect().left - editor.list.getBoundingClientRect().left;
        if (mode) { editor.selected.clear(); editor.sync(); }
        let image;
        const dataTransfer = { setData() {}, setDragImage(node) { image = node; } };
        editor.dragStart({ target: second, dataTransfer });
        const appearance = node => {
          const box = node.getBoundingClientRect(), style = getComputedStyle(node);
          const number = getComputedStyle(node.querySelector('.session-user-order-number'));
          // Edges are kept in 1/64 px; their difference at another place has a rounding error.
          const side = value => Math.round(value * 64) / 64;
          return { width: side(box.width), height: side(box.height), radius: style.borderRadius,
            padding: style.padding, numberBackground: number.backgroundColor, numberMargin: number.marginLeft };
        };
        const source = appearance(second), preview = appearance(image.firstElementChild);
        const box = first.getBoundingClientRect(); editor.chooseDrop(box.left, box.top + box.height / 2);
        const mark = getComputedStyle(first, '::before');
        const visibleMarker = first.classList.contains('drop-before') && mark.content !== 'none'
          && inset + Number.parseFloat(mark.left) >= 0;
        editor.finishDrag();
        return { inset, source, preview, visibleMarker, copies: document.querySelectorAll('.session-user-drag-image').length };
      }, mode);
      assert.ok(result.inset >= 7, `${mode || 'normal'} reserves outline and insertion-marker space`);
      assert.deepEqual(result.preview, result.source, `${mode || 'normal'} drag image matches the source tag`);
      assert.equal(result.visibleMarker, true);
      assert.equal(result.copies, 0);
    }
    for (const mode of ['', 'select']) {
      await page.evaluate(mode => state.sessionUserEditor.setMode(mode), mode);
      const source = page.locator('#session-user-list .session-user-badge').nth(1);
      const first = page.locator('#session-user-list .session-user-badge').first();
      const sourceId = await source.getAttribute('data-user-id');
      await page.evaluate(() => {
        globalThis.firstMarkerPainted = false;
        if (globalThis.observeFirstMarker) document.removeEventListener('dragover', observeFirstMarker);
        globalThis.dragSteps = [];
        globalThis.observeFirstMarker = event => {
          const node = document.querySelector('#session-user-list .session-user-badge');
          dragSteps.push([event.clientX, event.clientY, node.className, document.getAnimations().map(animation => animation.effect?.target?.id || animation.effect?.target?.className)]);
          if (!node.classList.contains('drop-before')) return;
          const box = node.getBoundingClientRect(), marker = getComputedStyle(node, '::before');
          const x = box.left + Number.parseFloat(marker.left) + 2, y = box.top + box.height / 2;
          firstMarkerPainted ||= node.contains(document.elementFromPoint(x, y));
        };
        document.addEventListener('dragover', observeFirstMarker);
      });
      if (mode === 'select') {
        // A checkbox gesture only selects; it must never reorder the roster.
        const before = await page.evaluate(() => state.sessionUserEditor.entries.map(user => user.id));
        const checkbox = await source.locator('.session-user-checkbox').boundingBox(), target = await first.boundingBox();
        await page.mouse.move(checkbox.x + checkbox.width / 2, checkbox.y + checkbox.height / 2);
        await page.mouse.down(); await page.mouse.move(target.x + 2, target.y + 18, { steps: 5 }); await page.mouse.up();
        assert.deepEqual(await page.evaluate(() => state.sessionUserEditor.entries.map(user => user.id)), before);
        const native = (await host.api('/api/state')).session_user_entries.map(user => user.id);
        assert.deepEqual(native, before);
        assert.equal(await page.locator('.session-user-drag-image').count(), 0);
      }
      // Selection reserves the numbered/checkbox region for clicks. Start the
      // actual HTML drag on the name, retaining the first-edge marker check.
      // The browser reports the pointer over the target only once or twice, so the
      // roster has to be in its place by then.
      await page.evaluate(async () => { await Promise.allSettled(document.getAnimations().filter(animation => animation.effect?.getTiming().iterations !== Infinity).map(animation => animation.finished)); });
      const marks = mode ? [1, 0] : await page.evaluate(() => {
        const editor = state.sessionUserEditor, box = editor.list.getBoundingClientRect();
        const count = () => editor.list.querySelectorAll('.drop-before,.drop-after').length;
        editor.beginDrag(editor.list.querySelector('.session-user-badge')); editor.chooseDrop(box.right, box.bottom);
        const inside = count();
        editor.list.dispatchEvent(new DragEvent('dragleave', { bubbles: true, relatedTarget: editor.trash }));
        const outside = count(); editor.finishDrag();
        return [inside, outside];
      });
      assert.deepEqual(marks, [1, 0], 'the insertion mark goes when the pointer leaves the list for the trash');
      await source.locator('.session-user-name').dragTo(first, { targetPosition: { x: 2, y: 18 } });
      assert.equal(await page.evaluate(() => firstMarkerPainted), true, `${mode || 'normal'} first marker is actually painted during HTML dragging ${JSON.stringify(await page.evaluate(() => dragSteps))}`);
      await page.waitForFunction(id => state.sessionUserEditor.entries[0].id === id && !state.sessionUserEditor.busy, sourceId);
      assert.equal((await host.api('/api/state')).session_user_entries[0].id, sourceId, 'Actual HTML drop reaches the native atomic reorder');
    }
  });

  test(`${name} touch Host keeps user outlines and first insertion marks inside the scroll track in every editing mode`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page, host } = await open(t, engine, 'host', { hasTouch: true, isMobile: true });
    await host.api('/api/session-users/add', { name: '第二位 用户' });
    await page.waitForFunction(() => state.sessionUserEditor.entries.length === 2);
    await page.setViewportSize({ width: 700, height: 1080 });
    await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); activateHostWorkspace('users', { inputOrigin: 'programmatic' }); });
    await page.waitForFunction(() => document.querySelector('#session-user-list .session-user-badge').getBoundingClientRect().height > 0);
    for (const mode of ['', 'rename', 'select']) {
      const result = await page.evaluate(mode => {
        const editor = state.sessionUserEditor; editor.setMode(mode);
        const [first, second] = editor.list.querySelectorAll('.session-user-badge');
        if (mode === 'select') { editor.selected.add(second.dataset.userId); editor.sync(); }
        const rect = first.getBoundingClientRect(), bounds = editor.list.getBoundingClientRect();
        const hitHeight = Number.parseFloat(getComputedStyle(first, '::before').height);
        let prevent = false;
        if (mode === 'rename') editor.dragStart({target: second, preventDefault() { prevent = true; }});
        else { editor.beginDrag(second); editor.chooseDrop(rect.left, rect.top + rect.height / 2); }
        const after = first.getBoundingClientRect(), marker = getComputedStyle(first, '::before');
        const result = { coarse: editor.coarse, height: rect.height, hitHeight, inset: rect.left - bounds.left,
          same: rect.width === after.width && rect.height === after.height,
          marked: first.classList.contains('drop-before') && rect.left + Number.parseFloat(marker.left) >= bounds.left,
          renameRejected: prevent, drag: Boolean(editor.drag) };
        editor.finishDrag(); return result;
      }, mode);
      assert.equal(result.coarse, true); assert.equal(result.height, 36); assert.equal(result.hitHeight, 44);
      assert.ok(result.inset >= 7 && result.same, JSON.stringify(result));
      if (mode === 'rename') assert.ok(result.renameRejected && !result.drag, 'Rename retains its deliberate exclusion of reordering');
      else assert.equal(result.marked, true);
    }
  });

  test(`${name} Host info-bubble placement excludes its entry transform`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page } = await open(t, engine);
    await page.evaluate(() => {
      fetchState = async () => {}; state.eventSource?.close();
      activateHostWorkspace('settings');
    });
    const button = page.locator('button[aria-describedby="host-av-sync-info"]');
    const bubble = page.locator('#host-av-sync-info');
    await button.click();
    await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
    const gap = await button.evaluate(node => {
      const anchor = node.getBoundingClientRect();
      const tip = document.getElementById(node.getAttribute('aria-describedby')).getBoundingClientRect();
      return anchor.top - tip.bottom;
    });
    assert.ok(Math.abs(gap - 7) <= 1, `Settled gap must remain 7px, observed ${gap}`);
    await page.evaluate(() => { closeCacheAdvancedInfo(); });
    await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
    assert.equal(await bubble.evaluate(node => node.matches(':popover-open')), false);
    await bubble.evaluate(node => { node.removeAttribute('popover'); node.showPopover = undefined; });
    await button.click();
    await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
    assert.ok(await button.evaluate(node => {
      const anchor = node.getBoundingClientRect(), tip = document.getElementById(node.getAttribute('aria-describedby')).getBoundingClientRect();
      return Math.abs(anchor.top - tip.bottom - 7) <= 1;
    }), 'The existing no-Popover path also excludes its own motion transform');
  });

  test(`${name} Remote full-text bubble retains top-layer geometry and exit motion on rapid reopen`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page } = await open(t, engine, 'remote');
    await page.evaluate(() => {
      fetchState = async () => {}; state.eventSource?.close();
      state.data.current_item = { id: 'bubble-song', play_id: 'bubble-song', bvid: 'BV1xx411c7mD',
        display_title: '完整标题 gypqj '.repeat(35), requester_name: 'Alice',
        owner_name: '完整上传者 '.repeat(35), cache_status: 'ready', duration_seconds: 120 };
      render(); openPlaybackSheet();
    });
    const anchor = page.locator('[data-playback-metadata-field="title"]');
    await page.waitForFunction(() => document.querySelector('[data-playback-metadata-field="title"]').classList.contains('is-disclosable'));
    await anchor.click();
    const bubble = page.locator('#playback-metadata-popover');
    await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
    assert.equal(await bubble.evaluate(node => node.matches(':popover-open')), true, 'Text annotations use the same top layer as info bubbles');
    const geometry = await bubble.evaluate(node => {
      const rect = node.getBoundingClientRect(), text = node.querySelector('p');
      return { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom,
        width: rect.width, height: rect.height, scrolls: text.scrollHeight > text.clientHeight,
        overflow: getComputedStyle(node).overflow, scrollOverflow: getComputedStyle(text).overflow };
    });
    assert.ok(geometry.left >= 8 && geometry.right <= 432 && geometry.top >= 8 && geometry.bottom <= 948);
    assert.ok(geometry.width <= 320 && geometry.height <= 224);
    assert.equal(geometry.overflow, 'visible', 'The shared speech-bubble arrow stays outside the scroll region');
    assert.equal(geometry.scrollOverflow, 'auto');
    assert.equal(geometry.scrolls, true, 'Full text remains available through bounded scrolling');
    const closing = await page.evaluate(() => {
      const tip = elements.playbackMetadataPopover, anchor = state.playbackMetadataPopoverAnchor;
      const position = [tip.style.left, tip.style.top];
      closePlaybackMetadataPopover();
      return { hidden: tip.hidden, topLayer: tip.matches(':popover-open'),
        positionKept: position[0] === tip.style.left && position[1] === tip.style.top,
        anchorKept: state.playbackMetadataPopoverAnchor === anchor,
        durations: tip.getAnimations().map(animation => animation.effect.getTiming().duration) };
    });
    assert.equal(closing.hidden, false, 'Exit must remain painted');
    assert.equal(closing.topLayer, true);
    assert.equal(closing.positionKept, true);
    assert.equal(closing.anchorKept, true);
    assert.ok(closing.durations.includes(120));
    await anchor.click();
    await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
    assert.equal(await bubble.evaluate(node => !node.hidden && node.matches(':popover-open')), true, 'A stale close must not hide the reopened node');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => elements.playbackMetadataPopover.hidden);
    assert.equal(await bubble.evaluate(node => node.matches(':popover-open')), false);
    assert.equal(await anchor.getAttribute('aria-expanded'), 'false');
    assert.equal(await page.evaluate(() => state.playbackSheetOpen), true, 'First Escape closes only the annotation');
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await anchor.click();
    assert.ok(await bubble.evaluate(node => getComputedStyle(node).transitionDuration.split(',').every(duration => Number.parseFloat(duration) <= 0.001)));
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => elements.playbackMetadataPopover.hidden);
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await bubble.evaluate(node => { node.removeAttribute('popover'); node.showPopover = undefined; node.hidePopover = undefined; });
    await anchor.click();
    await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
    const fallback = await bubble.boundingBox();
    assert.ok(fallback && fallback.x >= 8 && fallback.y >= 8 && fallback.x + fallback.width <= 432 && fallback.y + fallback.height <= 948);
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => elements.playbackMetadataPopover.hidden);
  });

  for (const role of ['host', 'remote']) test(`${name} ${role} help bubbles keep shared geometry, motion, layering and rapid-reopen ownership`, {
    skip: nativeLimit, timeout: 120000,
  }, async t => {
    const { page } = await open(t, engine, role, role === 'remote' ? { hasTouch: true, isMobile: true } : {});
    await page.evaluate(role => {
      fetchState = async () => {}; state.eventSource?.close();
      if (role === 'host') setRemoteQrPinned(true);
      else {
        // The casting help is there once the Host has told this phone about the room.
        setRemoteMenuOpen(true); document.getElementById('ktv-menu-toggle').click();
        document.getElementById('ktv-menu-help').hidden = false;
      }
    }, role);
    const id = role === 'host' ? 'internet-remote-mode-description' : 'ktv-menu-guidance';
    const bubble = page.locator(`#${id}`), button = page.locator(`button[aria-describedby="${id}"]`);
    for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(theme => applyTheme(theme), theme);
      await button.click();
      await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
      const style = await bubble.evaluate(node => {
        const s = getComputedStyle(node), r = node.getBoundingClientRect();
        return { font: s.fontSize, weight: s.fontWeight, line: s.lineHeight, radius: s.borderRadius,
          padding: s.padding, transform: s.transform, painted: node.contains(document.elementFromPoint(r.x + 10, r.y + 10)),
          layer: node.matches(':popover-open'), width: r.width };
      });
      assert.deepEqual({font: style.font, weight: style.weight, line: style.line, radius: style.radius, padding: style.padding},
        {font: '14px', weight: '400', line: '20px', radius: '12px', padding: '10px 14px'}, theme);
      assert.equal(style.transform, 'matrix(1, 0, 0, 1, 0, 0)');
      assert.ok(style.layer && style.painted && style.width <= 320);
      const exit = await button.evaluate(node => {
        node.click(); const tip = document.getElementById(node.getAttribute('aria-describedby'));
        return { layer: tip.matches(':popover-open'), left: tip.style.left,
          animations: tip.getAnimations().map(animation => ({ duration: animation.effect.getTiming().duration,
            frames: animation.effect.getKeyframes().map(frame => frame.transform).filter(Boolean) })) };
      });
      assert.ok(exit.layer && exit.left);
      assert.ok(exit.animations.some(animation => animation.duration === 120 && animation.frames.some(frame => frame.includes('3px'))));
      await button.evaluate(node => node.click());
      await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
      assert.equal(await bubble.evaluate(node => node.matches(':popover-open')), true);
      await page.keyboard.press('Escape');
      await page.waitForFunction(id => !document.getElementById(id).matches(':popover-open'), id);
    }
    if (role === 'remote') {
      await button.hover();
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      assert.equal(await bubble.evaluate(node => node.matches(':popover-open')), false, 'Remote hover alone never opens help');
    }
    for (const [width, height] of role === 'host' ? [[700, 500], [1920, 1080]] : [[320, 480], [440, 956], [844, 390]]) {
      await page.setViewportSize({ width, height });
      for (const language of ['zh', 'en', 'ja']) {
        await page.evaluate(language => setLanguage(language), language);
        // The menu finds its place again after a new size of the window: a press meanwhile lands beside the button.
        await button.evaluate(async node => {
          for (let last = '', same = 0; same < 5;) {
            await new Promise(requestAnimationFrame);
            const {x, y, width} = node.getBoundingClientRect(), now = [x, y, width].join();
            same = now === last ? same + 1 : 0; last = now;
          }
        });
        await button.click();
        await bubble.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
        const bounds = await bubble.boundingBox();
        assert.ok(bounds, JSON.stringify({role,language,width,height, help:await bubble.evaluate(node => ({
          open:node.matches(':popover-open'), class:node.parentElement.className,
          expanded:node.parentElement.querySelector('button')?.getAttribute('aria-expanded'),
          focused:document.activeElement?.id, visibility:getComputedStyle(node).visibility}))}));
        assert.ok(bounds.x >= 7 && bounds.y >= 7 && bounds.x + bounds.width <= width - 7
          && bounds.y + bounds.height <= height - 7, `${role} ${language} ${width}x${height}: ${JSON.stringify(bounds)}`);
        await page.keyboard.press('Escape');
        await page.waitForFunction(id => !document.getElementById(id).matches(':popover-open'), id);
      }
    }
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await button.evaluate(node => node.blur());
    await button.focus();
    await bubble.waitFor({state:'visible'});
    assert.ok(await bubble.evaluate(node => getComputedStyle(node).transitionDuration.split(',').every(duration => Number.parseFloat(duration) <= 0.001)));
    await page.keyboard.press('Escape');
    await page.waitForFunction(id => !document.getElementById(id).matches(':popover-open'), id);
  });

  for (const fallback of [false, true]) test(`${name} Remote first tap animates every help bubble${fallback ? ' without Popover' : ''}`, {
    skip: nativeLimit, timeout: 120000,
  }, async t => {
    const { page } = await open(t, engine, 'remote', { hasTouch: true, isMobile: true });
    page.setDefaultTimeout(5000);
    await page.evaluate(fallback => {
      fetchState = async () => {}; state.eventSource?.close();
      if (fallback) document.querySelectorAll('.remote-tooltip-bubble').forEach(tip => {
        tip.removeAttribute('popover'); tip.showPopover = undefined; tip.hidePopover = undefined;
      });
      window.helpEntryFrames = [];
      window.captureHelpEntry = true;
      // Observe the real tap after the application's handler, in the same frame.
      // Pausing actual CSS transitions makes the mid-animation paint deterministic.
      document.addEventListener('click', event => {
        const button = event.target.closest('.remote-info-button');
        if (!button || !window.captureHelpEntry) return;
        const tip = document.getElementById(button.getAttribute('aria-describedby'));
        const animations = tip.getAnimations();
        const frames = animations.map(animation => ({ duration: animation.effect.getTiming().duration,
          frames: animation.effect.getKeyframes().map(frame => ({ opacity: frame.opacity, transform: frame.transform })) }));
        for (const animation of animations) { animation.pause(); animation.currentTime = 60; }
        const style = getComputedStyle(tip);
        window.helpEntryFrames.push({ id: tip.id, frames, opacity: Number(style.opacity),
          y: new DOMMatrixReadOnly(style.transform).m42, layer: tip.matches(':popover-open'),
          pinned: button.closest('.info-trigger-wrap').classList.contains('is-pinned') });
      });
      setRemoteMenuOpen(true); setRemoteSettingsSectionOpen(true);
    }, fallback);
    async function entry(button) {
      if (fallback) await button.evaluate(node => {
        // Queue help is cloned after page load, so disable its API as well.
        const tip = node.closest('.info-trigger-wrap').querySelector('.remote-tooltip-bubble')
          || document.getElementById(node.getAttribute('aria-describedby'));
        tip.removeAttribute('popover'); tip.showPopover = undefined; tip.hidePopover = undefined;
      });
      const count = await page.evaluate(() => window.helpEntryFrames.length);
      await button.tap();
      const result = await page.evaluate(() => window.helpEntryFrames.at(-1));
      assert.equal(await page.evaluate(() => window.helpEntryFrames.length), count + 1,
        `Each tap opens its own bubble: ${await button.getAttribute('aria-describedby')}`);
      assert.ok(result.pinned, `${result.id}: touch pins the help`);
      assert.equal(result.layer, !fallback);
      assert.ok(result.frames.some(animation => animation.duration === 120
        && animation.frames[0].opacity === '0' && animation.frames.at(-1).opacity === '1'),
      `${result.id}: first tap must fade in, ${JSON.stringify(result)}`);
      assert.ok(result.frames.some(animation => animation.duration === 120
        && animation.frames[0].transform === 'translateY(3px)' && animation.frames.at(-1).transform === 'translateY(0px)'),
      `${result.id}: first tap must slide 3px, ${JSON.stringify(result)}`);
      assert.ok(result.opacity > 0 && result.opacity < 1 && result.y > 0 && result.y < 3,
        `${result.id}: the actual middle frame must be partially painted and displaced`);
      await page.evaluate(() => {
        for (const tip of document.querySelectorAll('.remote-tooltip-bubble.is-visible')) {
          tip.getAnimations().forEach(animation => animation.finish());
        }
      });
      await page.keyboard.press('Escape');
      await page.waitForFunction(() => !document.querySelector('.remote-tooltip-bubble.is-visible, .remote-tooltip-bubble.is-closing'));
    }
    assert.equal(await page.locator('#remote-settings-content .remote-info-button').count(), 0);
    // The casting help is there once the Host has told this phone about the room.
    await page.evaluate(() => { document.getElementById('ktv-menu-toggle').click(); document.getElementById('ktv-menu-help').hidden = false; });
    await entry(page.locator('button[aria-describedby="ktv-menu-guidance"]'));
    await page.evaluate(() => {
      setRemoteMenuOpen(false);
      state.data.current_item = { id: 'help-song', play_id: 'help-song', display_title: '歌曲', requester_name: 'Alice', cache_status: 'ready' };
      render(); openPlaybackSheet();
    });
    for (const id of ['remote-av-sync-info', 'remote-volume-info', 'remote-key-shift-info']) {
      await entry(page.locator(`button[aria-describedby="${id}"]`));
    }
    await page.evaluate(() => { closePlaybackSheet({ immediate: true }); openHistoryExportDialog(); });
    for (const id of ['history-export-source-info', 'history-export-page-info']) {
      await entry(page.locator(`button[aria-describedby="${id}"]`));
    }
    await page.evaluate(() => { closeHistoryExportDialog(); openBindingSheet({}, { pages: [{ page: 1, part: '示例', duration: 120 }] }); });
    await entry(page.locator('button[aria-describedby="binding-sheet-help"]'));
    await page.evaluate(() => closeBindingSheet());
    await page.locator('#binding-sheet').waitFor({ state: 'hidden' });
    await page.evaluate(() => {
      state.data.playlist = [{ id: 'queue-help', display_title: '队列歌曲', requester_name: 'Alice', cache_status: 'pending' }];
      renderQueue(state.data.playlist);
    });
    await entry(page.locator('.queue-drag-handle').first());
    assert.equal(await page.evaluate(() => window.helpEntryFrames.length), 8);
    if (fallback) return;
    await page.evaluate(() => {
      window.captureHelpEntry = false;
      state.data.queue_version = 'queue-help-version';
      state.data.playlist.push({ id: 'queue-help-2', display_title: '第二首', requester_name: 'Alice', cache_status: 'pending' });
      renderQueue(state.data.playlist);
      window.helpQueueNode = elements.queueList.firstElementChild;
    });
    const handle = page.locator('.queue-drag-handle').first();
    const origin = await handle.boundingBox();
    const x = origin.x + origin.width / 2, y = origin.y + origin.height / 2;
    await page.mouse.move(x, y); await page.mouse.down();
    await page.mouse.move(x + 3, y + 1); await page.mouse.up();
    assert.equal(await handle.getAttribute('aria-expanded'), 'true', 'Sub-6px jitter still opens help');
    assert.equal(await page.evaluate(() => state.reorderConfirmSheetOpen), false);
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => !document.querySelector('.remote-tooltip-bubble.is-closing'));
    const dragOrigin = await handle.boundingBox();
    const dragX = dragOrigin.x + dragOrigin.width / 2, dragY = dragOrigin.y + dragOrigin.height / 2;
    const target = await page.locator('.queue-item').nth(1).boundingBox();
    await page.mouse.move(dragX, dragY); await page.mouse.down();
    assert.equal(await page.evaluate(() => state.dragItemId), 'queue-help');
    // Stay inside the visible row, rather than crossing its clipped bottom edge.
    await page.mouse.move(dragX, target.y + target.height * 0.6);
    assert.deepEqual(await page.evaluate(() => ({ moved: state.dragMoved, target: state.dragTargetId,
      after: state.dragTargetAfter })), { moved: true, target: 'queue-help-2', after: true });
    await page.mouse.up();
    assert.equal(await page.evaluate(() => state.reorderConfirmSheetOpen), true);
    assert.deepEqual(await page.evaluate(() => state.reorderConfirmIntent), {
      itemId: 'queue-help', targetIndex: 1, queueVersion: 'queue-help-version', title: '队列歌曲',
    });
    assert.equal(await handle.getAttribute('aria-expanded'), 'false', 'Dragging must suppress the following help click');
    await page.evaluate(() => closeReorderConfirmSheet());
    await page.locator('#reorder-confirm-sheet').waitFor({ state: 'hidden' });
    const cancelOrigin = await handle.boundingBox();
    const cancelX = cancelOrigin.x + cancelOrigin.width / 2, cancelY = cancelOrigin.y + cancelOrigin.height / 2;
    await page.mouse.move(cancelX, cancelY); await page.mouse.down();
    await page.mouse.move(cancelX, cancelY + 7);
    await handle.dispatchEvent('pointercancel', { pointerId: 1, pointerType: 'mouse', bubbles: true });
    await page.mouse.up();
    assert.deepEqual(await page.evaluate(() => ({ dragging: state.dragItemId, confirmation: state.reorderConfirmSheetOpen,
      ids: state.data.playlist.map(item => item.id), nodePreserved: elements.queueList.firstElementChild === window.helpQueueNode })),
    { dragging: '', confirmation: false, ids: ['queue-help', 'queue-help-2'], nodePreserved: true });
  });

  for (const role of ['host', 'remote']) test(`${name} ${role} ratings save editable waiting values and lock only actual submission`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page, home } = await open(t, engine, role);
    await ratingDialog(page, { bvid: 'BV1xx411c7mD', title: 'Rating fixture', owner_mid: 42 }, home, { role });
  });

  test(`${name} desktop rail hover matches selection and random covers ignore title/artwork size`, {
    skip: nativeLimit, timeout: 90000,
  }, async t => {
    const { page } = await open(t, engine);
    const rail = page.locator('#work-rail-random');
    for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(theme => { applyTheme(theme); activateHostWorkspace('queue', { inputOrigin: 'programmatic' }); }, theme);
      await rail.hover();
      await rail.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
      const hover = await rail.evaluate(node => getComputedStyle(node).color);
      await rail.click();
      await rail.evaluate(node => Promise.allSettled(node.getAnimations().map(animation => animation.finished)));
      assert.equal(await rail.evaluate(node => getComputedStyle(node).color), hover, theme);
    }
    await page.route('**/fixture-cover', route => route.fulfill({ contentType: 'image/svg+xml', body:
      '<svg xmlns="http://www.w3.org/2000/svg" width="90" height="500"><rect width="90" height="500" fill="orange"/></svg>' }));
    for (const [width, height] of [[700, 600], [700, 1080], [1280, 1080], [1920, 1080]]) {
      await page.setViewportSize({ width, height });
      // Resizing into the narrow desktop layout folds an idle tool sheet.
      // Settle that layout and open it before measuring its cover contents.
      await page.waitForFunction(() => !state.hostWorkspaceTransition);
      await page.evaluate(() => renderHostWorkspaceSelection());
      if (await rail.getAttribute('aria-expanded') === 'false') await rail.click();
      const covers = [];
      for (const [title, artwork] of [['短标题', false], ['Long title 中文'.repeat(25), true]]) {
        await page.evaluate(({ title, artwork }) => {
          state.gatchaCandidate = { bvid: 'BV1xx411c7mD', title, owner_name: 'Artist', cover_url: artwork ? location.origin + '/fixture-cover' : '' };
          state.gatchaView = 'candidate'; renderGatchaWorkspace();
        }, { title, artwork });
        await page.locator('#gatcha-candidate-card').waitFor({ state: 'visible' });
        if (artwork) await page.locator('#gatcha-candidate-card img').evaluate(image => image.decode());
        await page.evaluate(() => Promise.allSettled(document.getAnimations()
          .filter(animation => animation.effect?.getTiming().iterations !== Infinity).map(animation => animation.finished)));
        covers.push(await page.locator('#gatcha-candidate-card .search-result-cover').evaluate(node => {
          const rect = node.getBoundingClientRect(); return { width: rect.width, height: rect.height };
        }));
      }
      assert.deepEqual(covers[0], covers[1], 'Image dimensions and title must not resize the cover');
      assert.ok(Math.abs(covers[0].width / covers[0].height - 16 / 9) < 0.01);
      const size = await page.locator('#gatcha-candidate-card').evaluate(node => {
        const parent = node.parentElement, style = getComputedStyle(parent);
        return { actual: node.getBoundingClientRect().width,
          available: parent.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) };
      });
      assert.ok(Math.abs(size.actual - Math.min(360, size.available)) < 1, JSON.stringify(size));
    }
  });

  test(`${name} Remote progress remains keyboard/touch usable and cancels interrupted scrubbing`, {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const { page } = await open(t, engine, 'remote');
    await page.evaluate(() => {
      fetchState = async () => {}; state.eventSource?.close();
      state.ratingOptOut = true;
      const current = { id: 'seek-fixture', bvid: 'BV1xx411c7mD', title: 'Seek fixture', cache_status: 'ready', selected_pages: [1], selected_durations: [120],
        video_media_url: location.origin + '/fixture.mp4', audio_variants: [{ audio_url: location.origin + '/fixture.m4a' }] };
      state.data.current_item = current;
      state.data.playback_generation = 1;
      state.data.player_status = { item_id: current.id, playback_generation: 1, current_time: 20, duration: 120, is_paused: true };
      renderCurrentItem(current); openPlaybackSheet();
      renderCurrentPlaybackState(current);
      renderPlayerControls(current, 'local');
      paintPlaybackClockSurfaces();
    });
    const requests = [];
    await page.route('**/api/player/control', async route => {
      requests.push(route.request().postDataJSON());
      await route.fulfill({ json: { ok: true, data: {} } });
    });
    const range = page.locator('#playback-sheet-seek');
    // The morph keeps content inert while its translated surface is moving.
    // Measure and interact only after its owner restores the settled layout.
    await page.locator('.playback-sheet-body:not([inert])').waitFor({ state: 'visible' });
    // The panel's entry transform can still be running then: its fractional
    // translation moves the range's edges by float residue (43.99997 in WebKit).
    // Measure and click only the settled panel.
    await page.waitForFunction(() => document.getElementById('playback-sheet-panel').getAnimations()
      .every(animation => animation.playState !== 'running'));
    await range.waitFor({ state: 'visible' });
    await range.evaluate(node => node.blur());
    assert.equal(await range.evaluate(node => node.matches(':focus')), false);
    assert.equal(await range.evaluate(node => getComputedStyle(node).height), '44px');
    const rect = await range.boundingBox();
    // WebKit can round the two viewport coordinates independently. Check the
    // exact layout height and hit-test both edges of the rendered control.
    assert.deepEqual(await range.evaluate(node => {
      const r = node.getBoundingClientRect(), x = r.left + r.width / 2;
      return [getComputedStyle(node).height, node.offsetHeight,
        ...[r.top + 0.5, r.bottom - 0.5].map(y => document.elementFromPoint(x, y) === node)];
    }), ['44px', 44, true, true]);
    assert.ok(Math.abs(rect.height - 44) < 0.001, JSON.stringify(rect));
    const initialPosition = Number(await range.inputValue());
    await range.click({ position: { x: rect.width / 2, y: rect.height / 2 } });
    assert.equal(await range.evaluate(node => node.classList.contains('is-engaged')), true);
    assert.equal(Number(await range.inputValue()), initialPosition, 'First click only reveals the thumb');
    assert.equal(requests.length, 0, 'Revealing the thumb cannot send a seek');
    let response = page.waitForResponse(value => value.url().endsWith('/api/player/control'));
    await range.click({ position: { x: rect.width / 2, y: rect.height / 2 } });
    await response;
    await page.waitForFunction(() => !state.playerControlPendingAction);
    assert.equal(await range.evaluate(node => node.matches(':focus')), true);
    assert.equal(requests.length, 1);
    assert.equal(requests[0].action, 'seek-absolute');
    const before = Number(await range.inputValue());
    response = page.waitForResponse(value => value.url().endsWith('/api/player/control'));
    await page.keyboard.press('ArrowRight');
    await response;
    await page.waitForFunction(() => !state.playerControlPendingAction);
    assert.equal(requests.length, 2);
    assert.ok(requests[1].target_seconds > before);
    const dragBounds = await range.boundingBox();
    const start = Number(await range.inputValue()) / Number(await range.getAttribute('max'));
    await page.mouse.move(dragBounds.x + 5 + start * (dragBounds.width - 10), dragBounds.y + dragBounds.height / 2);
    await page.mouse.down();
    await page.mouse.move(dragBounds.x + 5 + 0.75 * (dragBounds.width - 10), dragBounds.y + dragBounds.height / 2, { steps: 5 });
    assert.equal(await page.evaluate(() => state.playbackSheetSeekScrubbing), true);
    assert.equal(requests.length, 2, 'Dragging previews locally until release');
    const dragged = Number(await range.inputValue());
    await page.evaluate(() => paintPlaybackClockSurfaces());
    assert.equal(Number(await range.inputValue()), dragged, 'Clock updates must preserve the drag');
    response = page.waitForResponse(value => value.url().endsWith('/api/player/control'));
    await page.mouse.up();
    await response;
    await page.waitForFunction(() => !state.playerControlPendingAction);
    assert.equal(requests.length, 3);
    assert.ok(Math.abs(requests[2].target_seconds - 90) <= 1);
    await range.evaluate(node => { node.value = '90'; node.dispatchEvent(new Event('input', { bubbles: true })); });
    assert.equal(await page.evaluate(() => state.playbackSheetSeekScrubbing), true);
    await range.dispatchEvent('pointercancel');
    assert.equal(await page.evaluate(() => state.playbackSheetSeekScrubbing), false);
    assert.equal(requests.length, 3, 'Cancellation must not seek');
    await page.evaluate(() => closePlaybackSheet());
    assert.equal(await range.evaluate(node => node.classList.contains('is-engaged')), false);
  });

  test(`${name} isolated audience receives download progress without recreating media or changing authority`, {
    skip: nativeLimit, timeout: 120000,
  }, async t => {
    const directory = mkdtempSync(path.join(root, '.tmp/audience progress 中文 & '));
    t.after(() => rmSync(directory, { recursive: true, force: true }));
    const result = await runNative(process.execPath,
      ['tests/browser/native_presentation_output_relay.cjs', desktop, directory, name.toLowerCase()],
      process.env, 100000);
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.match(result.stdout, /audience download progress: PASS/);
  });

  test(`${name} Host titles reserve glyph paint room in single-line, two-line and scrolling layouts`, {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const { page } = await open(t, engine);
    for (const width of [1920, 700]) {
      await page.setViewportSize({ width, height: 1080 });
      for (const family of ['', 'Arial, sans-serif']) {
        const paint = await page.evaluate(family => {
          elements.currentTitle.style.fontFamily = family;
          elements.currentTitleText.textContent = 'gypqj'; measurePersistentStage();
          const range = document.createRange(); range.selectNodeContents(elements.currentTitleText);
          const glyph = range.getBoundingClientRect(), text = elements.currentTitleText.getBoundingClientRect();
          return { top: glyph.top - text.top, bottom: text.bottom - glyph.bottom };
        }, family);
        assert.ok(paint.top >= 2 && paint.bottom >= 2, `Glyph bounds need paint room: ${JSON.stringify(paint)}`);
      }
    }
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.evaluate(() => {
      elements.currentTitle.style.fontFamily = '';
      elements.currentTitle.style.maxWidth = '300px';
      elements.currentTitleText.textContent = 'gypqj 演唱版本 gypqj ending'; measurePersistentStage();
    });
    await page.waitForFunction(() => elements.currentTitle.dataset.visibleLines === '2');
    assert.equal(await page.locator('#current-title').evaluate(node => node.classList.contains('is-scrolling')), false);
    await page.evaluate(() => {
      elements.currentTitleText.textContent = 'gypqj 很长的歌曲标题 '.repeat(30); measurePersistentStage();
    });
    await page.waitForFunction(() => elements.currentTitle.classList.contains('is-scrolling'));
    assert.equal(await page.locator('#current-title-text').evaluate(node => getComputedStyle(node).animationName), 'text-marquee-loop');
  });

  test(`${name} Host console and transition use shared queue badges without cache borders or media replacement`, {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const { page } = await open(t, engine);
    await page.evaluate(() => {
      fetchState = async () => {}; state.eventSource?.close();
      state.data.playlist = [
        { id: 'next-song', display_title: '下一首 gypqj', requester_name: 'Alice', selected_durations: [120], cache_status: 'pending' },
        { id: 'failed-song', display_title: '缓存失败的歌曲', requester_name: 'Alice', selected_durations: [150], cache_status: 'failed' },
        { id: 'ready-song', display_title: '已缓存的歌曲', requester_name: 'Alice', selected_durations: [180], cache_status: 'ready' },
      ];
      state.data.current_item = { id: 'current-song', display_title: '当前歌曲', cache_status: 'failed', cache_message: '状态 <unsafe>' };
      state.presentationSession = { ...state.presentationSession, mode: 'localDualScreen', phase: 'active' };
      applyPresentationCompositionDom(state.presentationSession.generation, 'stageOnly');
      window.statusMedia = document.createElement('video'); elements.playerFrame.appendChild(window.statusMedia);
      window.statusNowCard = elements.presentationHostAnnouncement.querySelector('.player-delay-now-row');
      window.statusQueueCards = [...elements.presentationHostAnnouncement.querySelectorAll('.player-delay-list-row')];
    });
    for (const width of [1920, 700]) {
      await page.setViewportSize({ width, height: 1080 });
      for (const theme of ['light', 'dark', 'blue']) {
        for (const cacheStatus of ['pending', 'queued', 'downloading', 'failed', 'ready', '', 'unknown']) {
          const result = await page.evaluate(({ theme, cacheStatus }) => {
            applyTheme(theme);
            const surface = elements.presentationHostAnnouncement;
            const before = surface.querySelector('.player-delay-now-row').getBoundingClientRect();
            state.data.playlist[0].cache_status = cacheStatus;
            state.data.playlist[0].cache_progress = 40;
            elements.currentTitleText.textContent = '当前歌曲';
            renderCurrentPresentationScene(); renderPresentationHostSurface();
            const frame = elements.playerFrame, border = getComputedStyle(frame, '::after');
            const colors = {};
            for (const token of ['red', 'green', 'muted', 'accent']) {
              const probe = document.createElement('span'); probe.style.color = `var(--${token})`; frame.appendChild(probe);
              colors[token] = getComputedStyle(probe).color; probe.remove();
            }
            const cards = [...surface.querySelectorAll('.player-delay-now-row, .player-delay-list-row')];
            const after = cards[0].getBoundingClientRect();
            return { frameState: frame.hasAttribute('data-cache-state'), frameBorder: border.borderTopStyle,
              cards: cards.map(card => {
                const stroke = getComputedStyle(card, '::after');
                const badge = card.querySelector('.queue-order'), style = getComputedStyle(badge);
                const label = badge.querySelector('.queue-badge-label'), error = badge.querySelector('.queue-badge-error');
                const icon = card.querySelector('.queue-badge-play');
                const box = badge.getBoundingClientRect(), bounds = card.getBoundingClientRect();
                const aligned = [...card.querySelectorAll('.player-delay-song-title,.player-delay-requester,.player-delay-duration')]
                  .map(node => getComputedStyle(node).textAlign);
                return { state: badge.dataset.cacheState || '', border: stroke.borderTopStyle,
                  number: label.textContent, labelHidden: getComputedStyle(label).display === 'none',
                  playHidden: !icon || getComputedStyle(icon).display === 'none',
                  cross: getComputedStyle(error).display !== 'none', color: style.color, badgeBorder: style.borderTopColor,
                  radius: style.borderTopLeftRadius, size: [box.width, box.height], aligned,
                  inside: box.left >= bounds.left && box.right <= bounds.right && box.top >= bounds.top && box.bottom <= bounds.bottom };
              }), colors, media: window.statusMedia.isConnected,
              preserved: cards[0] === window.statusNowCard && cards.slice(1).every((card, index) => card === window.statusQueueCards[index]),
              geometry: [before.width, before.height, after.width, after.height],
              heading: parseFloat(getComputedStyle(surface.querySelector('.player-delay-heading')).fontSize),
              headingColor: getComputedStyle(surface.querySelector('.player-delay-heading')).color,
              headingText: surface.querySelector('.player-delay-heading').textContent,
              expectedHeading: t('player.followingQueue'),
              subheadingHidden: getComputedStyle(surface.querySelector('.player-delay-section-title')).display === 'none',
              padding: ['Top', 'Right', 'Bottom', 'Left'].map(side => getComputedStyle(surface.querySelector('.player-delay-card'))[`padding${side}`]),
              song: parseFloat(getComputedStyle(surface.querySelector('.player-delay-song-title')).fontSize),
              listSong: parseFloat(getComputedStyle(surface.querySelector('.player-delay-list-row .player-delay-song-title')).fontSize),
              metadata: parseFloat(getComputedStyle(surface.querySelector('.player-delay-requester')).fontSize),
              line: getComputedStyle(surface.querySelector('.player-delay-song-title')).lineHeight,
              containerHeight: surface.clientHeight };
          }, { theme, cacheStatus });
          const failed = cacheStatus === 'failed';
          assert.equal(result.frameState, false, 'Playback must not own song-card cache state');
          assert.equal(result.frameBorder, 'none', 'No cache stroke around the playback area');
          const [primary, failure, ready] = result.cards;
          assert.equal(primary.state, cacheStatus === 'queued' ? 'pending' : ['pending', 'downloading', 'failed', 'ready'].includes(cacheStatus) ? cacheStatus : '');
          assert.equal(primary.color, result.colors[failed ? 'red' : cacheStatus === 'ready' ? 'green' : 'muted']);
          assert.equal(primary.cross, failed); assert.equal(primary.labelHidden, failed);
          assert.equal(failure.state, 'failed'); assert.equal(failure.color, result.colors.red);
          assert.equal(failure.cross, true); assert.equal(failure.labelHidden, true);
          assert.equal(ready.state, 'ready'); assert.equal(ready.color, result.colors.green);
          assert.equal(ready.cross, false); assert.equal(ready.labelHidden, false);
          assert.deepEqual(result.cards.map(card => card.number), ['1', '2', '3'], 'The console primary is queue item 1');
          for (const card of result.cards) {
            assert.equal(card.border, 'none', 'No cache outline around any song card');
            assert.equal(card.playHidden, true, 'The console uses numbers for every song');
            assert.equal(card.radius, '50%'); assert.equal(card.size[0], card.size[1]);
            assert.deepEqual(card.aligned, ['left', 'left', 'right'], 'Titles/requesters align left and durations align right');
            assert.equal(card.inside, true, `${theme}/${width}: badge fits the card`);
          }
          assert.equal(result.preserved, true, 'Cache-only changes preserve the song-card nodes');
          assert.deepEqual(result.geometry.slice(0, 2), result.geometry.slice(2), 'Cache badges cannot change card geometry');
          assert.equal(result.media, true, 'State styling must not replace media');
          assert.equal(result.heading, 24, 'The console uses the Host title size');
          assert.equal(result.headingColor, result.colors.accent, 'The following queue heading keeps the theme accent');
          assert.equal(result.headingText, result.expectedHeading);
          assert.equal(result.subheadingHidden, true, 'The redundant following-queue subtitle reserves no space');
          assert.deepEqual(result.padding, ['16px', '16px', '16px', '16px']);
          // Independent original console ratios, rather than production-generated expectations.
          const bounded = (minimum, ratio, maximum) => Math.min(maximum, Math.max(minimum, result.containerHeight * ratio));
          assert.ok(Math.abs(result.song - bounded(15, 0.055, 27)) < 0.1, JSON.stringify(result));
          assert.ok(Math.abs(result.listSong - bounded(13, 0.042, 20)) < 0.1, JSON.stringify(result));
          assert.ok(Math.abs(result.metadata - bounded(11, 0.036, 17)) < 0.1, JSON.stringify(result));
          assert.ok(Math.abs(parseFloat(result.line) - result.song * 1.28) < 0.1);
        }
      }
    }
    await page.evaluate(() => {
      state.localAdvanceOverlayPrimaryItem = structuredClone(state.data.playlist[0]);
      state.localAdvanceOverlayFollowItems = structuredClone(state.data.playlist.slice(1));
      state.localAdvanceDelayDeadline = Date.now() + 60000;
      state.data.playlist = state.data.playlist.map(item => ({ ...item, cache_status: 'downloading' }));
      renderCurrentPresentationScene();
    });
    const transition = page.locator('#player-frame > .player-delay-overlay');
    assert.deepEqual(await transition.locator('.player-delay-now-row, .player-delay-list-row')
      .evaluateAll(cards => cards.map(card => card.dataset.cacheState)), ['downloading', 'downloading', 'downloading'],
    'Frozen transition labels still follow fresh cache snapshots');
    const transitionIcon = await transition.locator('.queue-badge-play').evaluate(node => ({
      path: node.querySelector('path').getAttribute('d'), viewBox: node.getAttribute('viewBox'),
      display: getComputedStyle(node).display,
      reference: document.querySelector('#queue-current-icon-wrap .icon-play path').getAttribute('d'),
    }));
    assert.equal(transitionIcon.path, 'M8 5v14l11-7z');
    assert.equal(transitionIcon.path, transitionIcon.reference, 'Transition uses the exact queue play glyph');
    assert.equal(transitionIcon.viewBox, '0 0 24 24'); assert.notEqual(transitionIcon.display, 'none');
    assert.equal(await page.locator('#player-frame').evaluate(frame => getComputedStyle(frame, '::after').borderTopStyle), 'none');
    await page.evaluate(() => {
      state.localAdvanceOverlayPrimaryItem = { ...state.localAdvanceOverlayPrimaryItem, item_incarnation_id: 'original-song', cache_status: 'pending' };
      state.data.playlist[0] = { ...state.data.playlist[0], item_incarnation_id: 'different-song', cache_status: 'failed' };
      renderCurrentPresentationScene();
    });
    assert.equal(await transition.locator('.player-delay-now-row').getAttribute('data-cache-state'), 'pending',
      'Reusing an item ID cannot borrow cache state from a different incarnation');
    await page.evaluate(() => {
      state.localAdvanceOverlayPrimaryItem.cache_status = 'failed'; renderCurrentPresentationScene();
    });
    assert.equal(await transition.locator('.queue-badge-play').evaluate(node => getComputedStyle(node).display), 'none');
    assert.equal(await transition.locator('.player-delay-play-icon .queue-badge-error').evaluate(node => getComputedStyle(node).display), 'block');
    for (const [language, heading] of [['zh', '后续点歌列表'], ['en', 'Following request list'], ['ja', '後続の予約リスト']]) {
      await page.evaluate(language => { setLanguage(language); renderPresentationHostSurface(); }, language);
      assert.equal(await page.locator('#presentation-host-announcement .player-delay-heading').innerText(), heading);
      assert.equal(await page.locator('#presentation-host-announcement .player-delay-section-title').isVisible(), false);
      assert.deepEqual(await page.locator('#presentation-host-announcement .queue-badge-label').allTextContents(), ['1', '2', '3']);
    }
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.evaluate(() => {
      state.presentationSession = { ...state.presentationSession, mode: 'singleScreen', phase: 'inactive' };
      applyPresentationCompositionDom(state.presentationSession.generation, 'combined');
      elements.playerPanel.classList.add('is-tauri-fullscreen');
      document.body.classList.add('is-tauri-fullscreen-active'); handleFullscreenChange();
      renderCurrentPresentationScene(); updateLocalAdvanceDelayOverlay(null);
    });
    await transition.waitFor({ state: 'visible' });
    assert.equal(await page.locator('body').evaluate(node => node.classList.contains('is-presentation-control-host')), false);
    assert.equal(await page.locator('#presentation-host-announcement').isVisible(), false,
      'Leaving the dual-screen console must not overlay its numbered layout on fullscreen playback');
    assert.equal(await transition.locator('.player-delay-countdown').isVisible(), true);
    assert.equal(await transition.locator('.player-delay-section-title').isVisible(), true);
    assert.equal(await transition.locator('.player-delay-heading').evaluate(node => parseFloat(getComputedStyle(node).fontSize)), 48,
      'Fullscreen transitions retain the viewing-distance scale rather than the 24px console heading');
    await page.evaluate(() => {
      elements.playerPanel.classList.remove('is-tauri-fullscreen'); document.body.classList.remove('is-tauri-fullscreen-active');
      handleFullscreenChange();
      state.presentationSession = { ...state.presentationSession, mode: 'localDualScreen', phase: 'active' };
      applyPresentationCompositionDom(state.presentationSession.generation, 'stageOnly');
    });
    await page.evaluate(() => {
      state.localAdvanceDelayDeadline = 0;
      state.localAdvanceOverlayPrimaryItem = null;
      state.localAdvanceOverlayFollowItems = null;
      state.data.playlist = []; renderPresentationHostSurface();
    });
    assert.equal(await page.locator('#presentation-host-announcement .player-delay-now-row').evaluate(card =>
      getComputedStyle(card, '::after').borderTopStyle), 'none', 'An empty queue placeholder has no cache stroke');
    assert.equal(await page.locator('#presentation-host-announcement .player-delay-play-icon').evaluate(node =>
      getComputedStyle(node).visibility), 'hidden', 'An empty queue cannot claim item 1');
  });

  test(`${name} shared UP badges align in search, detail and wrapped Remote playback metadata`, {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    for (const role of ['host', 'remote']) {
      const { page } = await open(t, engine, role);
      for (const family of ['', 'Arial, sans-serif']) {
        const alignment = await page.evaluate(family => {
          const area = document.createElement('div'); area.style.cssText = 'position:fixed;left:20px;top:100px;z-index:9999;width:220px';
          area.style.fontFamily = family;
          const search = document.createElement('div'); search.className = 'search-result-owner owner-badge-label'; search.style.fontSize = '12px';
          renderOwnerBadgeLabel(search, 'UP 主 gypqj');
          const detail = document.createElement('div');
          window.BilikaraSongDetail.renderOwnerLabel(detail, {}, 'UP 主 gypqj', [], t);
          area.append(search, detail); document.body.appendChild(area);
          const rows = [search, detail];
          if (document.documentElement.dataset.uiClient === 'remote') {
            const field = document.createElement('div'); field.className = 'playback-metadata-field'; field.dataset.playbackMetadataField = 'owner';
            const owner = document.createElement('div'); owner.className = 'current-owner-line owner-badge-label';
            renderOwnerBadgeLabel(owner, 'UP 主 gypqj '.repeat(8)); field.appendChild(owner); area.appendChild(field); rows.push(owner);
          }
          const result = rows.map(row => {
            const badge = row.querySelector('.owner-badge'), label = row.querySelector('.owner-badge-name, strong');
            const border = badge.getBoundingClientRect(), range = document.createRange(); range.selectNodeContents(label);
            const line = range.getClientRects()[0], glyphRange = document.createRange(); glyphRange.selectNodeContents(badge);
            const glyph = glyphRange.getBoundingClientRect();
            return { center: border.y + border.height / 2 - (line.y + line.height / 2),
              topRoom: glyph.top - border.top, bottomRoom: border.bottom - glyph.bottom,
              transform: getComputedStyle(badge).transform, margin: getComputedStyle(badge).marginTop };
          });
          area.remove(); return result;
        }, family);
        for (const row of alignment) {
          assert.equal(row.transform, 'none'); assert.equal(row.margin, '0px');
          assert.ok(Math.abs(row.center) < 1.5, `${role} ${family}: ${JSON.stringify(row)}`);
          assert.ok(row.topRoom >= 0 && row.bottomRoom >= 0, `UP glyph must fit its border: ${JSON.stringify(row)}`);
        }
      }
    }
  });

  test(`${name} empty-session prerequisite stays accented, guidance stays muted and drag deletion retains a stable target through snapshots`, {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const { page, host } = await open(t, engine);
    await page.locator('#work-rail-users').click();
    await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); });
    for (const theme of ['light', 'dark', 'blue']) {
      const colors = await page.evaluate(theme => {
        applyTheme(theme); state.sessionUserEditor.render({ ...state.data, session_user_entries: [] });
        const guidance = getComputedStyle(document.querySelector('.session-user-guidance'));
        const prerequisite = getComputedStyle(document.querySelector('.session-user-prerequisite'));
        const request = getComputedStyle(document.getElementById('gatcha-session-user-notice'));
        const probe = document.createElement('span'); probe.style.color = 'var(--muted)'; document.body.append(probe);
        const muted = getComputedStyle(probe).color; probe.remove();
        return { guidance: guidance.color, muted, weight: guidance.fontWeight,
          prerequisite: [prerequisite.color, prerequisite.fontWeight], request: [request.color, request.fontWeight] };
      }, theme);
      assert.equal(colors.guidance, colors.muted, theme);
      assert.equal(colors.weight, '400');
      assert.deepEqual(colors.prerequisite, colors.request, theme);
    }
    await page.evaluate(() => state.sessionUserEditor.render(state.data));
    const drag = await page.evaluate(() => {
      const editor = state.sessionUserEditor;
      editor.beginDrag(editor.list.querySelector('.session-user-badge'));
      editor.render(state.data);
      const enabled = !editor.trash.disabled;
      const slot = editor.trash.closest('.session-user-trash-slot'), box = slot.getBoundingClientRect();
      const event = type => new DragEvent(type, { bubbles: true, dataTransfer: new DataTransfer(),
        clientX: box.x + box.width / 2, clientY: box.y + box.height / 2 });
      editor.trash.dispatchEvent(event('dragover'));
      const highlighted = editor.trash.classList.contains('drag-over');
      editor.trash.dispatchEvent(new DragEvent('dragleave', { bubbles: true,
        relatedTarget: editor.trash.querySelector('path'), clientX: box.x + box.width / 2, clientY: box.y + box.height / 2 }));
      const staysHighlighted = editor.trash.classList.contains('drag-over');
      slot.dispatchEvent(new DragEvent('dragleave', { bubbles: true, clientX: box.right + 20, clientY: box.bottom + 20 }));
      const clearsOutside = !editor.trash.classList.contains('drag-over');
      editor.finishDrag();
      return { enabled, highlighted, staysHighlighted, clearsOutside, released: editor.trash.disabled };
    });
    assert.deepEqual(drag, { enabled: true, highlighted: true, staysHighlighted: true, clearsOutside: true, released: true });
    // The list still moves up by half a tag while the page opens: a press on its way can end beside the tag.
    await atRest(page);
    await watchInput(page);
    await page.locator('.session-user-badge').dragTo(page.locator('.session-user-trash-slot'));
    await page.waitForFunction(() => !state.sessionUserEditor.busy);
    assert.deepEqual((await host.api('/api/state')).session_users, [], `Actual native drag/drop deletes only on drop: ${await inputSeen(page)}`);
    assert.equal(await page.evaluate(() => Boolean(state.sessionUserEditor.drag)), false);
  });
}

test('actual local-library HTTP search counts and renders unique videos across overlapping sources', {
  skip: nativeLimit, timeout: 60000,
}, async t => {
  const { page, home, host } = await open(t, chromium);
  const files = {
    'gatcha_uids.json': { schema_version: 2, uids: ['42'], profiles: {} },
    'gatcha_cache.json': { schema_version: 3, uids: { '42': [
      { bvid: 'BV1xx411c7mD', title: 'Song original' },
      { bvid: 'BV1z84y1p7oS', title: 'Song second' },
    ] }, profiles: {} },
    'gatcha_favlist.json': { schema_version: 2, items: [
      { bvid: 'BV1xx411c7mD', title: 'Song original', fav_uid: '42', fav_folder_id: '10' },
      { bvid: 'BV1xx411c7mD', title: 'Song original', fav_uid: '42', fav_folder_id: '20' },
      { bvid: 'BV0000000001', title: 'Song favorite' },
    ], folders: [] },
  };
  for (const [name, value] of Object.entries(files)) writeFileSync(path.join(home, name), JSON.stringify(value), 'utf8');
  const first = await host.api('/api/gatcha/search?q=Song&limit=2'), second = await host.api('/api/gatcha/search?q=Song&limit=2&offset=2');
  assert.equal(first.matched_count, 3);
  assert.deepEqual(first.items.map(item => item.bvid), ['BV1xx411c7mD', 'BV1z84y1p7oS']);
  assert.deepEqual(second.items.map(item => item.bvid), ['BV0000000001']);
  assert.equal(second.has_more, false);
  await page.locator('#work-rail-request').click();
  await page.locator('[data-request-view="search"]').click();
  await page.locator('[data-search-mode="local"]').click();
  await page.locator('#search-query').fill('Song');
  await page.locator('#search-button').click();
  await page.waitForFunction(() => state.searchModeState.local.items.length === 3 && !state.searchModeState.local.loading);
  assert.deepEqual(await page.evaluate(() => state.searchModeState.local.items.map(item => item.bvid)), ['BV1xx411c7mD', 'BV1z84y1p7oS', 'BV0000000001']);
  assert.equal(await page.locator('#search-results .search-result-item').count(), 3);
});

for (const role of ['host', 'remote']) test(`${role} search results follow a language switch, play counts included`, {
  skip: nativeLimit, timeout: 60000,
}, async t => {
  const { page } = await open(t, chromium, role);
  let items = [3702, 15000, 120000000].map((played_count, index) => ({bvid: `BV0000000000${index}`.slice(0, 12), title: `Song ${index}`, played_count}));
  await page.route('**/api/gatcha/search?**', route => route.fulfill({json: {ok: true, data: {items, matched_count: items.length, has_more: false}}}));
  const search = () => page.evaluate(async () => {
    elements.searchQuery.value = 'Song'; elements.searchForm.requestSubmit();
    await new Promise(done => setTimeout(done, 400));
  });
  const counts = async language => page.evaluate(async language => {
    setLanguage(language); await new Promise(done => setTimeout(done, 100));
    return [...elements.searchResults.querySelectorAll('.search-result-plays')].map(node => node.textContent);
  }, language);
  await search();
  assert.deepEqual(await counts('en'), ['3702', '15k', '120M']);
  assert.deepEqual(await counts('ja'), ['3702', '1.5万', '1.2億']);
  assert.deepEqual(await counts('zh'), ['3702', '1.5万', '1.2亿']);
  items = [];
  await search();
  const status = () => page.evaluate(() => [elements.searchResults, elements.searchMessage]
    .map(node => node?.textContent.trim()).filter(Boolean).join());
  assert.equal(await status(), role === 'host' ? '本地曲库里没有匹配结果。' : '没有匹配结果。');
  await page.evaluate(() => setLanguage('en'));
  assert.equal(await status(), role === 'host' ? 'No matching results in the local library.' : 'No matching results.');
  // A request on its way keeps its busy button; the cards change language once it settles.
  items = [{bvid: 'BV1xx411c7mD', title: 'Song', url: 'https://www.bilibili.com/video/BV1xx411c7mD', played_count: 3}];
  await search();
  const button = () => page.evaluate(() => {
    const node = elements.searchResults.querySelector('button[data-url]');
    return [node === window.__pressed, node.disabled, node.textContent];
  });
  await page.evaluate(role => {
    const pending = () => { window.__requests = (window.__requests || 0) + 1; return new Promise(done => { window.__settle = done; }); };
    if (role === 'host') handleAddByUrl = pending; else addByUrl = pending;
    window.__pressed = elements.searchResults.querySelector('button[data-url]');
    __pressed.click(); setLanguage('zh'); __pressed.click();
    elements.searchResults.querySelector('button[data-url]').click();
  }, role);
  assert.deepEqual((await button()).slice(0, 2), [true, true]);
  assert.equal(await page.evaluate(() => window.__requests), 1);
  await page.evaluate(() => window.__settle());
  await page.waitForFunction(() => elements.searchResults.querySelector('button[data-url]') !== window.__pressed);
  assert.deepEqual(await button(), [false, false, await page.evaluate(key => t(key), role === 'host' ? 'search.add' : 'search.detail')]);
});

for(const [name,engine] of Object.entries({chromium,webkit}))test(`${name} desktop Settings source options fit translated labels in their visible layout`,{
  skip:nativeLimit,timeout:60000,
},async t=>{
  const {page}=await open(t,engine,'host',{},true);
  for(const width of [700,1024]) {
    await page.setViewportSize({width,height:800});
    for(const language of ['en','zh','ja']) {
      await page.evaluate(language=>setLanguage(language),language);
      await openHostSettingControl(page,'cache-download-source-select');
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))));
      const layout=await page.locator('#cache-source-row').getAttribute('data-layout');
      assert.ok(['inline','stacked'].includes(layout));
      const bounds=await page.locator('#cache-source-row').evaluate(row=>{
        const outer=row.getBoundingClientRect(),labels=[...row.children].map(n=>n.getBoundingClientRect()),
          select=row.querySelector('select').getBoundingClientRect(),toggle=row.querySelector('.cache-hires-switch').getBoundingClientRect();
        const text=[...row.querySelectorAll('.cache-panel-label')].map(n=>{
          const range=document.createRange();range.selectNodeContents(n);return range.getBoundingClientRect();
        });
        return {inside:outer.width>0&&labels.every(r=>r.width>0&&r.left>=outer.left-1&&r.right<=outer.right+1)
          &&select.right<=outer.right+1&&toggle.right<=outer.right+1,
          aligned:Math.abs(text[0].left-text[1].left)<1&&Math.abs(select.right-toggle.right)<1,
          sameRow:Math.abs(labels[0].top-labels[1].top)<1,
          separateRows:labels[1].top>=labels[0].bottom};
      });
      assert.equal(bounds.inside,true,JSON.stringify({width,language,bounds}));
      if(layout==='stacked')assert.ok(bounds.aligned&&bounds.separateRows,JSON.stringify({width,language,bounds}));
      else assert.equal(bounds.sameRow,true);
      await page.keyboard.press('Escape');
    }
  }
});

for(const engine of [chromium,webkit])for(const role of ['host','remote'])test(`${engine.name()} ${role} toast grows to 75 percent without overflowing`,{skip:nativeLimit,timeout:90000},async t=>{
  const {page}=await open(t,engine,role,{},role==='host');
  const toast=page.locator('#app-toast');
  for(const width of role==='host'?[700,1920]:[320,393,1100])for(const language of ['zh','en','ja']){
    await page.setViewportSize({width,height:900});await page.evaluate(language=>{setLanguage(language);setAppMessage(t('common.back').repeat(200));},language);
    await toast.waitFor({state:'visible'});
    const geometry=await toast.boundingBox();
    assert.ok(geometry.width>=width*.74&&geometry.width<=width*.75+1,JSON.stringify(geometry));
    assert.ok(geometry.x>=0&&geometry.x+geometry.width<=width,JSON.stringify(geometry));
  }
  const evidence=process.env.BILIKARA_UI_BATCH_EVIDENCE;
  if(evidence){mkdirSync(evidence,{recursive:true});await page.setViewportSize({width:role==='host'?700:393,height:900});
    await page.evaluate(()=>{setLanguage('zh');setAppMessage('这是一条用于检查提示宽度的测试消息。较长内容会自然换行，并且不会遮住全部页面。');});
    await page.screenshot({path:path.join(evidence,`toast-${role}-${engine.name()}.png`)});}
  await page.evaluate(()=>setAppMessage('完成'));
  assert.ok((await toast.boundingBox()).width<150,'short notices retain their natural width');
});

for (const engine of [chromium, webkit]) test(`${engine.name()} failed downloads keep their queue row height and show the whole reason`, {
  timeout: 60000, skip: nativeLimit,
}, async t => {
  const { page } = await open(t, engine, 'host', {}, true);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.locator('#work-rail-queue').click();
  const rows = (language, requester, cache_message) => page.evaluate(async ([language, requester, cache_message]) => {
    // A state still on its way must not paint over the rows below.
    state.eventSource?.close(); fetchState = async () => false; setLanguage(language); render = () => {};
    const song = (id, extra) => ({ id, display_title: '晴天', requester_name: requester, cache_status: 'queued', ...extra });
    const paint = async second => {
      renderPlaylist([song('a'), song('b', second), song('c')], null, state.data.cache_policy);
      await new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));
      const row = elements.playlist.querySelectorAll('.song-item')[1], note = row.querySelector('.song-note');
      const lines = Math.round(note.clientHeight / Number.parseFloat(getComputedStyle(note).lineHeight));
      return { height: row.offsetHeight, note: note.textContent, lines, hidden: note.scrollHeight - note.clientHeight };
    };
    return { pending: await paint({}), failed: await paint({ cache_status: 'failed', cache_message }), ready: await paint({ cache_status: 'ready' }) };
  }, [language, requester, cache_message]);
  for (const [language, requester] of [['zh', '小满'], ['en', 'Leo'], ['ja', 'ひなた']]) {
    const { pending, failed, ready } = await rows(language, requester, '媒体下载失败，请查看诊断或重试');
    assert.ok(failed.note, language);
    // Two lines fit the row. A third one, for Japanese or for English in a wide font, may add its last two pixels and no more.
    assert.ok(failed.height - pending.height <= (failed.lines > 2 ? 2 : 0), `${language} row grew to ${failed.height} with ${failed.lines} lines`);
    assert.equal(ready.height, pending.height, language);
    assert.ok(failed.hidden <= 1, `${language} reason cut by ${failed.hidden}px`);
  }
  // A long singer name leaves too little beside it: the reason moves below, never out of sight.
  const { failed } = await rows('ja', 'Alexandra Montgomery-Wellington the Third', '媒体下载失败，请查看诊断或重试');
  assert.ok(failed.hidden <= 1, `reason cut by ${failed.hidden}px`);
  // The longest reason of each language is still read whole.
  const longest = await page.evaluate(() => ['zh', 'en', 'ja'].map(language => {
    setLanguage(language);
    const reason = Object.keys(state.translations.zh).filter(key => key === 'cache.refused' || key.startsWith('cache.durl_') || key.startsWith('cache.reason.'))
      .map(key => t(key, { page: 12, code: 503, count: 3, source: 'DownKyi' })).sort((a, b) => b.length - a.length)[0];
    renderPlaylist([{ id: `long-${language}`, display_title: '晴天', requester_name: '小满', cache_status: 'failed', cache_message: '缓存失败: media access was forbidden' }], null, state.data.cache_policy);
    const note = elements.playlist.querySelector('.song-item .song-note');
    note.textContent = reason;
    return [language, note.scrollHeight - note.clientHeight <= 1];
  }));
  assert.deepEqual(longest, [['zh', true], ['en', true], ['ja', true]]);
});

for (const engine of [chromium, webkit]) for (const role of ['host', 'remote']) {
  test(`${engine.name()} ${role} media-list appearance keeps requester identity, actions and row geometry`, {
    timeout: 60000, skip: nativeLimit,
  }, async t => {
    const { page, reloadWithState } = await open(t, engine, role, { reducedMotion: 'reduce' }, role === 'host');
    const remote = role === 'remote';
    await page.route('https://i0.hdslb.com/bfs/archive/ui-media-list-fixture.svg', route => route.fulfill({
      contentType: 'image/svg+xml',
      body: '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 160 90"><rect width="160" height="90" fill="#667b86"/><path d="M0 90L60 28l42 40 28-26 30 48" fill="#a4b4b5"/><circle cx="120" cy="23" r="9" fill="#e0d5bd"/></svg>',
    }));
    await page.setViewportSize(remote ? { width: 360, height: 800 } : { width: 700, height: 700 });
    await page.locator(remote ? '#queue-view-button' : '#work-rail-queue').click();
    const paintFixture = page => page.evaluate(remote => {
      state.eventSource?.close();
      fetchState = async () => false;
      const song = (id, name, title) => ({
        id, display_title: title, requester_name: name, item_incarnation_id: 'inc-' + id,
        cache_status: 'ready', cover_url: 'https://i0.hdslb.com/bfs/archive/ui-media-list-fixture.svg',
      });
      const current = song('current', 'Aki é', '忘れられない夏の日 — The Long Way Home');
      const queue = [
        song('one', 'Aki e\u0301', '长标题示例：给仍在路上的每一个人'),
        song('two', 'Mika & <Jun>', 'NIGHT WALK (Live at the Riverside)'),
        song('three', ' ', '春の光と街角'),
      ];
      const history = [{
        ...current, requested_at: 1700000000, request_count: 2,
        original_url: 'https://www.bilibili.com/video/BV17x411w7KC',
      }];
      Object.assign(state.data, { current_item: current, playlist: queue, history });
      window.paintMediaList = () => {
        if (remote) {
          renderCurrentItem(current, 'local');
          renderQueue(state.data.playlist);
        } else {
          renderQueueCurrent(current);
          renderPlaylist(state.data.playlist, current, state.data.cache_policy);
          document.getElementById('open-rating-button').disabled = false;
        }
        renderHistory(history);
      };
      paintMediaList();
    }, remote);
    await paintFixture(page);
    const rows = page.locator(remote ? '.queue-item' : '#playlist .song-item');
    const first = rows.nth(0), second = rows.nth(1), third = rows.nth(2);
    const names = first.locator('.requester-meta'), current = page.locator(remote ? '#current-requester' : '#queue-current-requester');
    const historical = page.locator('#history-list .requester-meta').first();
    assert.equal(await names.getAttribute('data-requester-tone'), await current.getAttribute('data-requester-tone'));
    assert.equal(await historical.getAttribute('data-requester-tone'), await current.getAttribute('data-requester-tone'));
    assert.equal(await third.locator('.requester-meta').isVisible(), false);
    assert.equal(await second.locator('.requester-name').textContent(), 'Mika & <Jun>');
    assert.equal(await second.locator('.requester-name').locator('*').count(), 0);
    assert.match(await names.getAttribute('title'), /Aki/);
    assert.equal(await page.locator('html').getAttribute('data-requester-colors'), 'identity');
    assert.equal(await page.locator('html').getAttribute('data-requester-style'), 'badge');

    if (!remote) {
      const typography = node => node.evaluate(n => {
        const css = getComputedStyle(n);
        return [css.fontSize, css.fontWeight, css.lineHeight, css.color];
      });
      assert.deepEqual(await typography(page.locator('#queue-current-title')), await typography(first.locator('.song-title')));
      assert.deepEqual(await typography(page.locator('#queue-current-requester')), await typography(names));
      assert.equal(await page.locator('#queue-current').evaluate(n => getComputedStyle(n).boxShadow), 'none');
      assert.equal(await first.locator('.song-cover').isVisible(), true);
      await first.locator('.song-cover img').evaluate(image => image.decode());
    }
    const toggle = second.locator('.menu-toggle');
    const menu = second.locator('.media-row-actions');
    const measurements = [];
    const evidence = process.env.BILIKARA_MEDIA_LIST_EVIDENCE;
    if (evidence) mkdirSync(evidence, { recursive: true });
    for (const width of remote ? [360, 1024] : [700, 1440]) {
      await page.setViewportSize({ width, height: remote ? 800 : 700 });
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      if (!await toggle.isVisible()) await page.locator(remote ? '#queue-view-button' : '#work-rail-queue').click();
      const originalSize = (await second.boundingBox()).height;
      for (const theme of ['light', 'dark', 'blue']) {
        await page.evaluate(theme => applyTheme(theme), theme);
        await toggle.focus();
        await page.keyboard.press('Enter');
        await menu.waitFor({ state: 'visible' });
        assert.equal(await toggle.getAttribute('aria-expanded'), 'true');
        assert.equal((await second.boundingBox()).height, originalSize);
        const commands = await menu.evaluate(panel => {
          const box = panel.getBoundingClientRect();
          const buttons = [...panel.querySelectorAll('button')];
          const backgrounds = buttons.map(button => getComputedStyle(button).backgroundColor);
          const positions = buttons.map(button => button.getBoundingClientRect().top);
          const buttonPath = panel.querySelector('[data-action="remove"] path').getAttribute('d');
          const button = buttons[0].getBoundingClientRect();
          const hit = document.elementFromPoint(button.left + button.width / 2, button.top + button.height / 2);
          const visible = panel.contains(hit);
          return { visible, hit: hit?.className, top: box.top, position: getComputedStyle(panel).position, backgrounds, positions, buttonPath, left: box.left, right: box.right, width: innerWidth };
        });
        assert.ok(commands.visible && commands.left >= 0 && commands.right <= commands.width, JSON.stringify(commands));
        assert.ok(Math.max(...commands.positions) - Math.min(...commands.positions) < 2, 'actions remain horizontal');
        if (!remote) {
          assert.equal(commands.backgrounds[0], commands.backgrounds[1], 'move up and down use the same fill');
          assert.notEqual(commands.backgrounds[0], commands.backgrounds[2], 'play now has a distinct fill');
        }
        assert.equal(commands.buttonPath, await page.evaluate(() =>
          new DOMParser().parseFromString(BilikaraMediaList.trashIcon, 'image/svg+xml').querySelector('path').getAttribute('d')));
        assert.equal(await toggle.evaluate(n => document.activeElement !== n), true, 'keyboard activation moves to an action');
        const menuContrast = await controlContrast(toggle);
        assert.ok(menuContrast.ratio >= 3, `${role} ${width} ${theme} ellipsis contrast: ${JSON.stringify(menuContrast)}`);
        const requesterContrast = await controlContrast(names.locator('.requester-name'), await paintedBackdrop(names));
        assert.ok(requesterContrast.ratio >= 4.5, `${role} ${theme} requester contrast: ${JSON.stringify(requesterContrast)}`);
        measurements.push({ role, width, theme, ellipsis: menuContrast, requester: requesterContrast });
        const skip = menu.locator('[data-action="move-next"]');
        const wasDisabled = await skip.isDisabled();
        await skip.evaluate(n => { n.disabled = true; });
        await page.keyboard.press('End');
        assert.equal(await menu.evaluate(n => document.activeElement === [...n.querySelectorAll('button:not(:disabled)')].at(-1)), true);
        await page.keyboard.press('ArrowLeft');
        assert.equal(await skip.evaluate(n => document.activeElement === n), false, 'horizontal navigation skips disabled actions');
        await page.keyboard.press('Home');
        assert.equal(await menu.evaluate(n => document.activeElement === n.querySelector('button:not(:disabled)')), true);
        await skip.evaluate((n, value) => { n.disabled = value; }, wasDisabled);
        await menu.locator('.primary-button').focus();
        await assertFocusBoundary(menu.locator('.primary-button'), false, '-4px');
        assert.equal(await menu.locator('.primary-button').evaluate(n => {
          const css = getComputedStyle(n);
          return css.outlineColor === css.color && css.outlineColor !== css.backgroundColor;
        }), true, 'a filled primary action retains a contrasting inner focus ring');
        if (evidence) await page.screenshot({ path: path.join(evidence, `queue-${role}-${width}-${theme}-${engine.name()}.png`) });
        await page.keyboard.press('Escape');
        await menu.waitFor({ state: 'hidden' });
        assert.equal(await toggle.evaluate(n => document.activeElement === n), true, 'Escape returns to the trigger');
      }
    }

    await page.locator(remote ? '#history-view-button' : '#work-rail-history').click();
    const historyToggle = page.locator('#history-list .menu-toggle').first();
    const historyMenu = page.locator('#history-list .media-row-actions').first();
    await historyToggle.focus();
    await page.keyboard.press('Enter');
    await historyMenu.waitFor({ state: 'visible' });
    assert.equal(await historyToggle.getAttribute('aria-expanded'), 'true');
    assert.equal(await historyMenu.locator('[data-action="history-remove"]').count(), remote ? 0 : 1);
    if (!remote) assert.equal(await historyMenu.locator('[data-action="history-remove"] path').getAttribute('d'),
      await page.evaluate(() => new DOMParser().parseFromString(BilikaraMediaList.trashIcon, 'image/svg+xml').querySelector('path').getAttribute('d')));
    await page.keyboard.press('Escape');
    await historyMenu.waitFor({ state: 'hidden' });
    assert.equal(await historyToggle.evaluate(n => document.activeElement === n), true);
    await page.locator(remote ? '#queue-view-button' : '#work-rail-queue').click();

    await first.evaluate(row => { window.mediaRow = row; window.mediaName = row.querySelector('.requester-name'); });
    if (remote) {
      await page.locator('#remote-menu-toggle').click();
      await page.locator('#remote-settings-toggle').click();
    } else await page.locator('#work-rail-settings').click();
    const switchLabel = page.locator('label[for="requester-multicolor"]');
    const selector = page.locator('#requester-display-style');
    for (const color of ['identity', 'theme']) {
      if (color === 'theme') await switchLabel.click();
      for (const appearance of ['badge', 'text']) {
        await selector.selectOption(appearance);
        if (!remote) await page.locator('#work-rail-queue').click();
        for (const theme of ['light', 'dark', 'blue']) {
          await page.evaluate(theme => applyTheme(theme), theme);
          await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
          const paints = await page.evaluate(() => {
            const probe = document.createElement('span');
            probe.style.color = 'var(--settings-group-bg)';
            document.body.append(probe);
            const background = getComputedStyle(probe).color;
            probe.remove();
            const luminance = color => {
              const [r, g, b] = color.match(/\d+/g).slice(0, 3).map(Number).map(v => v / 255)
                .map(v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4);
              return .2126 * r + .7152 * g + .0722 * b;
            };
            const read = node => {
              const name = node.querySelector('.requester-name');
              const fill = getComputedStyle(node).backgroundColor, ink = getComputedStyle(name).color;
              const values = [luminance(ink), luminance(fill === 'rgba(0, 0, 0, 0)' ? background : fill)].sort((a, b) => a - b);
              return {
                fill, ink, contrast: (values[1] + .05) / (values[0] + .05),
                weight: getComputedStyle(name).fontWeight,
                contextPosition: getComputedStyle(node.querySelector('.requester-context')).position,
              };
            };
            const first = read(window.mediaRow.querySelector('.requester-meta'));
            const second = read(window.mediaRow.nextElementSibling.querySelector('.requester-meta'));
            return { first, second };
          });
          assert.equal(paints.first.ink === paints.second.ink, color === 'theme', `${theme} ${color}`);
          assert.equal(paints.first.fill === 'rgba(0, 0, 0, 0)', appearance === 'text');
          assert.equal(paints.first.contextPosition === 'absolute', appearance === 'badge');
          for (const paint of [paints.first, paints.second]) {
            assert.ok(paint.contrast >= 4.5, `${theme} ${color} ${appearance}: ${JSON.stringify(paint)}`);
            if (appearance === 'text') assert.equal(paint.weight, '700');
          }
        }
        if (!remote) await page.locator('#work-rail-settings').click();
      }
    }
    if (evidence) writeFileSync(path.join(evidence, `contrast-${role}-${engine.name()}.json`), JSON.stringify(measurements, null, 2));
    await page.evaluate(() => paintMediaList());
    assert.equal(await first.evaluate(row => row === window.mediaRow && row.querySelector('.requester-name') === window.mediaName), true);
    await reloadWithState();
    await page.waitForFunction(() => document.documentElement.dataset.requesterStyle === 'text');
    assert.equal(await page.locator('html').getAttribute('data-requester-colors'), 'theme');
    assert.equal(await page.locator('#requester-multicolor').isChecked(), false);
    assert.equal(await selector.inputValue(), 'text');

    // Desktop's later stylesheet used to hide a shared current-row shadow
    // regression. Exercise the actual mobile Host documents and layout owner,
    // including landscape tablets, with the same queue fixture and assertions.
    if (!remote) for (const platform of ['android', 'ios']) {
      const { page: mobile } = await open(t, engine, 'host', { hasTouch: true, reducedMotion: 'reduce' }, false, platform);
      await paintFixture(mobile);
      const samples = [];
      for (const viewport of [{ width: 393, height: 844 }, { width: 1440, height: 900 }]) {
        await mobile.setViewportSize(viewport);
        const layout = viewport.width === 393 ? 'portrait' : 'landscape';
        await mobile.waitForFunction(layout => document.documentElement.dataset.hostLayout === layout, layout);
        await mobile.locator(layout === 'portrait' ? '[data-android-page="queue"]' : '#work-rail-queue').click();
        await mobile.locator('#queue-current').waitFor({ state: 'visible' });
        for (const theme of ['light', 'dark', 'blue']) {
          await mobile.evaluate(theme => applyTheme(theme), theme);
          const appearance = await mobile.evaluate(() => {
            const current = document.getElementById('queue-current');
            const pending = document.querySelector('#playlist .song-item');
            const typography = node => {
              const css = getComputedStyle(node);
              return [css.fontSize, css.fontWeight, css.lineHeight, css.color];
            };
            const ring = (node, column) => {
              const css = getComputedStyle(node), border = getComputedStyle(node, '::before');
              return { width: css.width, height: css.height, radius: css.borderRadius,
                column: getComputedStyle(column).width, inset: border.top,
                ringWidth: css.getPropertyValue('--queue-badge-ring-width').trim() };
            };
            return {
              platform: document.documentElement.dataset.hostPlatform,
              layout: document.documentElement.dataset.hostLayout,
              theme: document.documentElement.dataset.theme,
              shadow: getComputedStyle(current).boxShadow,
              currentTitle: typography(current.querySelector('.queue-current-title')),
              pendingTitle: typography(pending.querySelector('.song-title')),
              currentRequester: typography(current.querySelector('.requester-meta')),
              pendingRequester: typography(pending.querySelector('.requester-meta')),
              currentRing: ring(current.querySelector('.queue-current-progress-badge'), current.querySelector('.queue-current-side')),
              pendingRing: ring(pending.querySelector('.song-progress-badge'), pending.querySelector('.song-badge-column')),
              number: pending.querySelector('.song-index-label').textContent,
            };
          });
          samples.push({ viewport, ...appearance });
          if (evidence) writeFileSync(path.join(evidence, `current-row-${platform}-${engine.name()}.json`), JSON.stringify(samples, null, 2));
          assert.equal(appearance.platform, platform);
          assert.equal(appearance.layout, layout);
          assert.deepEqual(appearance.currentTitle, appearance.pendingTitle, `${platform} ${layout} ${theme}: one title role`);
          assert.deepEqual(appearance.currentRequester, appearance.pendingRequester, `${platform} ${layout} ${theme}: one requester role`);
          const originalRing = { width: '48px', height: '48px', radius: '50%', column: '54px', inset: '4px', ringWidth: '1.8px' };
          assert.deepEqual(appearance.currentRing, originalRing, 'current cache ring keeps its existing geometry');
          assert.deepEqual(appearance.pendingRing, originalRing, 'pending number ring keeps its existing geometry');
          assert.equal(appearance.number, '1', 'the existing pending numbering is unchanged');
          assert.equal(appearance.shadow, 'none', `${platform} ${layout} ${theme}: the current row has no elevation`);
          if (evidence && platform === 'ios' && engine.name() === 'webkit' && layout === 'portrait' && theme === 'light') {
            await mobile.screenshot({ path: path.join(evidence, 'current-row-ios-marked-webkit-light-393.png') });
          }
        }
      }
    }
  });
}

for (const role of ['host', 'remote']) {
  test(role + ' first cache of a full-video extraction part raises no routine extraction toast', {
    skip: nativeLimit, timeout: 60000,
  }, async t => {
    const { page } = await open(t, chromium, role, {}, role === 'host');
    const { languages } = JSON.parse(readFileSync(path.join(root, 'static/i18n.json'), 'utf8'));
    // Every catalog wording of the retired explanation, in all three languages.
    // Compared case-insensitively: the retired English hint began with "No separate track".
    const phrases = { zh: '无独立音轨', en: 'no separate track', ja: '独立した音声がない' };
    for (const [language, phrase] of Object.entries(phrases)) {
      assert.ok(languages[language]['cache.durl_extract'].toLowerCase().includes(phrase), `${language} catalog still names extraction`);
    }
    const result = await page.evaluate(async ({ role, phrases }) => {
      const toast = document.getElementById('app-toast');
      const shown = [];
      const record = () => { if (!toast.classList.contains('hidden') && toast.textContent.trim()) shown.push(toast.textContent.trim()); };
      new MutationObserver(record).observe(toast, { childList: true, characterData: true, subtree: true, attributes: true });
      const base = structuredClone(state.data);
      const track = (key, extra) => ({ key, phase: 'downloading', current_bytes: 1, target_bytes: 10, ...extra });
      const item = extra => ({ id: 'durl-song', item_incarnation_id: 'durl-incarnation', display_title: 'Extraction fixture',
        title: 'Extraction fixture', requester: 'Alice', cache_progress: 0, cache_message: '', cache_download_tracks: [], ...extra });
      const steps = [
        item({ cache_status: 'queued' }),
        item({ cache_status: 'downloading', cache_progress: 10, cache_message: 'P2 [durl_extract]',
          cache_download_tracks: [track('video', { order: 0 }), track('audio-p2', { order: 1, label: '音轨P2', audio_extraction_page: 2 })] }),
        item({ cache_status: 'downloading', cache_progress: 60, cache_message: 'P2 [durl_extract]',
          cache_download_tracks: [track('video', { order: 0, current_bytes: 6 }), track('audio-p2', { order: 1, label: '音轨P2', audio_extraction_page: 2, current_bytes: 6 })] }),
        item({ cache_status: 'ready', cache_progress: 100, cache_message: '缓存完成' }),
      ];
      const accepted = [];
      let detail = '';
      for (const [index, entry] of steps.entries()) {
        const next = { ...structuredClone(base), state_revision: base.state_revision + index + 1,
          revision: base.revision + index + 1, playlist: [entry] };
        accepted.push(role === 'host' ? acceptHostStateSnapshot(next) : applyStateSnapshot(next));
        if (typeof render === 'function') render();
        await new Promise(requestAnimationFrame);
        record();
        if (index === 1) detail = role === 'host' ? cacheTrackDetailTextForItem(entry) : localizedCacheMessage(entry.cache_message);
      }
      await new Promise(resolve => setTimeout(resolve, 300));
      record();
      return { accepted, shown, detail, leaked: shown.filter(text => Object.values(phrases).some(phrase => text.toLowerCase().includes(phrase))) };
    }, { role, phrases });
    assert.deepEqual(result.accepted, [true, true, true, true], 'the real snapshot path accepts every first-cache step');
    assert.ok(Object.values(phrases).some(phrase => result.detail.toLowerCase().includes(phrase)), 'extraction status still reaches the cache detail');
    assert.deepEqual(result.leaked, [], 'no toast repeats the routine extraction explanation');
  });
}
