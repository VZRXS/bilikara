// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Shared catalog upload switch and its one-time notice, against the real Host
// setting. Only failures are injected; every outside address is blocked.
import assert from 'node:assert/strict';
import {describe, test} from 'node:test';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {chromium, webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';

const binary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
const shots = process.env.BILIKARA_TEST_SCREENSHOTS;
const endpoint = '/api/catalog/upload';
const NOTICE = '#catalog-upload-notice', TOGGLE = '#catalog-upload-toggle';
const choice = name => `[data-catalog-upload-choice="${name}"]`;

async function open(t, {platform, engine = chromium, ...options} = {}) {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-catalog-upload-'));
  const run = {posts: [], gets: 0};
  let browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await run.host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); } }
  });
  run.start = async () => { run.host = await RunningHost.start(binary, home, [home, path.join(root, 'static')], {...isolatedEnvironment(home), BILIKARA_ADMIN_SECRET: 'fixture'}, true); };
  await run.start();
  // The notice is answered once per device; ask this Host again.
  run.reset = async () => { await run.context.close(); run.context = null; await run.host.close(); rmSync(path.join(home, 'catalog-upload.json')); await run.start(); };
  browser = await engine.launch(engine === chromium ? {executablePath: process.env.BILIKARA_BROWSER_EXECUTABLE} : {});
  run.visit = async (route = '') => {
    const {host} = run;
    await run.context?.close();
    run.context = await browser.newContext({viewport: {width: 1280, height: 800}, reducedMotion: 'reduce', locale: 'zh-CN', ...options});
    await run.context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    await run.context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
    await run.context.route('**/*', async request => {
      const url = new URL(request.request().url());
      if (url.origin !== host.base) return request.abort();
      if (!platform || url.pathname !== '/') return request.continue();
      const response = await request.fetch();
      return request.fulfill({response, body: (await response.text()).replace('data-host-platform="android"', `data-host-platform="${platform}"`)});
    });
    const page = run.page = await run.context.newPage();
    page.on('pageerror', error => assert.fail(error.message));
    page.on('request', request => {
      if (new URL(request.url()).pathname !== endpoint) return;
      if (request.method() === 'POST') run.posts.push(request.postDataJSON()); else run.gets++;
    });
    await page.goto(host.base + route);
    return page;
  };
  run.saved = () => run.host.api(endpoint);
  return run;
}
const fail = page => page.route('**' + endpoint, route => route.request().method() === 'POST'
  ? route.fulfill({status: 503, json: {ok: false, code: 'catalog_upload_storage', error: '无法保存歌库上传设置'}}) : route.continue());
const settle = page => page.evaluate(async () => {
  await document.fonts.ready;
  // Theme changes fade button colors; measure the finished state.
  await Promise.all(document.querySelector('#app-shell')?.getAnimations({subtree: true}).filter(item => item instanceof CSSTransition).map(item => item.finished.catch(() => {})) ?? []);
  await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
});
// Reading back is asynchronous: let the page finish its own request first.
const known = page => page.waitForFunction(selector => !document.querySelector(selector).disabled, TOGGLE);
// The full text and its answers are one step behind the line.
async function view(page) {
  await page.locator(NOTICE).waitFor();
  if (await page.locator('#catalog-upload-notice-text').isVisible()) return;
  await page.locator('#catalog-upload-notice-more').click();
  await page.locator('#catalog-upload-notice-text').waitFor();
}
async function shot(page, name) {
  if (!shots) return;
  mkdirSync(shots, {recursive: true});
  await page.screenshot({path: path.join(shots, name + '.png')});
}

function measure(page) {
  return page.evaluate(([noticeId]) => {
    const visible = node => node && node.getClientRects().length && getComputedStyle(node).visibility !== 'hidden';
    const notice = document.querySelector(noticeId), box = document.querySelector('#catalog-upload-notice-panel').getBoundingClientRect();
    const covered = ['.topbar', '.android-host-dock'].filter(selector => {
      const node = document.querySelector(selector);
      if (!visible(node)) return false;
      const other = node.getBoundingClientRect();
      return Math.min(box.bottom, other.bottom) - Math.max(box.top, other.top) > .5 && Math.min(box.right, other.right) - Math.max(box.left, other.left) > .5;
    });
    const buttons = [...notice.querySelectorAll('button')].filter(node => node.getClientRects().length);
    const probe = Object.assign(document.createElement('canvas'), {width: 1, height: 1}).getContext('2d', {willReadFrequently: true});
    const luminance = values => values.slice(0, 3).map(v => v / 255).reduce((sum, v, i) => sum + [.2126, .7152, .0722][i] * (v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4), 0);
    const contrast = node => {
      probe.fillStyle = document.documentElement.dataset.theme === 'light' ? '#fff' : '#111'; probe.fillRect(0, 0, 1, 1);
      const layers = [];
      for (let n = node; n; n = n.parentElement) layers.unshift(getComputedStyle(n).backgroundColor);
      for (const color of layers) { probe.fillStyle = color; probe.fillRect(0, 0, 1, 1); }
      const back = luminance([...probe.getImageData(0, 0, 1, 1).data]);
      probe.fillStyle = getComputedStyle(node).color; probe.fillRect(0, 0, 1, 1);
      const [high, low] = [back, luminance([...probe.getImageData(0, 0, 1, 1).data])].sort((a, b) => b - a);
      return (high + .05) / (low + .05);
    };
    return {
      covered, text: notice.textContent, height: box.height,
      inside: box.left >= 0 && box.right <= innerWidth && box.top >= 0 && box.bottom <= innerHeight,
      clipped: [...notice.querySelectorAll('p, button')].filter(node => node.scrollWidth > node.clientWidth + 1).map(node => node.outerHTML.slice(0, 80)),
      reachable: buttons.every(button => {
        const b = button.getBoundingClientRect();
        return button.contains(document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2));
      }),
      overflow: Math.max(document.documentElement.scrollWidth - innerWidth, document.documentElement.scrollHeight - innerHeight),
      body: document.querySelector('.shell-body').getBoundingClientRect().height,
      contrast: Math.min(...[...notice.querySelectorAll('p, button')].map(contrast)),
      colors: [...notice.querySelectorAll('p, button')].map(node => [node.className, contrast(node).toFixed(2), getComputedStyle(node).color, getComputedStyle(node).backgroundColor]),
    };
  }, [NOTICE]);
}

describe('shared catalog uploads', {concurrency: 4}, () => {
test('the notice keeps clear of playback and requests in every language, width and theme', {timeout: 120000}, async t => {
  const run = await open(t), page = await run.visit();
  await page.locator(NOTICE).waitFor();
  assert.deepEqual(await run.saved(), {enabled: true, informed: false}, 'uploads start on and unannounced');
  const more = page.locator('#catalog-upload-notice-more');
  // Phones start with one line under the wordmark.
  for (const [width, height] of [[320, 568], [360, 740], [320, 390], [844, 390], [700, 700]]) {
    await page.setViewportSize({width, height});
    for (const language of ['zh', 'en', 'ja']) {
      await page.evaluate(language => setLanguage(language), language);
      await settle(page);
      const label = `${width}x${height} ${language}`;
      assert.equal(await page.locator('#catalog-upload-notice-text').isVisible(), false, label);
      assert.ok(await more.isVisible());
      const seen = await page.evaluate(async () => {
        const box = selector => { const r = document.querySelector(selector).getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom]; };
        const page = () => ['.host-brand h1', '.top-controls', '.shell-body', '#player-frame', '#stage-invite-qr-image', '#stage-control-tray', '#player-fullscreen-button'].map(box);
        const notice = document.querySelector('#catalog-upload-notice'), line = box('#catalog-upload-notice-title'), more = box('#catalog-upload-notice-more');
        const frames = async () => { for (let frame = 0; frame < 4; frame++) await new Promise(requestAnimationFrame); };
        const under = [1, 20, 40].map(down => document.elementFromPoint((more[0] + more[2]) / 2, more[1] + down)?.id);
        const shown = page();
        notice.hidden = true; await frames();
        const alone = page();
        notice.hidden = false; await frames();
        return {shown, alone, line, more, under, clipped: notice.querySelector('p').scrollWidth > notice.querySelector('p').clientWidth + 1,
          met: [line, more].flatMap(part => [...alone, part === line ? more : line].filter(b => Math.min(b[2], part[2]) > Math.max(b[0], part[0]) && Math.min(b[3], part[3]) - Math.max(b[1], part[1]) > .5))};
      });
      assert.deepEqual(seen.shown, seen.alone, `${label}: the line takes nothing from the page`);
      assert.deepEqual([seen.met, seen.clipped, seen.under], [[], false, Array(3).fill('catalog-upload-notice-more')], `${label} ${JSON.stringify(seen)}`);
      for (const part of [seen.line, seen.more]) assert.ok(part[0] >= 0 && part[1] >= 0 && part[2] <= width, label);
      await shot(page, `upload-notice-line-${width}x${height}-${language}`);
    }
  }
  // One line is not the notice: answering or switching now records no reading.
  await page.evaluate(() => document.querySelector('[data-catalog-upload-choice="keep"]').click());
  assert.deepEqual(run.posts, []);
  await more.focus();
  await page.keyboard.press('Enter');
  // The focus stays on View, so a held key cannot answer; Tab leads to the answers.
  assert.deepEqual(await page.evaluate(() => [document.activeElement.id, document.activeElement.getAttribute('aria-expanded')]), ['catalog-upload-notice-more', 'true']);
  await page.keyboard.press('Tab');
  assert.equal(await page.evaluate(() => document.activeElement.dataset.catalogUploadChoice), 'off');
  // Neither answer is emphasized: only keyboard focus draws a line.
  await more.focus();
  for (const [width, height] of [[360, 740], [700, 700], [1440, 900]]) {
    await page.setViewportSize({width, height});
    for (const language of ['zh', 'en', 'ja']) for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(([language, theme]) => { setLanguage(language); applyTheme(theme); }, [language, theme]);
      await settle(page);
      const looks = await page.locator('[data-catalog-upload-choice]').evaluateAll(nodes => nodes.map(node => {
        const style = getComputedStyle(node);
        return ['color', 'backgroundColor', 'backgroundImage', 'borderTopColor', 'borderTopWidth', 'boxShadow', 'outlineStyle', 'fontWeight', 'fontSize', 'opacity'].map(key => style[key]).join('|');
      }));
      assert.equal(looks.length, 2);
      const shapes = await page.locator('#catalog-upload-notice button').evaluateAll(nodes => nodes.map(node => {
        const style = getComputedStyle(node);
        const edge = parseFloat(style.borderTopWidth) > 0 && !/^(transparent|rgba\(.*, 0\))$/.test(style.borderTopColor);
        return [style.height, style.borderTopLeftRadius, style.fontSize, style.fontWeight, edge];
      }));
      const action = ['44px', '14px', '16px', '400', false];
      const viewButton = ['32px', '999px', '12px', '700', false];
      assert.deepEqual(shapes, [viewButton, action, action], `${width} ${language} ${theme}: View belongs to the row, both choices to the panel`);
      const labels = await page.locator('[data-catalog-upload-choice]').evaluateAll(nodes =>
        nodes.map(button => [...button.children].map(span => getComputedStyle(span).visibility)));
      assert.deepEqual(labels, [['visible', 'hidden'], ['visible', 'hidden']], 'both actions hide Saving while idle');
      assert.equal(looks[0], looks[1], `${width} ${language} ${theme}: both answers look the same`);
      const label = `${width} ${language} ${theme}`, seen = await measure(page);
      assert.deepEqual([seen.covered, seen.clipped], [[], []], label);
      assert.ok(seen.inside && seen.reachable && seen.overflow <= 0, `${label} ${JSON.stringify(seen)}`);
      assert.ok(seen.body >= 360, `${label} leaves ${seen.body}px for the workspace`);
      assert.ok(seen.contrast >= 4.5, `${label} contrast ${JSON.stringify(seen.colors)}`);
      assert.match(seen.text, {zh: /共享曲库.*UP 主/s, en: /shared catalog.*uploader/is, ja: /共有曲庫.*投稿者/s}[language]);
      if (theme === 'light' || language === 'en') await shot(page, `upload-notice-${width}-${language}-${theme}`);
    }
  }
  // On phones only Playback carries it, so Request and Queue keep their space.
  await page.setViewportSize({width: 360, height: 740});
  await page.keyboard.press('Escape');
  for (const [name, shown] of [['request', false], ['queue', false], ['playback', true]]) {
    await page.locator(`[data-android-page="${name}"]`).click();
    await settle(page);
    assert.equal(await page.locator(NOTICE).isVisible(), shown, name);
  }
  await page.setViewportSize({width: 1280, height: 800});
  // The request form works while the notice waits, and nothing was recorded.
  await page.evaluate(() => activateHostWorkspace('request'));
  await page.locator('#url-input:visible, #add-form input:visible').first().fill('BV1xx411c7mD');
  await page.locator(NOTICE).waitFor();
  assert.deepEqual([run.posts, await run.saved()], [[], {enabled: true, informed: false}]);
});

test('the desktop page is laid out and answers clicks alike with and without the notice', {timeout: 120000}, async t => {
  const run = await open(t, {platform: 'desktop'}), page = await run.visit();
  await page.locator(NOTICE).waitFor();
  const look = shown => page.evaluate(async shown => {
    const notice = document.querySelector('#catalog-upload-notice');
    if (shown !== undefined) {
      notice.hidden = !shown;
      elements.appShell.classList.toggle('has-catalog-upload-notice', shown);
    }
    for (let frame = 0; frame < 4; frame++) await new Promise(requestAnimationFrame);
    const box = node => { const r = node?.getBoundingClientRect(); return r?.width && r.height ? [r.left, r.top, r.right, r.bottom].map(Math.round) : null; };
    const boxes = {frame: elements.playerFrame, tray: elements.stageControlTray, entry: elements.stageControlsToggle, qr: elements.stageInviteQrImage.parentElement,
      actions: document.querySelector('.top-controls'), brand: document.querySelector('.host-brand'), caption: document.querySelector('#window-controls'),
      workspace: elements.hostWorkspaceRegion, fullscreen: elements.playerFullscreenButton};
    const controls = [...elements.appShell.querySelectorAll('button, input, select, a[href]')].filter(node => !notice.contains(node)).map((node, index) => {
      const r = node.getBoundingClientRect(), hit = r.width && r.height && document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return `${node.id || index} ${box(node)} ${Boolean(hit && node.contains(hit))}`;
    });
    return {columns: document.documentElement.dataset.hostColumns, controls: elements.appShell.dataset.stageControlsLayout, trayOpen: state.stageControlTrayOpen, hits: controls,
      ...Object.fromEntries(Object.entries(boxes).map(([name, node]) => [name, box(node)]))};
  }, shown);
  const place = () => page.evaluate(() => {
    const box = node => { const r = node.getBoundingClientRect(); return r.width ? [r.left, r.top, r.right, r.bottom].map(Math.round) : null; };
    const hits = node => { const r = node.getBoundingClientRect(); return node.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); };
    const title = document.querySelector('#catalog-upload-notice-title'), more = document.querySelector('#catalog-upload-notice-more'), panel = document.querySelector('#catalog-upload-notice-panel');
    return {title: box(title), more: box(more), panel: box(panel), toolbar: box(elements.topbar), dragged: document.elementFromPoint(title.getBoundingClientRect().left + 20, title.getBoundingClientRect().top + 8).id,
      clipped: [title, more, ...panel.querySelectorAll('p, button')].some(node => node.scrollWidth > node.clientWidth + 1), scrolls: panel.scrollHeight > panel.clientHeight + 1,
      view: hits(more), answers: [...panel.querySelectorAll('button')].every(hits)};
  });
  const meet = (a, b) => Boolean(a && b) && Math.min(a[2], b[2]) > Math.max(a[0], b[0]) && Math.min(a[3], b[3]) > Math.max(a[1], b[1]);
  const more = page.locator('#catalog-upload-notice-more');
  for (const caption of ['', 'windows']) {
    await page.evaluate(caption => {
      if (caption) document.body.dataset.tauriPlatform = caption;
      document.querySelector('#window-controls').hidden = !caption;
    }, caption);
    // 984px is about the narrowest window with two columns, 700px the narrowest window.
    for (const [width, height] of [[1280, 720], [1366, 768], [1440, 900], [1920, 1080], [1024, 768], [984, 600], [900, 700], [700, 600]]) {
      await page.setViewportSize({width, height});
      for (const language of ['zh', 'en', 'ja']) {
        await page.evaluate(language => setLanguage(language), language);
        await settle(page);
        const label = `${caption || 'plain'} ${width}x${height} ${language}`;
        const without = await look(false), line = await look(true), at = await place();
        assert.deepEqual(line, without, `${label}: the line takes nothing and covers no control`);
        assert.equal(line.columns, width >= 984 ? 'two' : 'compact', label);
        assert.deepEqual([at.panel, at.clipped, at.view], [null, false, true], label);
        // The words leave the Windows caption row draggable.
        if (caption) assert.equal(at.dragged, 'window-drag-region', label);
        for (const part of [at.title, at.more]) {
          assert.ok(part && part[0] >= 0 && part[1] >= 0 && part[2] <= width, `${label} ${JSON.stringify(at)}`);
          assert.deepEqual(['frame', 'tray', 'entry', 'actions', 'brand', 'caption', 'workspace', 'fullscreen'].filter(name => meet(part, line[name])), [], label);
        }
        // Hovered, too, View stays inside the window and off the row that drags it.
        await more.hover();
        const [button, drag] = await page.evaluate(() => ['#catalog-upload-notice-more', '#window-drag-region'].map(id => { const r = document.querySelector(id).getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom]; }));
        assert.ok(button[1] >= 0 && !meet(button, drag), `${label} ${button} | ${drag}`);
        await shot(page, `upload-stage-line-${caption || 'plain'}-${width}-${language}`);
        await more.click();
        const {hits, ...opened} = await look(), {hits: _, ...bare} = without, menu = await place();
        assert.deepEqual(opened, bare, `${label}: neither does the full text`);
        assert.ok(menu.panel[1] >= menu.toolbar[3] && menu.panel[0] >= 0 && menu.panel[2] <= width && menu.panel[3] <= height, `${label} ${JSON.stringify(menu)}`);
        assert.deepEqual([menu.clipped, menu.scrolls, menu.answers], [false, false, true], `${label} ${JSON.stringify(menu)}`);
        await shot(page, `upload-stage-open-${caption || 'plain'}-${width}-${language}`);
        await more.click();
        assert.equal(await page.locator('#catalog-upload-notice-panel').isVisible(), false, label);
      }
    }
  }
});

for (const engine of [chromium, webkit]) test(`${engine.name()} a narrow desktop page keeps its width and shows the whole line`, {timeout: 120000}, async t => {
  const run = await open(t, {platform: 'desktop', engine}), page = await run.visit();
  await page.locator(NOTICE).waitFor();
  const look = shown => page.evaluate(async shown => {
    const notice = document.querySelector('#catalog-upload-notice');
    notice.hidden = !shown;
    elements.appShell.classList.toggle('has-catalog-upload-notice', shown);
    for (let frame = 0; frame < 4; frame++) await new Promise(requestAnimationFrame);
    const box = node => { const r = node.getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom].map(value => Math.round(value * 10) / 10); };
    return {right: Math.max(elements.topbar.getBoundingClientRect().right, document.documentElement.scrollWidth),
      boxes: ['.host-brand h1', '#project-link', '.top-controls', '.shell-body', '#player-frame', '#work-rail-settings'].map(id => box(document.querySelector(id))),
      hits: [...elements.appShell.querySelectorAll('button, input, select, a[href]')].filter(node => !notice.contains(node) && node.getClientRects().length).map((node, index) => {
        const r = node.getBoundingClientRect();
        return `${node.id || index} ${box(node)} ${node.contains(document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2))}`;
      })};
  }, shown);
  const line = () => page.evaluate(() => {
    const title = document.querySelector('#catalog-upload-notice-title'), more = document.querySelector('#catalog-upload-notice-more');
    // The drawn words, not their boxes.
    const words = node => { const range = document.createRange(); range.selectNodeContents(node); return [...range.getClientRects()].map(r => [r.left, r.top, r.right, r.bottom]); };
    const box = node => { const r = node.getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom]; };
    const lines = words(title), own = box(more), middle = [(own[0] + own[2]) / 2, (own[1] + own[3]) / 2];
    // How tall the area is that answers around the middle of View.
    let tall = 0;
    for (let y = Math.max(0, Math.floor(middle[1]) - 30); y < middle[1] + 30; y++) if (more.contains(document.elementFromPoint(middle[0], y))) tall++;
    return {lines, rows: new Set(lines.map(row => Math.round(row[1]))).size, more: own, tall, clipped: [title, more].some(node => node.scrollWidth > node.clientWidth + 1),
      others: ['.host-brand h1', '#project-link', ...[...document.querySelectorAll('.top-controls button')].filter(node => node.getClientRects().length).map(node => '#' + node.id)].map(id => [id, box(document.querySelector(id))])};
  });
  const more = page.locator('#catalog-upload-notice-more');
  for (const width of [320, 360, 434, 449, 450, 559, 560, 700]) {
    await page.setViewportSize({width, height: 900});
    for (const language of ['zh', 'en', 'ja']) {
      await page.evaluate(language => setLanguage(language), language);
      await settle(page);
      const label = `${width} ${language}`, without = await look(false), shown = await look(true), at = await line();
      assert.deepEqual(shown, without, `${label}: the notice widens and covers nothing`);
      assert.deepEqual([at.clipped, at.rows <= 2], [false, true], `${label} ${JSON.stringify(at)}`);
      for (const part of [...at.lines, at.more]) {
        assert.ok(part[0] >= 0 && part[1] >= 0 && part[2] <= width && part[3] <= 64, `${label} ${JSON.stringify(at)}`);
        // Text boxes have room above their letters: 2px is not touching.
        for (const [id, other] of at.others) assert.equal(Math.min(part[2], other[2]) > Math.max(part[0], other[0]) && Math.min(part[3], other[3]) - Math.max(part[1], other[1]) > 2, false, `${label}: ${id} ${JSON.stringify(at)}`);
      }
      assert.ok(at.tall >= 24, `${label}: View answers over ${at.tall}px`);
      await shot(page, `upload-narrow-${engine.name()}-${width}-${language}`);
      await more.click();
      await settle(page);
      const seen = await measure(page);
      assert.deepEqual([seen.clipped, seen.inside, seen.reachable], [[], true, true], `${label} ${JSON.stringify(seen)}`);
      const top = await page.locator('#catalog-upload-notice-panel').evaluate(node => node.getBoundingClientRect().top);
      assert.ok(at.lines.every(row => row[3] <= top + .5), `${label}: the opened text leaves the line readable`);
      await shot(page, `upload-narrow-open-${engine.name()}-${width}-${language}`);
      await more.click();
      await page.locator('#work-rail-settings').click();
      await page.locator(TOGGLE).waitFor({state: 'attached'});
      assert.equal(await page.evaluate(() => state.uploadNoticeOpen), false, label);
      await page.evaluate(() => activateHostWorkspace('request'));
    }
  }
});

const opened = page => page.evaluate(() => [state.uploadNoticeOpen, document.querySelector('#catalog-upload-notice-panel').getClientRects().length > 0,
  document.querySelector('#catalog-upload-notice-more').getAttribute('aria-expanded') === 'true']);
const OPEN = [true, true, true], CLOSED = [false, false, false];

test('the opened notice is one of the toolbar menus', {timeout: 120000}, async t => {
  const run = await open(t, {platform: 'desktop'}), page = await run.visit();
  await page.locator(NOTICE).waitFor();
  await page.waitForFunction(() => state.hasValidStateResponse);
  const more = page.locator('#catalog-upload-notice-more'), focused = () => page.evaluate(() => document.activeElement.id);
  const reopen = async () => {
    assert.deepEqual(await opened(page), CLOSED);
    await more.click();
    await settle(page);
    assert.deepEqual(await opened(page), OPEN);
  };
  // Real player nodes: nothing below may remount them.
  await page.route(/\/(media\/fixture|api\/player)\//, () => {});
  await page.evaluate(() => {
    fetchState = async () => {}; state.eventSource?.close();
    window.fixture = output => {
      const snapshot = structuredClone(state.data);
      snapshot.revision += 1000; snapshot.state_revision += 1000;
      if (!snapshot.current_item) snapshot.playback_generation += 1;
      snapshot.playback_program = {item_id: 'fixture', item_incarnation_id: 'one', selected_audio_variant_id: 'a', artifact_set_id: 'set'};
      snapshot.current_item = {id: 'fixture', play_id: 'fixture', item_incarnation_id: 'one', artifact_set_id: 'set', selected_audio_variant_id: 'a', bvid: 'BV1xx411c7mD',
        display_title: 'Fixture', cache_status: 'ready', duration_seconds: 120, selected_pages: [1], selected_durations: [120],
        video_media_url: '/media/fixture/video.mp4', audio_variants: [{id: 'a', label: 'P1', page: 1, audio_url: '/media/fixture/audio.m4a'}]};
      snapshot.media_output = {...snapshot.media_output, ...output};
      if (!acceptHostStateSnapshot(snapshot)) throw new Error('fixture snapshot was rejected');
      render();
    };
    fixture({});
  });
  await page.waitForFunction(() => document.querySelectorAll('#player-frame :is(video, audio)').length > 1);
  await page.evaluate(() => { window.keptMedia = [...document.querySelectorAll('#player-frame :is(video, audio)')]; });

  // The two windows whose controls the text once covered.
  await page.setViewportSize({width: 700, height: 600});
  await reopen();
  await page.locator('#stage-controls-toggle').click();
  await page.locator('#stage-control-tray.is-open').waitFor();
  assert.deepEqual(await opened(page), CLOSED, 'the playback controls replace it');
  await page.locator('#stage-controls-close').click();
  assert.equal(await page.evaluate(() => state.stageControlTrayOpen), false);
  await page.evaluate(() => { window.keptMedia.push(...document.querySelectorAll('#stage-control-tray :is(video, audio)')); });

  await page.setViewportSize({width: 1024, height: 768});
  await page.evaluate(() => {
    setLanguage('en');
    window.localMedia = keptMedia.splice(0);
    fixture({target: 'purek', requested_target: 'purek', authorized: true, can_manage: true, status: 'streaming'});
  });
  await settle(page);
  for (const selector of ['#player-fullscreen-button', ...await page.evaluate(() => [...elements.playerPanel.querySelectorAll('.panel-head :is(button, input)')]
    .filter(node => node.getClientRects().length && node.id && !node.disabled && node.id !== 'player-fullscreen-button').map(node => '#' + node.id))]) {
    await reopen();
    // Reached by keyboard, no control stays behind the text.
    await page.locator(selector).focus();
    assert.deepEqual([await focused(), await opened(page)], [selector.slice(1), CLOSED], selector);
    assert.equal(await page.locator(selector).evaluate(node => { const r = node.getBoundingClientRect(); return (node.closest('label') || node).contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); }), true, selector);
  }
  await page.evaluate(() => { setLanguage('zh'); fixture({target: 'local', requested_target: 'local', authorized: false, status: 'local'}); });
  await page.waitForFunction(() => document.querySelectorAll('#player-frame :is(video, audio)').length > 1);
  await page.setViewportSize({width: 1280, height: 800});
  await settle(page);
  await page.evaluate(() => { window.keptMedia = [...document.querySelectorAll('#player-frame :is(video, audio)')]; });

  // Escape and a click on plain page close it and lead back to View.
  await reopen();
  await page.locator(choice('off')).focus();
  await page.keyboard.press('Escape');
  assert.deepEqual([await focused(), await opened(page), await page.locator(NOTICE).isVisible()], ['catalog-upload-notice-more', CLOSED, true]);
  await reopen();
  await page.mouse.click(640, 798);
  assert.deepEqual([await focused(), await opened(page)], ['catalog-upload-notice-more', CLOSED]);
  // A press that ends on an answer without starting there chooses nothing.
  await reopen();
  await page.mouse.move(640, 798);
  await page.mouse.down();
  await page.locator(choice('off')).hover();
  await page.mouse.up();
  // Neither do the press that opens it, twice, or a held key.
  if ((await opened(page))[0]) await page.keyboard.press('Escape');
  await more.dblclick();
  assert.deepEqual(await opened(page), CLOSED);
  await more.focus();
  for (let repeat = 0; repeat < 5; repeat++) await page.keyboard.down('Enter');
  await page.keyboard.up('Enter');
  if ((await opened(page))[0]) await page.keyboard.press('Escape');
  await page.evaluate(() => document.querySelectorAll('[data-catalog-upload-choice]').forEach(node => node.click()));

  // Toolbar menus replace each other in both directions.
  for (const [trigger, shown] of [['#cache-settings-toggle', () => state.cacheSettingsOpen], ['#presentation-settings-toggle', () => state.presentationSettingsOpen], ['#remote-mini-trigger', () => state.remoteQrPinned]]) {
    await reopen();
    await page.locator(trigger).click();
    assert.deepEqual([await page.evaluate(shown), await opened(page)], [true, CLOSED], trigger);
    await more.click();
    await settle(page);
    assert.deepEqual([await page.evaluate(shown), await opened(page)], [false, OPEN], trigger);
    await page.keyboard.press('Escape');
  }
  // The phone access preview is not pinned, but it covers as much: whichever
  // of the two appears closes the other.
  const trigger = page.locator('#remote-mini-trigger');
  const preview = () => page.evaluate(() => [elements.remoteMiniPopover.matches(':popover-open'), getComputedStyle(elements.remoteMiniPopover).visibility === 'visible']);
  const covered = () => page.evaluate(() => [...document.querySelectorAll('#catalog-upload-notice-panel :is(p, button)')].filter(node => {
    const r = node.getBoundingClientRect();
    return [.05, .5, .95].some(x => !document.elementFromPoint(r.left + r.width * x, r.top + r.height / 2)?.closest('#catalog-upload-notice-panel'));
  }).map(node => node.id || node.dataset.catalogUploadChoice));
  for (const [width, height] of [[700, 600], [1024, 768], [1440, 900]]) {
    await page.setViewportSize({width, height});
    for (const language of ['en', 'zh', 'ja']) {
      const place = `${language} ${width}x${height}`;
      await page.evaluate(value => setLanguage(value), language);
      await trigger.hover();
      await settle(page);
      assert.deepEqual(await preview(), [true, true], `${place} the preview works while the text is closed`);
      await reopen();
      assert.deepEqual([await preview(), await covered()], [[false, false], []], `${place} opening the text ends the preview`);
      await trigger.hover();
      await settle(page);
      assert.deepEqual([await preview(), await opened(page), await focused()], [[true, true], CLOSED, 'catalog-upload-notice-more'], `${place} hovering replaces the text`);
      await page.mouse.move(width / 2, height - 2);
    }
  }
  // The focus is not lost with the answer it was on.
  await reopen();
  await page.locator(choice('keep')).focus();
  await trigger.hover();
  await settle(page);
  assert.deepEqual([await opened(page), await preview(), await focused()], [CLOSED, [true, true], 'catalog-upload-notice-more']);
  await page.mouse.move(640, 798);
  await reopen();
  await trigger.focus();
  await settle(page);
  assert.deepEqual([await opened(page), await preview(), await focused()], [CLOSED, [true, true], 'remote-mini-trigger'], 'keyboard focus moves on to phone access');
  await more.click();
  await settle(page);
  await trigger.hover();
  await trigger.click();
  assert.deepEqual([await opened(page), await page.evaluate(() => state.remoteQrPinned)], [CLOSED, true], 'a click still changes menus');
  await page.keyboard.press('Escape');
  await page.mouse.move(640, 798);
  await page.evaluate(() => setLanguage('zh'));
  await page.setViewportSize({width: 1280, height: 800});
  await settle(page);
  // Layers that open without a click or a focus change, too.
  const layers = {
    'casting panel': [() => document.querySelector('#cast-modal').classList.remove('hidden'), () => document.querySelector('#cast-modal').classList.add('hidden')],
    dialog: [() => document.body.append(Object.assign(document.createElement('dialog'), {id: 'fixture-dialog', open: true})), () => document.querySelector('#fixture-dialog').remove()],
    'phone access': [() => setRemoteQrPinned(true), () => setRemoteQrPinned(false)],
    fullscreen: [() => document.body.classList.add('is-tauri-fullscreen-active'), () => document.body.classList.remove('is-tauri-fullscreen-active')],
  };
  for (const [name, [show, hide]] of Object.entries(layers)) {
    await reopen();
    await page.evaluate(show);
    await page.waitForFunction(() => !state.uploadNoticeOpen, null, {timeout: 5000}).catch(() => assert.fail(`${name} leaves the text open`));
    await page.evaluate(hide);
  }
  assert.deepEqual([run.posts, await run.saved()], [[], {enabled: true, informed: false}], 'closing never answers');

  // Answering by a click on the visible button keeps the players.
  await reopen();
  await page.locator(choice('keep')).click();
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  assert.equal(await page.evaluate(() => keptMedia.length > 1 && keptMedia.every(node => node.isConnected)), true);
  assert.deepEqual(run.posts, [{informed: true}]);
});

test('the opened notice stays in view when the language, window or orientation changes', {timeout: 60000}, async t => {
  const run = await open(t), page = await run.visit();
  await view(page);
  await page.locator(choice('keep')).focus();
  for (const [width, height] of [[360, 740], [740, 360], [320, 568], [1280, 800], [700, 600], [1024, 768], [844, 390]]) {
    await page.setViewportSize({width, height});
    for (const language of ['zh', 'en', 'ja']) {
      await page.evaluate(language => setLanguage(language), language);
      await settle(page); await settle(page);
      const label = `${width}x${height} ${language}`, seen = await measure(page);
      assert.deepEqual([await opened(page), await page.evaluate(() => document.activeElement.dataset.catalogUploadChoice)], [OPEN, 'keep'], label);
      assert.deepEqual([seen.covered, seen.clipped, seen.inside, seen.reachable], [[], [], true, true], `${label} ${JSON.stringify(seen)}`);
      await shot(page, `upload-menu-${width}x${height}-${language}`);
    }
  }
});

test('keeping or stopping uploads is remembered and shown in Settings', {timeout: 120000}, async t => {
  const run = await open(t);
  let page = await run.visit();
  await view(page);
  await page.locator(choice('keep')).focus();
  await page.keyboard.press('Enter');
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  assert.deepEqual([run.posts.splice(0), await run.saved()], [[{informed: true}], {enabled: true, informed: true}]);
  page = await run.visit();
  await known(page);
  assert.equal(await page.locator(NOTICE).isVisible(), false, 'an answered notice stays away');

  await page.evaluate(() => activateHostWorkspace('settings'));
  const toggle = page.locator(TOGGLE);
  assert.equal(await toggle.isChecked(), true);
  assert.deepEqual(await toggle.evaluate(node => {
    const track = node.nextElementSibling, thumb = track.firstElementChild;
    return [track, thumb].map(part => [getComputedStyle(part).width, getComputedStyle(part).height]);
  }), [['48px', '30px'], ['24px', '24px']], 'use the shared settings switch');
  await toggle.focus();
  await page.keyboard.press('Space');
  await page.waitForFunction(selector => { const node = document.querySelector(selector); return !node.disabled && !node.checked; }, TOGGLE);
  assert.equal(await toggle.evaluate(node => document.activeElement === node), true, 'saving returns focus to the switch');
  assert.deepEqual([run.posts.splice(0), await run.saved()], [[{enabled: false}], {enabled: false, informed: true}]);

  // Only starting the monthly upload is refused, with a reason. The
  // fixture secret is compared locally.
  const refused = await page.evaluate(async () => {
    try { await apiPost('/api/admin-maintenance/trigger', {job: 'monthly-d1-refresh', BILIKARA_ADMIN_SECRET: 'fixture', requested_by: 'fixture'}); return ''; }
    catch (error) { return error.message; }
  });
  assert.match(refused, /共享曲库上传已关闭/);

  await run.context.close(); run.context = null;
  await run.host.close();
  await run.start();
  assert.deepEqual(await run.saved(), {enabled: false, informed: true}, 'the choice survives a restart');
  page = await run.visit();
  await known(page);
  assert.equal(await page.locator(TOGGLE).isChecked(), false);
  await page.evaluate(() => activateHostWorkspace('settings'));
  for (const [width, height] of [[360, 740], [700, 700], [1440, 900]]) {
    await page.setViewportSize({width, height});
    await page.evaluate(width => { if (width === 360) document.querySelector('[data-android-page="my"]')?.click(); activateHostWorkspace('settings'); }, width);
    for (const language of ['zh', 'en', 'ja']) for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(([language, theme]) => { setLanguage(language); applyTheme(theme); document.querySelector('#catalog-upload-settings').scrollIntoView({block: 'center'}); }, [language, theme]);
      await settle(page);
      const seen = await page.evaluate(() => {
        const group = document.querySelector('#catalog-upload-settings'), card = group.querySelector('.settings-section-card');
        const box = group.getBoundingClientRect(), track = group.querySelector('.cache-preview-switch').getBoundingClientRect(), label = group.querySelector('label > span').getBoundingClientRect();
        return {shown: box.height > 0, inside: box.left >= 0 && box.right <= innerWidth, clipped: card.scrollWidth > card.clientWidth + 1, apart: label.right <= track.left, track: [track.width, track.height], text: group.textContent};
      });
      const label = `${width} ${language} ${theme} ${JSON.stringify(seen)}`;
      assert.ok(seen.shown && seen.inside && !seen.clipped && seen.apart, label);
      assert.deepEqual(seen.track, [48, 30]);
      assert.match(seen.text, {zh: /仍可浏览.*不影响账号同步/, en: /still browse.*does not affect account sync/s, ja: /閲覧.*アカウント同期/s}[language], label);
      assert.match(seen.text, {zh: /评分不受此开关影响/, en: /does not affect ratings/i, ja: /評価には影響しません/}[language]);
      if (language === 'en' || theme === 'light') await shot(page, `upload-setting-${width}-${language}-${theme}`);
    }
  }
  await page.locator('label:has(#catalog-upload-toggle)').click();
  await page.waitForFunction(selector => document.querySelector(selector).checked && !document.querySelector(selector).disabled, TOGGLE);
  assert.deepEqual(await run.saved(), {enabled: true, informed: true});
});

test('an answer by keyboard leads back to where the notice was entered', {timeout: 60000}, async t => {
  const run = await open(t, {platform: 'desktop'});
  const focused = page => page.evaluate(() => document.activeElement.id || document.activeElement.tagName);
  // From the project link into the notice, then to an answer, all by keyboard.
  const enter = async name => {
    const page = await run.visit();
    await page.locator(NOTICE).waitFor();
    await page.locator('#project-link').focus();
    await page.keyboard.press('Tab');
    assert.equal(await focused(page), 'catalog-upload-notice-more');
    await page.keyboard.press('Enter');
    for (let step = 0; step < 4 && !await page.locator(choice(name)).evaluate(node => node === document.activeElement); step++) await page.keyboard.press('Tab');
    assert.equal(await page.locator(choice(name)).evaluate(node => node === document.activeElement), true, name);
    return page;
  };
  let page = await enter('keep');
  await fail(page);
  await page.keyboard.press('Enter');
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  await known(page);
  assert.equal(await focused(page), 'project-link', 'a failed answer');

  // Held long enough for the browser to drop the focus of the disabled button.
  const hold = async () => {
    let release;
    const held = new Promise(resolve => { release = resolve; });
    await page.route('**' + endpoint, async route => { if (route.request().method() === 'POST') await held; await route.continue(); });
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.activeElement === document.body);
    return async () => { release(); await page.locator(NOTICE).waitFor({state: 'hidden'}); await known(page); };
  };
  // Nobody is pulled away from where they went meanwhile.
  page = await enter('keep');
  let answer = await hold();
  await page.locator('#cache-settings-toggle').focus();
  await answer();
  assert.equal(await focused(page), 'cache-settings-toggle', 'the focus moved on');
  for (const [name, saved] of [['keep', {enabled: true, informed: true}], ['off', {enabled: false, informed: true}]]) {
    await run.reset();
    page = await enter(name);
    answer = await hold();
    await answer();
    assert.deepEqual([await focused(page), await run.saved()], ['project-link', saved], name);
  }
  await run.reset();
  page = await enter('keep');
  answer = await hold();
  await page.evaluate(() => { document.querySelector('#project-link').hidden = true; document.querySelector('#project-link').style.display = 'none'; });
  await answer();
  assert.equal(await focused(page), 'remote-mini-trigger', 'a hidden start gives way to the control beside the notice');
  assert.deepEqual(await page.evaluate(() => [elements.remoteMiniPopover.matches(':popover-open') && getComputedStyle(elements.remoteMiniPopover).visibility === 'visible', state.remoteQrPinned]), [false, false], 'which opens nothing');
});

test('a failed save re-reads the setting and asks again next time', {timeout: 60000}, async t => {
  const run = await open(t);
  let page = await run.visit();
  await view(page);
  await fail(page);
  const reads = run.gets;
  await page.locator(choice('off')).click();
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  await page.waitForFunction(() => /没能保存上传设置/.test(document.querySelector('#app-toast').textContent));
  assert.doesNotMatch(await page.locator('#app-toast').textContent(), /catalog_upload_storage/);
  await known(page);
  assert.ok(run.gets > reads, 'the stored value is read again');
  assert.equal(await page.locator(TOGGLE).isChecked(), true, 'the switch shows what is stored');
  await page.evaluate(() => activateHostWorkspace('settings'));
  await page.locator('label:has(#catalog-upload-toggle)').click();
  await known(page);
  await page.waitForFunction(selector => document.querySelector(selector).checked, TOGGLE);
  assert.deepEqual(run.posts, [{enabled: false, informed: true}, {enabled: false}], 'a hidden notice is never recorded as read');
  page = await run.visit();
  await view(page);

  // Held save: both answers wait, one request leaves, keyboard focus survives.
  run.posts.length = 0;
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route('**' + endpoint, async route => { if (route.request().method() === 'POST') await held; await route.continue(); });
  await page.locator(choice('off')).click();
  await page.locator(choice('off') + '[aria-busy="true"]').waitFor();
  assert.equal(await page.locator(choice('off') + ' .settings-busy-label').isVisible(), true);
  assert.equal(await page.locator(choice('off') + ' span:first-child').isVisible(), false);
  assert.equal(await page.locator(choice('keep') + ' .settings-busy-label').isVisible(), false);
  assert.deepEqual(await page.evaluate(() => [...document.querySelectorAll('[data-catalog-upload-choice]')].map(node => node.disabled)), [true, true]);
  await page.evaluate(() => document.querySelectorAll('[data-catalog-upload-choice]').forEach(node => node.click()));
  release();
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  assert.deepEqual([run.posts, await run.saved()], [[{enabled: false, informed: true}], {enabled: false, informed: true}]);
  assert.match(await page.locator('#app-toast').textContent(), /已关闭上传/);
});

test('only a notice that is really on screen counts as read', {timeout: 60000}, async t => {
  const run = await open(t);
  const page = await run.visit();
  await view(page);
  for (const hiddenBy of ['is-tauri-fullscreen-active', 'is-presentation-stage-only']) {
    await page.evaluate(name => document.body.classList.add(name), hiddenBy);
    assert.equal(await page.locator(NOTICE).isVisible(), false, hiddenBy);
    await page.evaluate(() => document.querySelector('[data-catalog-upload-choice="keep"]').click());
    await page.evaluate(name => document.body.classList.remove(name), hiddenBy);
  }
  assert.deepEqual([run.posts, await run.saved()], [[], {enabled: true, informed: false}]);

  // The switch in Settings saves its own value alone, with the text closed or open.
  await page.evaluate(() => { document.body.classList.add('is-tauri-fullscreen-active'); document.querySelector('#catalog-upload-toggle').click(); });
  await page.waitForFunction(selector => { const node = document.querySelector(selector); return !node.checked && !node.disabled; }, TOGGLE);
  assert.deepEqual(run.posts.splice(0), [{enabled: false}]);
  await page.evaluate(() => { document.body.classList.remove('is-tauri-fullscreen-active'); document.querySelector('#catalog-upload-toggle').click(); });
  await view(page);
  await known(page);
  run.posts.length = 0;
  await page.evaluate(() => activateHostWorkspace('settings'));
  await view(page);
  await page.locator('label:has(#catalog-upload-toggle)').click();
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  await known(page);
  assert.deepEqual([run.posts, await run.saved()], [[{enabled: false}], {enabled: false, informed: false}]);
});

test('text outside the viewport or under another layer is not recorded as read', {timeout: 60000}, async t => {
  const run = await open(t);
  const page = await run.visit();
  await view(page);
  const press = name => page.evaluate(name => document.querySelector(`[data-catalog-upload-choice="${name}"]`).click(), name);
  const layers = {
    outside: () => { document.querySelector('#catalog-upload-notice-panel').style.transform = 'translateY(-2000px)'; },
    'partly outside': () => { const text = document.querySelector('#catalog-upload-notice-text').getBoundingClientRect(); document.querySelector('#catalog-upload-notice-panel').style.transform = `translateY(${-text.top - 6}px)`; },
    covered: () => { document.body.append(Object.assign(document.createElement('div'), {id: 'fixture-cover', style: 'position:fixed;inset:0;z-index:99999;background:#000'})); },
  };
  const clear = () => page.evaluate(() => { document.querySelector('#catalog-upload-notice-panel').style.transform = ''; document.querySelector('#fixture-cover')?.remove(); });
  for (const [name, hide] of Object.entries(layers)) {
    await page.evaluate(hide);
    await press('keep');
    assert.deepEqual([run.posts, await run.saved()], [[], {enabled: true, informed: false}], name);
    await clear();
    assert.ok(await page.locator(NOTICE).isVisible(), `${name}: the question stays`);
  }
  // Turning uploads off is honored at once; it still does not count as read.
  await page.evaluate(layers.outside);
  await press('off');
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  await known(page);
  assert.deepEqual([run.posts.splice(0), await run.saved()], [[{enabled: false}], {enabled: false, informed: false}]);
  await clear();
  await page.locator(TOGGLE).evaluate(node => node.click());
  await view(page);
  await known(page);
  run.posts.length = 0;
  await page.locator(choice('keep')).click();
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  assert.deepEqual([run.posts, await run.saved()], [[{informed: true}], {enabled: true, informed: true}], 'in plain sight it counts');
});

test('an answer in one window reaches the others when they come back', {timeout: 60000}, async t => {
  const run = await open(t);
  const first = await run.visit(), second = await run.context.newPage();
  await second.goto(run.host.base);
  for (const page of [first, second]) await view(page);
  const back = page => page.evaluate(() => { window.dispatchEvent(new Event('focus')); document.dispatchEvent(new Event('visibilitychange')); });
  // A failed check changes nothing on screen.
  await second.route('**' + endpoint, route => route.abort());
  await back(second);
  await settle(second);
  await second.waitForTimeout(200);
  assert.deepEqual([await second.locator(NOTICE).isVisible(), await second.locator('#catalog-upload-message').textContent()], [true, '']);
  await second.unroute('**' + endpoint);
  await view(first);
  await first.locator(choice('off')).click();
  await first.locator(NOTICE).waitFor({state: 'hidden'});
  await back(second);
  await second.locator(NOTICE).waitFor({state: 'hidden'});
  assert.equal(await second.locator(TOGGLE).isChecked(), false);
  assert.deepEqual(await run.saved(), {enabled: false, informed: true});
});

test('keeping uploads never contradicts what another window saved', {timeout: 60000}, async t => {
  const run = await open(t);
  const page = await run.visit();
  await view(page);
  await page.evaluate(async endpoint => apiPost(endpoint, {enabled: false}), endpoint);
  await page.locator(choice('keep')).click();
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  assert.deepEqual(await run.saved(), {enabled: false, informed: true});
  await page.waitForFunction(() => /已关闭上传/.test(document.querySelector('#app-toast').textContent));
  assert.equal(await page.locator(TOGGLE).isChecked(), false);
});

test('the notice waits for a restore banner and never reaches Remote or Audience', {timeout: 60000}, async t => {
  const run = await open(t);
  let page = await run.visit();
  await page.locator(NOTICE).waitFor();
  const banner = shown => page.evaluate(shown => {
    const node = document.querySelector('#backup-banner');
    node.classList.toggle('hidden', !shown); node.classList.toggle('is-visible', shown);
  }, shown);
  await banner(true);
  await page.locator(NOTICE).waitFor({state: 'hidden'});
  await page.evaluate(() => document.querySelector('[data-catalog-upload-choice="keep"]').click());
  await banner(false);
  await page.locator(NOTICE).waitFor();
  const reads = run.gets;
  for (const route of ['/remote', '/controller.html']) {
    page = await run.visit(route);
    await page.waitForLoadState('load');
    await settle(page);
    assert.equal(await page.locator('[id^="catalog-upload"]').count(), 0, route);
  }
  assert.deepEqual([run.gets, run.posts], [reads, []]);
});
});
