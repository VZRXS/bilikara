// Actual Rust Host + shipped UI. Platform markers select the shared layout;
// Linux Chromium/WebKit do not qualify Android WebView, UIKit or real devices.
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import test, { before } from 'node:test';
import { chromium, webkit } from 'playwright';
import { root } from './desktop_construction_support.mjs';
import { buildNativeAlpha } from './native_runtime_artifacts.mjs';
import { RunningHost, isolatedEnvironment } from './native_host_support.mjs';
import { openCastMenu, openHostSettingControl } from './browser/host_tool_navigation.mjs';

const qrcode = createRequire(import.meta.url)('../static/qrcode-generator.js');
const unavailable = process.platform !== 'linux' && 'Linux browser layout evidence; native platform acceptance is separate';
let alpha;
before(async () => {
  if (!unavailable) alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
}, { timeout: 300000 });
const evidence = process.env.BILIKARA_UI_NAVIGATION_EVIDENCE || path.join(root, '.tmp/ui-navigation');

async function open(t, engine, platform, viewport) {
  mkdirSync(path.join(root, '.tmp'), { recursive: true });
  mkdirSync(evidence, { recursive: true });
  const home = mkdtempSync(path.join(root, '.tmp/navigation-'));
  let browser, host;
  t.after(async () => {
    try { await browser?.close(); }
    finally { try { await host?.close(); } finally { rmSync(home, { recursive: true, force: true }); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  browser = await engine.launch({ headless: true });
  const context = await browser.newContext({ viewport, hasTouch: platform !== 'desktop', reducedMotion: 'reduce' });
  await context.addCookies([...host.cookies].map(([name, value]) => ({ name, value, url: host.base })));
  await context.addInitScript(() => {
    localStorage.setItem('bilikara.update.automatic', 'false');
    localStorage.setItem('bilikara.ui.language', 'zh');
  });
  await context.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin !== host.base) return route.abort();
    if (url.pathname === '/' && platform !== 'android') {
      const response = await route.fetch();
      return route.fulfill({ response, body: (await response.text()).replace('data-host-platform="android"', `data-host-platform="${platform}"`) });
    }
    return route.continue();
  });
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  await page.goto(host.base);
  await page.waitForFunction(() => typeof state !== 'undefined' && state.hasValidStateResponse);
  await page.evaluate(async () => {
    await document.fonts.ready;
    window.navigationNodes = ['cast-settings', 'ear-monitor-host-settings', 'cache-quality-select',
      'cache-hires-checkbox', 'playback-engine-select', 'cache-download-source-select', 'player-frame']
      .map(id => document.getElementById(id));
  });
  t.after(() => assert.deepEqual(errors, []));
  return { page, host };
}

async function settle(page) {
  await page.evaluate(async () => {
    await Promise.allSettled(document.getAnimations().filter(animation => animation.effect?.getTiming().iterations !== Infinity)
      .map(animation => animation.finished));
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  });
}

async function openPreferences(page) {
  await openHostSettingControl(page, 'ear-monitor-host-toggle');
  await settle(page);
}

async function openQuickSettings(page, platform) {
  if (platform === 'desktop') await page.locator('#cache-settings-toggle').click();
  else {
    if (await page.locator('#android-settings-back').isVisible()) await page.locator('#android-settings-back').click();
    await page.locator('[data-android-page="my"]').click();
  }
  await page.locator('#cache-quality-select').waitFor({ state: 'visible' });
  await settle(page);
}

for (const engine of [chromium, webkit]) for (const platform of ['desktop', 'android', 'ios']) {
  test(`${engine.name()} ${platform} casting menu and settings keep one set of controls and quick cache policy`, {
    skip: unavailable, timeout: 120000,
  }, async t => {
    const { page, host } = await open(t, engine, platform, platform === 'desktop'
      ? { width: 1440, height: 900 } : { width: 393, height: 844 });
    const posts = [];
    page.on('request', request => {
      if (request.method() === 'POST') posts.push(new URL(request.url()).pathname);
    });
    await openCastMenu(page);
    assert.equal(await page.locator('#ktv-host-room-status').innerText(), await page.evaluate(() => t('mediaOutput.status.notConnected')));
    assert.equal(await page.locator('#cast-settings .media-output-status').isVisible(), false, 'the heading owns the ordinary disconnected summary');
    assert.equal(await page.evaluate(() => document.getElementById('cast-settings').parentElement.id), 'presentation-settings-panel');
    assert.equal(await page.evaluate(() => document.getElementById('ear-monitor-host-settings')
      .closest('[data-host-workspace-panel]').id), 'host-workspace-settings');
    assert.equal(await page.locator('.work-rail-label').evaluateAll(labels => labels.length), 6, 'no separate tools page');
    if (platform !== 'desktop') {
      assert.equal(await page.locator('#android-host-dock [data-android-page]').count(), 5);
      assert.equal(await page.evaluate(() => {
        const body = document.getElementById('android-my-scroll');
        return [...body.children].filter(node => node.matches('.android-my-card, .settings-section, #android-open-settings'))
          .map(node => node.id).join(',');
      }), 'android-settings-slot,android-account-slot,android-open-settings',
      'phone My orders runtime/account content, then one Settings entry');
    }
    const layouts = platform === 'desktop'
      ? [{ width: 1440, height: 900 }, { width: 700, height: 600 }]
      : [{ width: 393, height: 844 }, { width: 360, height: 640 }];
    for (const viewport of layouts) {
      await page.setViewportSize(viewport);
      for (const theme of ['light', 'dark', 'blue']) {
        await page.evaluate(theme => applyTheme(theme), theme);
        await openCastMenu(page);
        const menu = await page.evaluate(() => {
          const box = id => document.getElementById(id).getBoundingClientRect();
          const panel = box('presentation-settings-panel'), toggle = box('presentation-settings-toggle'), peer = box('remote-mini-trigger');
          return { inside: panel.left >= 0 && panel.right <= innerWidth + 1 && panel.bottom <= innerHeight + 1,
            peerHeight: Math.abs(toggle.height - peer.height), iconOnly: toggle.width < 50 ? Math.abs(toggle.width - peer.width) : 0,
            dots: document.querySelectorAll('.presentation-state-dot').length,
            state: document.getElementById('cast-output-icon').dataset.outputState };
        });
        assert.deepEqual(menu, { inside: true, peerHeight: 0, iconOnly: 0, dots: 0, state: 'off' }, JSON.stringify(menu));
        await page.screenshot({ path: path.join(evidence, `${engine.name()}-${platform}-${viewport.width}-${theme}-cast-menu.png`) });
        await openPreferences(page);
        await page.locator('#cast-preferences').scrollIntoViewIfNeeded();
        const geometry = await page.evaluate(() => {
          const section = document.getElementById('cast-preferences');
          const heading = section.querySelector('.settings-section-heading').getBoundingClientRect();
          const card = section.querySelector('.settings-section-card').getBoundingClientRect();
          const panel = section.closest('[data-host-workspace-panel]');
          return { overflow: document.documentElement.scrollWidth - innerWidth,
            titleBeforeCard: heading.bottom <= card.top + 1,
            cardInside: card.left >= 0 && card.right <= innerWidth + 1,
            interactive: !panel.hidden && !panel.inert && panel.getAttribute('aria-hidden') !== 'true',
            identity: navigationNodes.every(node => node === document.getElementById(node.id)),
            duplicates: navigationNodes.some(node => document.querySelectorAll(`[id="${node.id}"]`).length !== 1) };
        });
        assert.ok(geometry.overflow <= 1, JSON.stringify(geometry));
        assert.deepEqual({ ...geometry, overflow: 0 }, {
          overflow: 0, titleBeforeCard: true, cardInside: true, interactive: true, identity: true, duplicates: false,
        });
        if (platform === 'desktop') {
          await page.locator('#work-rail-settings').scrollIntoViewIfNeeded();
          const chrome = await page.evaluate(() => {
            const settings=document.getElementById('work-rail-settings'),users=document.getElementById('work-rail-users');
            const railBounds=settings.parentElement.getBoundingClientRect();
            const a=users.getBoundingClientRect(),b=settings.getBoundingClientRect();
            const link=document.getElementById('project-link'),logo=document.querySelector('.host-brand h1');
            const c=link.getBoundingClientRect(),d=logo.getBoundingClientRect();
            return {below:b.top>=a.bottom-1,atEnd:Math.abs(railBounds.bottom-b.bottom)<24,
              reachable:b.bottom<=railBounds.bottom+1,
              linkCenterDelta:c.top+c.height/2-d.top-d.height/2,
              linkFits:c.left>=0&&c.right<=innerWidth,
              logoColor:getComputedStyle(logo).color,linkColor:getComputedStyle(link).color};
          });
          assert.ok(chrome.below&&chrome.atEnd&&chrome.reachable,'Settings keeps the lower end of the rail: '+JSON.stringify(chrome));
          assert.ok(chrome.linkFits&&Math.abs(chrome.linkCenterDelta)<=3,'repository entry has an optically centered lockup: '+JSON.stringify(chrome));
          assert.notEqual(chrome.logoColor,chrome.linkColor,'repository link retains secondary emphasis');
        }
        await page.screenshot({ path: path.join(evidence, `${engine.name()}-${platform}-${viewport.width}-${theme}-preferences.png`) });
      }
    }
    // The moved switch still writes once through the existing Rust-owned API.
    await page.locator('label[for="ear-monitor-host-toggle"]').click();
    await page.waitForFunction(() => state.data.player_settings.ear_monitor_enabled === false);
    assert.equal((await host.api('/api/state')).player_settings.ear_monitor_enabled, false);
    assert.equal(posts.filter(value => value === '/api/ear-monitor/settings').length, 1);

    await openQuickSettings(page, platform);
    const quality = await page.locator('#cache-quality-select').evaluate(select => [...select.options].find(option => option.value !== select.value)?.value);
    assert.ok(quality, 'real cache policy offers another supported quality');
    await page.locator('#cache-quality-select').selectOption(quality);
    await page.waitForFunction(value => state.data.cache_policy.video_quality === value, quality);
    const previousHires = await page.locator('#cache-hires-checkbox').isChecked();
    await page.locator('label[for="cache-hires-checkbox"]').click();
    await page.waitForFunction(previous => state.data.cache_policy.audio_hires !== previous, previousHires);
    const policy = (await host.api('/api/state')).cache_policy;
    assert.equal(policy.video_quality, quality);
    assert.equal(policy.audio_hires, !previousHires);
    assert.equal(posts.filter(value => value === '/api/cache-policy').length, 2);
    await page.screenshot({ path: path.join(evidence, `${engine.name()}-${platform}-quick-settings.png`) });

    await page.locator('#runtime-playback-preferences').click();
    await settle(page);
    assert.deepEqual(await page.evaluate(() => ({
      qualityQuick: document.getElementById('cache-panel').contains(document.getElementById('cache-quality-select')),
      hiresQuick: document.getElementById('cache-panel').contains(document.getElementById('cache-hires-checkbox')),
      engineSettings: document.getElementById('settings-playback').contains(document.getElementById('playback-engine-select')),
      downloaderSettings: document.getElementById('settings-playback').contains(document.getElementById('cache-download-source-select')),
      headingFocused: document.activeElement.id === 'settings-playback-title',
      same: navigationNodes.every(node => node === document.getElementById(node.id)),
    })), { qualityQuick: true, hiresQuick: true, engineSettings: true, downloaderSettings: true, headingFocused: true, same: true });
    for (const language of ['zh', 'en', 'ja']) {
      await page.evaluate(language => setLanguage(language), language);
      await settle(page);
      assert.equal(await page.locator('#settings-playback-title').textContent(),
        { zh: '播放与下载', en: 'Playback & downloads', ja: '再生とダウンロード' }[language]);
      const layout = await page.evaluate(() => {
        const card = document.getElementById('settings-playback').getBoundingClientRect();
        return { overflow: document.documentElement.scrollWidth - innerWidth,
          controlsInside: ['playback-engine-select', 'cache-download-source-select'].every(id => {
            const rect = document.getElementById(id).getBoundingClientRect();
            return rect.left >= card.left && rect.right <= card.right + 1;
          }) };
      });
      assert.ok(layout.overflow <= 1 && layout.controlsInside, JSON.stringify({ language, layout }));
    }
    await page.evaluate(() => setLanguage('zh'));
    await openQuickSettings(page, platform);
    await page.locator('#runtime-playback-preferences').click();
    await settle(page);
    assert.equal(await page.locator('#settings-playback-title').isVisible(), true,
      'repeating the quick shortcut reveals an already selected Settings sheet');
    assert.equal(await page.evaluate(() => document.activeElement.id), 'settings-playback-title');
    assert.equal(await page.locator('#settings-playback').evaluate(section => {
      const scroller = document.getElementById('host-workspace-region').getBoundingClientRect();
      return section.getBoundingClientRect().top >= scroller.top - 1;
    }), true, 'shortcut keeps the group top inset visible instead of clipping the card above its title');
    await page.screenshot({ path: path.join(evidence, `${engine.name()}-${platform}-advanced-settings.png`) });

    if (platform === 'desktop') {
      await page.locator('#work-rail-users').focus();
      await page.keyboard.press('ArrowDown');
      assert.equal(await page.evaluate(() => document.activeElement.id), 'work-rail-settings');
      await page.keyboard.press('Enter');
      await settle(page);
      assert.equal(await page.locator('#work-rail-settings').getAttribute('aria-selected'), 'true');
      assert.equal(await page.locator('#host-workspace-region').getAttribute('aria-labelledby'), 'work-rail-settings');
    } else {
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.waitForFunction(() => !BilikaraHostLayout.isPortrait());
      await openPreferences(page);
      await page.locator('#ear-monitor-host-toggle').focus();
      await page.setViewportSize({ width: 393, height: 844 });
      await page.waitForFunction(() => BilikaraHostLayout.isPortrait());
      await page.locator('#ear-monitor-host-toggle').waitFor({ state: 'visible' });
      assert.equal(await page.evaluate(() => navigationNodes.every(node => node === document.getElementById(node.id))), true);
      assert.equal(await page.locator('#android-host-dock [aria-current="page"]').getAttribute('data-android-page'), 'my');
      assert.equal(await page.evaluate(() => document.activeElement.id), 'ear-monitor-host-toggle');
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.waitForFunction(() => !BilikaraHostLayout.isPortrait());
      assert.equal(await page.locator('#work-rail-settings').getAttribute('aria-selected'), 'true');
      assert.deepEqual(await page.evaluate(() => ({
        active: document.activeElement.id,
        visible: !document.activeElement.closest('[hidden], [inert]'),
      })), { active: 'ear-monitor-host-toggle', visible: true });
    }
  });
}

for (const engine of [chromium, webkit]) {
  test(`${engine.name()} idle QR keeps its node while preparing text remains compact`, {
    skip: unavailable, timeout: 60000,
  }, async t => {
    const { page } = await open(t, engine, 'desktop', { width: 1440, height: 900 });
    // A routed LAN/QR snapshot is a fixture. It exercises the actual Host QR
    // renderer without requiring this sandbox to enumerate a physical LAN.
    // The Host's own snapshots, which still come while the page starts, would
    // replace it.
    const code = qrcode(0, 'M');
    code.addData('http://192.168.20.4:22367/remote'); code.make();
    const qrImage = 'data:image/svg+xml;base64,' + Buffer.from(code.createSvgTag({ cellSize: 4, margin: 16, scalable: false })).toString('base64');
    await page.evaluate(qrImage => {
      state.eventSource?.close();
      acceptHostStateSnapshot = () => false;
      window.navigationAccess = { preferred_url: 'http://192.168.20.4:22367/remote', local_url: 'http://192.168.20.4:22367/remote',
        qr_image: qrImage, connected_count: 0 };
      state.data.remote_access = navigationAccess;
      renderRemoteAccess(navigationAccess);
      renderEmptyHostPlaybackState();
      window.navigationInvite = elements.stageInvite;
      window.navigationQr = elements.stageInviteQrImage;
    }, qrImage);
    await page.waitForFunction(() => elements.stageInviteQrImage.complete && elements.stageInviteQrImage.naturalWidth > 0);
    for (const viewport of [{ width: 1440, height: 900 }, { width: 700, height: 600 }]) {
      await page.setViewportSize(viewport);
      await settle(page);
      const idle = await page.evaluate(() => {
        const frame = elements.playerFrame.getBoundingClientRect(), qr = elements.stageInviteQrImage.getBoundingClientRect();
        return { shown: qr.width > 0 && qr.height > 0, inside: qr.left >= frame.left && qr.right <= frame.right + 1 && qr.top >= frame.top && qr.bottom <= frame.bottom + 1,
          ready: elements.stageInvite.dataset.ready, src: elements.stageInviteQrImage.getAttribute('src') };
      });
      assert.equal(idle.shown, true);
      assert.equal(idle.inside, true, JSON.stringify(idle));
      assert.equal(idle.ready, 'true');
      assert.deepEqual(await page.locator('#stage-invite-url').evaluate(link => ({
        tag: link.tagName, href: link.href, text: link.textContent, enabled: link.getAttribute('aria-disabled'),
        tabIndex: link.tabIndex, underline: getComputedStyle(link).textDecorationLine,
        background: getComputedStyle(link).backgroundColor,
      })), { tag: 'A', href: 'http://192.168.20.4:22367/remote', text: 'http://192.168.20.4:22367/remote',
        enabled: 'false', tabIndex: 0, underline: 'underline', background: 'rgba(0, 0, 0, 0)' });
      await page.evaluate(() => { window.navigationOpened = []; window.navigationOpenExternal = openExternalUrl;
        openExternalUrl = url => navigationOpened.push(url); });
      await page.locator('#stage-invite-url').click();
      assert.deepEqual(await page.evaluate(() => navigationOpened), ['http://192.168.20.4:22367/remote'],
        'the idle link uses the existing external-link owner');
      await page.evaluate(() => { openExternalUrl = navigationOpenExternal; });
      await page.screenshot({ path: path.join(evidence, `${engine.name()}-desktop-${viewport.width}-idle-qr.png`) });
      await page.evaluate(() => {
        renderPreparingHostPlaybackState({ cache_status: 'downloading', cache_message: 'Video 12.5 MiB / 42 MiB\nAudio 2.0 MiB / 8 MiB' });
      });
      const preparing = await page.evaluate(() => {
        const empty = elements.playerFrame.querySelector('.empty-state');
        const [title, detail] = empty.children;
        const a = title.getBoundingClientRect(), b = detail.getBoundingClientRect();
        return { layout: getComputedStyle(empty).display, gap: b.top - a.bottom,
          detail: detail.textContent, invitation: Boolean(empty.querySelector('#stage-invite')) };
      });
      assert.notEqual(preparing.layout, 'grid', 'idle-only grid must not spread cache text over the frame');
      assert.ok(preparing.gap >= 0 && preparing.gap <= 12, JSON.stringify(preparing));
      assert.match(preparing.detail, /Video.*\nAudio/);
      assert.equal(preparing.invitation, false);
      // A plain wait names what comes next, not only that it waits.
      assert.deepEqual(await page.evaluate(() => ['', '等待缓存', '待缓存'].map(cache_message => hostCacheDetailTextForItem({ cache_status: 'pending', cache_message }))),
        await page.evaluate(() => Array(3).fill(t('cache.nextStep'))));
      await page.screenshot({ path: path.join(evidence, `${engine.name()}-desktop-${viewport.width}-caching.png`) });
      await page.evaluate(() => renderEmptyHostPlaybackState());
      assert.deepEqual(await page.evaluate(() => ({
        invite: navigationInvite === elements.stageInvite && elements.playerFrame.contains(navigationInvite),
        image: navigationQr === elements.stageInviteQrImage,
        src: elements.stageInviteQrImage.getAttribute('src'),
      })), { invite: true, image: true, src: idle.src });
    }
    await page.evaluate(() => { state.data.remote_access = {}; renderRemoteAccess({}); });
    assert.equal(await page.locator('#stage-invite').isVisible(), false);
    assert.equal(await page.locator('#stage-invite-url').getAttribute('href'), null);
    assert.equal(await page.locator('#stage-invite-url').getAttribute('aria-disabled'), 'true');
    assert.equal(await page.locator('#stage-invite-url').getAttribute('tabindex'), '-1');
    assert.equal(await page.locator('.player-frame > .empty-state > p').isVisible(), true);
    writeFileSync(path.join(evidence, `${engine.name()}-idle-qr-contract.json`), JSON.stringify({ nodeRetained: true, noAddressFallback: true, compactPreparing: true }, null, 2));
  });
}
