// Phone pages and the Remote: rows, lists, bars and dialogs that stay whole at
// small widths and heights, on the shipped pages of a real native Host.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {launch, open, prepareHost, settled, skip, useShippedFont} from './browser/native_page.mjs';
import {root} from './desktop_construction_support.mjs';

before(prepareHost, {timeout: 300000});

for (const platform of ['android', 'remote']) test(`${platform} empty queue and history are plain guidance, not a card`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, platform, {remote: platform === 'remote'});
  if (platform === 'remote') await page.locator('#history-view-button').click();
  else await page.evaluate(() => activateHostWorkspace('history'));
  const empty = page.locator('.queue-empty').last();
  await empty.waitFor();
  for (const theme of ['light', 'dark', 'blue']) {
    await page.evaluate(theme => { document.documentElement.dataset.theme = theme; }, theme);
    await settled(page);
    assert.deepEqual(await empty.evaluate(node => {
      const probe = document.body.appendChild(document.createElement('i'));
      const token = name => { probe.style.color = `var(${name})`; return getComputedStyle(probe).color; };
      const [title, hint] = node.children, s = getComputedStyle(node);
      const read = [s.backgroundColor, s.boxShadow, s.borderTopWidth,
        getComputedStyle(title).color === token('--accent-text'), getComputedStyle(hint).color === token('--muted')];
      probe.remove();
      return read;
    }), ['rgba(0, 0, 0, 0)', 'none', '0px', true, true], theme);
  }
  // A wrapped guidance line shares its words; the last one is never a stray pair.
  await page.setViewportSize({width: 360, height: 740});
  for (const language of ['ja', 'en']) {
    await page.evaluate(language => setLanguage(language), language);
    await settled(page);
    const lines = await page.locator('.queue-empty > p, .gatcha-login-notice').evaluateAll(nodes => nodes.filter(node => node.getClientRects().length).map(node => {
      const range = document.createRange();
      range.selectNodeContents(node);
      const rows = [...range.getClientRects()].map(rect => rect.width);
      return {text: node.textContent.trim(), last: rows.at(-1) / Math.max(...rows)};
    }));
    for (const {text, last} of lines) assert.ok(last > 0.4, `${language}: ${text} (${last.toFixed(2)})`);
  }
});

for (const platform of ['android', 'remote']) test(`${platform} narrow request field shows its whole hint and longer hints end in an ellipsis`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, platform, {remote: platform === 'remote'});
  await page.setViewportSize({width: 360, height: 740});
  if (platform === 'android') await page.evaluate(() => { activateHostWorkspace('request'); activateRequestSubview('quick'); });
  const field = page.locator('#url-input');
  await field.waitFor();
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => setLanguage(language), language);
    await settled(page);
    const {text, room, width} = await field.evaluate(node => {
      const style = getComputedStyle(node), context = document.createElement('canvas').getContext('2d');
      context.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
      return {text: node.placeholder, width: context.measureText(node.placeholder).width,
        room: node.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)};
    });
    assert.ok(width <= room, `${text}: ${width} > ${room}`);
  }
  assert.deepEqual([...new Set(await page.locator('input[placeholder]').evaluateAll(nodes => nodes.map(node => getComputedStyle(node).textOverflow)))], ['ellipsis']);
});

test('the fullscreen up-next card keeps titles, countdown and safe areas on phones and tablets', {skip, timeout: 90000}, async t => {
  const {page} = await open(t, chromium, 'ios');
  await page.evaluate(() => {
    const song = (id, title, requester_name) => ({id, item_incarnation_id: id, title, display_title: title, requester_name, duration: 234, cache_status: 'ready', cover_url: ''});
    const long = '【4K60帧】残酷な天使のテーゼ 新世纪福音战士 OP 完整版 高桥洋子 中日字幕';
    state.localAdvanceOverlayPrimaryItem = song('next', long, 'Alexandra Montgomery');
    state.localAdvanceOverlayFollowItems = ['a', 'b', 'c', 'd', 'e', 'f', 'g'].map((id, i) => song(id, i % 2 ? '孙燕姿 我怀念的 KTV版' : long, 'Alexandra Montgomery'));
    state.localAdvanceDelayDeadline = Date.now() + 600000;
    elements.playerPanel.classList.add('is-tauri-fullscreen');
    document.body.classList.add('is-tauri-fullscreen-active');
    handleFullscreenChange();
  });
  for (const [width, height, top, side, bottom] of [[393, 852, 59, 0, 34], [360, 740, 0, 0, 0], [852, 393, 0, 59, 21], [740, 360, 0, 0, 0], [820, 1180, 24, 0, 20], [1180, 820, 24, 0, 20]]) {
    await page.setViewportSize({width, height});
    for (const language of ['zh', 'en', 'ja']) {
      const layout = await page.evaluate(({top, side, bottom, language}) => {
        const root = document.documentElement;
        for (const [edge, value] of [['top', top], ['right', side], ['bottom', bottom], ['left', side]]) root.style.setProperty(`--ios-safe-${edge}`, `${value}px`);
        setLanguage(language);
        renderCurrentPresentationScene();
        updateLocalAdvanceDelayOverlay(null);
        const overlay = playerDelayOverlay();
        overlay.className = 'player-delay-overlay is-visible';
        overlay.style.transition = 'none';
        overlay.querySelector('.player-delay-card').style.transition = 'none';
        const box = node => { const r = node.getBoundingClientRect(); return {left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width}; };
        const list = box(overlay.querySelector('.player-delay-list')), rows = [...overlay.querySelectorAll('.player-delay-list-row')].filter(row => box(row).left < list.right);
        const songs = [overlay.querySelector('.player-delay-now-row'), ...rows];
        const parts = [overlay.querySelector('.player-delay-heading'), overlay.querySelector('.player-delay-countdown'), ...songs.flatMap(row => [...row.children].filter(part => part.getClientRects().length)), overlay.querySelector('.player-delay-total')];
        return {
          titles: songs.map(row => box(row.querySelector('.player-delay-song-title')).width),
          inside: songs.every(row => [...row.children].every(part => !part.getClientRects().length || box(part).right <= box(row).right + .5)),
          whole: rows.length > 0 && rows.every(row => box(row).bottom <= list.bottom + .5),
          safe: parts.every(part => { const r = box(part); return r.left >= side && r.top >= top && r.right <= innerWidth - side && r.bottom <= innerHeight - bottom; }),
          countdown: box(overlay.querySelector('.player-delay-countdown')),
          buttons: [...document.querySelectorAll('.stage-actions button')].filter(button => button.getClientRects().length).map(box),
          toast: (() => {
            const toast = elements.fullscreenRequestToast;
            toast.innerHTML = '<span class="fullscreen-request-toast-label">New request</span><span class="fullscreen-request-toast-title"></span>';
            toast.lastChild.textContent = state.localAdvanceOverlayPrimaryItem.title;
            toast.className = 'fullscreen-request-toast is-visible';
            const result = {...box(toast), title: box(toast.lastChild).width};
            toast.className = 'fullscreen-request-toast hidden';
            return result;
          })(),
        };
      }, {top, side, bottom, language});
      const label = `${width}x${height} ${language}: ${JSON.stringify(layout)}`;
      assert.ok(layout.titles.every(value => value >= 160), label);
      assert.ok(layout.inside && layout.whole && layout.safe, label);
      assert.ok(layout.toast.title >= 180 && layout.toast.left >= side && layout.toast.top >= top
        && layout.buttons.every(button => button.left > layout.toast.right || button.bottom < layout.toast.top), label);
      assert.ok(layout.buttons.length > 0 && layout.buttons.every(button => button.left >= layout.countdown.right + 4 || button.bottom + 4 <= layout.countdown.top), label);
    }
  }
});

test('Remote separates leaving the room and the two entry codes, and a wrapped toast keeps its corners clear', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const page = await browser.newPage({viewport: {width: 390, height: 844}});
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof state !== 'undefined' && document.styleSheets.length > 5 && state.data);
  for (const expanded of [false, true]) {
    const menu = await page.evaluate(expanded => {
      const box = node => node.getBoundingClientRect(), panel = document.getElementById('remote-menu-panel'), leave = document.getElementById('remote-menu-leave');
      panel.classList.remove('hidden'); panel.style.animation = 'none'; leave.hidden = false;
      document.getElementById('remote-settings-content').classList.toggle('hidden', !expanded);
      document.getElementById('remote-qr-content').classList.toggle('hidden', !expanded);
      document.getElementById('remote-qr-content').classList.add('is-dual');
      document.getElementById('remote-share-local').hidden = false; document.getElementById('remote-share-public').hidden = false;
      panel.scrollTop = panel.scrollHeight;
      const rule = getComputedStyle(leave, '::before'), button = box(leave), above = box(leave.previousElementSibling);
      return {rule: rule.height, line: button.top + parseFloat(rule.top) - above.bottom, gap: -parseFloat(rule.top) - 1,
        side: box(panel).right - button.right, bottom: box(panel).bottom - button.bottom,
        inside: [...document.querySelectorAll('#remote-qr-content .remote-access-qr')].every(code => !expanded || box(code).right <= button.right + 1),
        codes: expanded ? box(document.querySelector('#remote-share-public .remote-access-qr')).left - box(document.querySelector('#remote-share-local .remote-access-qr')).right : 20};
    }, expanded);
    assert.equal(menu.rule, '1px', JSON.stringify(menu));
    assert.ok(menu.line >= 4 && menu.gap >= 10 && Math.abs(menu.side - menu.bottom) <= 2 && menu.codes >= 16 && menu.inside, JSON.stringify(menu));
  }
  const toast = await page.evaluate(() => {
    const node = document.getElementById('app-toast'), radius = () => parseFloat(getComputedStyle(node).borderTopLeftRadius);
    setAppMessage('OK'); const single = {height: node.offsetHeight, radius: radius()};
    setAppMessage(t('internetRemote.sourceResultIncomplete'), true);
    const range = document.createRange(); range.selectNodeContents(document.getElementById('remote-toast-message'));
    return {single, wrapped: {height: node.offsetHeight, radius: radius(), inset: Math.min(...[...range.getClientRects()].map(rect => rect.top)) - node.getBoundingClientRect().top}};
  });
  assert.ok(toast.single.radius >= toast.single.height / 2 - .5, 'one line keeps the pill: ' + JSON.stringify(toast));
  assert.ok(toast.wrapped.height > toast.single.height && toast.wrapped.radius <= 22, 'a wrapped message is a rounded panel: ' + JSON.stringify(toast));
});

test('the Remote scan assistance keeps its actions readable and its help free of repeats and internal ids', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const page = await browser.newPage({viewport: {width: 360, height: 740}});
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof state !== 'undefined' && document.styleSheets.length > 5 && state.data && state.translationsLoaded);
  for (const language of ['zh', 'en', 'ja']) {
    const view = await page.evaluate(async language => {
      setLanguage(language);
      const dialog = document.getElementById('ktv-remote-modal'), show = id => { document.getElementById(id).hidden = false; };
      if (!dialog.open) dialog.showModal();
      for (const id of ['ktv-invitation', 'ktv-cancel-session', 'ktv-check', 'ktv-secure-fallback']) show(id);
      dialog.querySelector(':scope > .ktv-actions').hidden = false; document.getElementById('ktv-check').textContent = t('ktv.check');
      const measure = id => { const node = document.getElementById(id), range = document.createRange(); range.selectNodeContents(node);
        return {id, height: node.offsetHeight, lines: new Set([...range.getClientRects()].map(rect => Math.round(rect.top))).size}; };
      const buttons = ['ktv-decline', 'ktv-accept', 'ktv-cancel-session', 'ktv-check'].map(measure);
      show('ktv-rescan'); for (const id of ['ktv-cancel-session', 'ktv-check']) document.getElementById(id).hidden = true;
      return {buttons, rescan: measure('ktv-rescan'), help: [...document.querySelectorAll('#ktv-transport-info > span')].map(node => node.dataset.i18n || node.id)};
    }, language);
    for (const button of [...view.buttons, view.rescan]) {
      assert.equal(button.lines, 1, `${language}: ${JSON.stringify(button)}`);
      assert.ok(button.height >= 44, `${language}: an ordinary 44px action: ${JSON.stringify(button)}`);
    }
    assert.deepEqual(view.help, ['ktv.remoteGuide', 'ktv.secureFallback'], 'every help line is translated text');
  }
  const dictionary = JSON.parse(readFileSync(path.join(root, 'static/i18n.json'), 'utf8')).languages;
  for (const [language, never] of [['zh', '不会上传'], ['en', 'uploaded'], ['ja', 'アップロード']])
    assert.ok(dictionary[language]['ktv.remoteGuide'].includes(never) && !dictionary[language]['ktv.secureFallback'].includes(never), `${language}: the image promise is made once`);
});

test('a song detail fits short phone windows with its picture beside the facts and nothing under its actions', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  // Held sideways, then split-screen windows; the last one is tall enough for the picture on top.
  for (const [width, height] of [[844, 390], [740, 360], [667, 375], [480, 320], [393, 440], [360, 400], [320, 490]]) {
    const page = await browser.newPage({viewport: {width, height}});
    await page.goto(host.base + '/remote');
    await page.waitForFunction(() => typeof state !== 'undefined' && typeof searchDetailController !== 'undefined' && searchDetailController);
    const box = await page.evaluate(async () => {
      searchDetailController.open({bvid: 'BV17x411w7KC', title: innerWidth > innerHeight ? 'Landscape detail' : 'A title that takes two lines of a narrow window', owner_name: 'Uploader', url: 'https://www.bilibili.com/video/BV17x411w7KC'});
      await Promise.all([document.fonts.ready, new Promise(resolve => setTimeout(resolve, 300))]);
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished));
      const rect = selector => document.querySelector(selector).getBoundingClientRect();
      const card = rect('.song-detail-card'), cover = rect('.song-detail-cover'), owner = rect('.song-detail-owner'), actions = rect('.song-detail-actions'), hero = rect('.song-detail-hero');
      const {scrollHeight, clientHeight} = document.querySelector('.song-detail-hero');
      return {top: card.top, bottom: innerHeight - card.bottom, ratio: cover.width / cover.height, beside: owner.left - cover.right, actions: innerHeight - actions.bottom, apart: actions.top - hero.bottom, whole: scrollHeight <= clientHeight + 1};
    });
    assert.ok(box.top >= 12 && box.bottom >= 12 && box.actions > 12, `${width}x${height}: the card leaves the screen ${JSON.stringify(box)}`);
    assert.ok(box.apart >= 8 && (height > 480 ? box.beside < 0 : box.beside > 0 && box.whole), `${width}x${height}: ${JSON.stringify(box)}`);
    if (width > 480) assert.ok(Math.abs(box.ratio - 16 / 9) < .02, `${width}x${height}: ${JSON.stringify(box)}`);
    await page.close();
  }
  // Under a title of several lines the picture yields first, then the picture and the facts scroll; title and actions stay.
  for (const [width, height, scrolls] of [[320, 490, false], [360, 320, true], [480, 320, true]]) {
    const page = await browser.newPage({viewport: {width, height}});
    await page.goto(host.base + '/remote');
    await page.waitForFunction(() => typeof state !== 'undefined' && typeof searchDetailController !== 'undefined' && searchDetailController);
    const box = await page.evaluate(async () => {
      searchDetailController.open({bvid: 'BV17x411w7KC', title: '【4K60帧】残酷な天使のテーゼ 新世纪福音战士 OP 完整版 高桥洋子 '.repeat(2) + '中日字幕', owner_name: 'An uploader with a rather long name', url: 'https://www.bilibili.com/video/BV17x411w7KC'});
      await Promise.all([document.fonts.ready, new Promise(resolve => setTimeout(resolve, 300))]);
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished));
      const rect = selector => document.querySelector(selector).getBoundingClientRect(), hero = document.querySelector('.song-detail-hero');
      const fixed = () => ['.song-detail-title', '.song-detail-actions'].map(selector => Math.round(rect(selector).top));
      const before = fixed(), hidden = hero.scrollHeight - hero.clientHeight;
      hero.scrollTop = hero.scrollHeight;
      const card = rect('.song-detail-card'), actions = rect('.song-detail-actions');
      return {top: card.top, bottom: innerHeight - card.bottom, inside: card.bottom - actions.bottom, hidden, moved: hero.scrollTop, last: hero.getBoundingClientRect().bottom - Math.max(...[...hero.children].map(node => node.getBoundingClientRect().bottom)), before, after: fixed()};
    });
    const detail = `${width}x${height}: ${JSON.stringify(box)}`;
    assert.ok(box.top >= 12 && box.bottom >= 12 && box.inside >= 12, detail);
    assert.ok(box.hidden > 1 === scrolls && Math.abs(box.moved - box.hidden) <= 1 && box.last >= -1, detail);
    assert.deepEqual(box.after, box.before, detail);
    await page.close();
  }
});

test('phone song grids keep two columns and add one per 200px on tablets and unfolded phones', {skip, timeout: 90000}, async t => {
  const {host, browser} = await launch(t, chromium);
  for (const [entry, sizes] of [['/', [[320, 2], [412, 2], [673, 3], [884, 4]]], ['/remote', [[320, 2], [412, 2], [884, 3]]]]) {
    const context = await browser.newContext({viewport: {width: 412, height: 900}});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    await context.route(host.base + entry, async route => { const reply = await route.fetch(); await route.fulfill({response: reply, body: (await reply.text()).replace('<html', entry === '/' ? '<html data-host-platform="android" data-host-layout="portrait"' : '<html')}); });
    const page = await context.newPage();
    await page.goto(host.base + entry);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    await page.evaluate(entry => {
      if (entry === '/') { activateHostWorkspace('request'); activateRequestSubview('discover'); } else document.querySelector('[data-remote-request-view="discover"]').click();
      document.querySelector(`[data-${entry === '/' ? '' : 'remote-'}discover-mode="categories"]`).click();
    }, entry);
    for (const [width, columns] of sizes) {
      await page.setViewportSize({width, height: 900});
      const count = await page.evaluate(async () => {
        await new Promise(requestAnimationFrame); await new Promise(requestAnimationFrame);
        const grid = [...document.querySelectorAll('.category-browser-grid')].find(n => n.getClientRects().length);
        return getComputedStyle(grid).gridTemplateColumns.split(' ').length;
      });
      assert.equal(count, columns, `${entry} ${width}px`);
    }
    await context.close();
  }
});

test('boxes that hold a fixed number of lines grow with the system font size', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  for (const entry of ['/', '/remote']) {
    const context = await browser.newContext({viewport: {width: 393, height: 852}});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    const page = await context.newPage();
    await page.goto(host.base + entry);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    const measure = await page.evaluate(() => {
      const box = document.createElement('div'); box.className = 'request-workspace'; box.style.cssText = 'position:fixed;inset:0 auto auto 0;width:180px;z-index:9999;display:block';
      box.innerHTML = `<button type="button" class="follow-up-button"><span class="follow-up-name"><span class="request-card-title-line">One</span><span class="request-card-title-line">Two</span></span><span class="follow-up-count">3</span></button>
        <article class="search-result-item"><div class="search-result-meta"><div class="search-result-title">${'Song title '.repeat(9)}</div><div class="search-result-url">Uploader</div></div></article>`;
      document.body.append(box);
      const heights = () => ['.follow-up-button', '.follow-up-name', '.follow-up-count', '.search-result-title', '.search-result-url'].map(selector => Math.round(box.querySelector(selector).getBoundingClientRect().height));
      const normal = heights();
      // Android multiplies font size and line height, never px or em lengths.
      const scale = document.createElement('style');
      scale.textContent = [['.follow-up-name, .request-card-title-line', 14, 16], ['.follow-up-count, .search-result-url', 12, 16], ['.search-result-title', 14, 20]]
        .map(([selector, size, line]) => selector.split(', ').map(part => `div.request-workspace ${part}`).join(', ') + `{font-size:${size * 1.5}px!important;line-height:${line * 1.5}px!important}`).join('');
      document.head.append(scale);
      return [normal, heights()];
    });
    assert.deepEqual(measure, [[72, 32, 16, 40, 16], [96, 48, 24, 60, 24]], entry);
    await context.close();
  }
});

test('the rating dialog keeps its save action on short landscape phones and its labels on whole phrases', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  for (const [width, height, language, theme = 'light'] of [[844, 390, 'en'], [740, 360, 'ja'], [667, 375, 'zh'], [393, 852, 'zh'], [393, 852, 'ja'], [393, 852, 'ja', 'dark'], [360, 740, 'ja'], [393, 852, 'en']]) {
    const page = await browser.newPage({viewport: {width, height}});
    await page.goto(host.base + '/remote');
    await page.waitForFunction(() => typeof state !== 'undefined' && typeof openRatingPrompt === 'function' && state.data && !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Rating fixture', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    const box = await page.evaluate(async ([language, theme]) => {
      document.documentElement.dataset.theme = theme;
      setLanguage(language);
      openRatingPrompt({id: 'rate-1', play_id: 'rate-1', bvid: 'BV17x411w7KC', title: '【4K60帧】残酷な天使のテーゼ 新世纪福音战士 OP 完整版 高桥洋子 中日字幕 卡拉OK双音轨修复版', owner_name: 'Uploader', owner_mid: 42, url: 'https://www.bilibili.com/video/BV17x411w7KC'}, {manual: true});
      // The dialog grows into place from the next frame on; the sizes count from its end.
      await document.fonts.ready;
      for (let frame = 0; frame < 2; frame += 1) await new Promise(requestAnimationFrame);
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished));
      const card = document.querySelector('.rating-card').getBoundingClientRect(), actions = document.querySelector('.rating-actions').getBoundingClientRect();
      const add = document.querySelector('[data-rating-add-up]'), range = document.createRange(), text = add.firstChild, lines = [];
      for (let index = 0; index < text.length; index += 1) {
        range.setStart(text, index); range.setEnd(text, index + 1); const rect = range.getClientRects()[0]; if (!rect?.width) continue;
        if (!lines.length || rect.top > lines.at(-1).top + 4) lines.push({top: rect.top, right: 0, text: ''});
        lines.at(-1).text += text.data[index]; lines.at(-1).right = rect.right;
      }
      const tabs = [...document.querySelectorAll('.rating-tabs > button')].map(n => n.getBoundingClientRect().width);
      return {height: actions.height, tabs: tabs.every(width => Math.abs(width - tabs[0]) <= 1), inside: actions.bottom <= card.bottom - 8 && actions.bottom <= innerHeight, lines: lines.map(line => line.text.trim()), fits: lines.every(line => line.right <= add.getBoundingClientRect().right - 8)};
    }, [language, theme]);
    const lines = {en: width === 393 ? ['Add uploader', 'to local list'] : ['Add uploader to local list'], zh: ['添加 UP 主到本地列表']}[language] || (width === 740 ? ['投稿者をローカルリストに追加'] : ['投稿者をローカル', 'リストに追加']);
    assert.deepEqual(box, {height: 44, tabs: true, inside: true, lines, fits: true}, `${width}x${height} ${language} ${theme}`);
    await page.close();
  }
});

for (const entry of ['/', '/remote']) test(`${entry}: the rating dialog keeps its stars and its save action apart and in sight in a split-screen window`, {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const context = await browser.newContext({viewport: {width: 360, height: 400}});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  if (entry === '/') await context.route(host.base + entry, async route => { const reply = await route.fetch(); await route.fulfill({response: reply, body: (await reply.text()).replace('<html', '<html data-host-platform="android" data-host-layout="portrait"')}); });
  const page = await context.newPage();
  await page.goto(host.base + entry);
  await page.waitForFunction(() => typeof state !== 'undefined' && typeof openRatingPrompt === 'function' && state.data && !state.remoteIdentityChecking);
  if (entry === '/remote') {
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Rating fixture', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  }
  for (const [width, height] of [[360, 400], [393, 440], [412, 360], [480, 320], [568, 320]]) for (const language of ['zh', 'en', 'ja']) {
    await page.setViewportSize({width, height});
    const box = await page.evaluate(async language => {
      await setLanguage(language);
      openRatingPrompt({id: 'rate-1', play_id: 'rate-1', bvid: 'BV17x411w7KC', title: '残酷な天使のテーゼ 新世纪福音战士 OP 完整版 高桥洋子 中日字幕', owner_name: 'An uploader with a rather long name', owner_mid: 42, url: 'https://www.bilibili.com/video/BV17x411w7KC'}, {manual: true});
      const root = state.ratingPromptElement, rect = selector => root.querySelector(selector).getBoundingClientRect();
      root.querySelector('.rating-message').textContent = ''; // a song this client may rate has no reason to give
      await document.fonts.ready; await new Promise(resolve => setTimeout(resolve, 250));
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished));
      const card = rect('.rating-card'), song = rect('[data-rating-content]'), stars = rect('.rating-stars'), actions = rect('.rating-actions'), save = rect('[data-rating-submit]');
      return {top: card.top, bottom: innerHeight - card.bottom, stars: song.bottom - stars.bottom, apart: actions.top - song.bottom, save: card.bottom - save.bottom, right: song.right - stars.right};
    }, language);
    assert.ok(box.top >= 8 && box.bottom >= 8 && box.stars >= -1 && box.right >= -1 && box.apart >= 8 && box.save >= 12, `${width}x${height} ${language}: ${JSON.stringify(box)}`);
  }
  // The smallest windows: the song scrolls to its stars between the tabs and the actions.
  for (const [width, height] of [[360, 280], [480, 280]]) {
    await page.setViewportSize({width, height});
    const box = await page.evaluate(async () => {
      openRatingPrompt({id: 'rate-1', play_id: 'rate-1', bvid: 'BV17x411w7KC', title: '残酷な天使のテーゼ 新世纪福音战士 OP 完整版 高桥洋子 中日字幕', owner_name: 'An uploader with a rather long name', owner_mid: 42, url: 'https://www.bilibili.com/video/BV17x411w7KC'}, {manual: true});
      const root = state.ratingPromptElement, rect = selector => root.querySelector(selector).getBoundingClientRect();
      root.querySelector('.rating-message').textContent = '';
      await document.fonts.ready; await new Promise(resolve => setTimeout(resolve, 250));
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished));
      const fixed = () => ['.rating-tabs', '.rating-actions'].map(selector => Math.round(rect(selector).top)), before = fixed(), under = rect('.rating-stars').bottom - rect('[data-rating-content]').bottom;
      root.querySelector('.song-detail-hero').scrollTop = 1000;
      const card = rect('.rating-card'), song = rect('[data-rating-content]'), stars = rect('.rating-stars');
      return {top: card.top, bottom: innerHeight - card.bottom, save: card.bottom - rect('[data-rating-submit]').bottom, under, stars: song.bottom - stars.bottom, before, after: fixed()};
    });
    const detail = `${width}x${height}: ${JSON.stringify(box)}`;
    assert.ok(box.top >= 8 && box.bottom >= 8 && box.save >= 12 && box.under > 1 && box.stars >= -1, detail);
    assert.deepEqual(box.after, box.before, detail);
  }
});

test('a landscape phone shows the first gacha sources above the pool dialog footer', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {remote: true});
  for (const [width, height, language] of [[667, 375, 'zh'], [740, 360, 'ja'], [844, 390, 'en']]) {
    await page.setViewportSize({width, height});
    const box = await page.evaluate(async language => {
      await setLanguage(language);
      const sheet = document.querySelector('#gatcha-pool-config-sheet');
      sheet.hidden = false; sheet.classList.remove('hidden');
      document.querySelectorAll('#gatcha-pool-config-sheet [data-gatcha-personal-pool]').forEach(node => { node.hidden = false; });
      for (const name of ['uid', 'favlist']) {
        const count = document.querySelector(`[data-pool-count="${name}"]`), label = document.createElement('span');
        count.hidden = false; label.className = 'pool-config-count-label'; label.textContent = {zh: '已选 ', ja: '選択 ', en: 'Selected '}[language]; count.replaceChildren(label, '10 / 12');
        document.querySelector(`#gatcha-pool-${name}-options`).innerHTML = '<label class="binding-option pool-config-option" style="height:64px">Source</label>'.repeat(6);
      }
      await document.fonts.ready;
      for (let i = 0; i < 4; i += 1) await new Promise(requestAnimationFrame);
      const rect = selector => document.querySelector(selector).getBoundingClientRect(), body = rect('#gatcha-pool-config-sheet .pool-config-body');
      const uid = rect('[data-pool-weight-side="uid"]'), slider = rect('#gatcha-pool-weight-slider'), favorites = rect('[data-pool-weight-side="favlist"]');
      return {shown: ['uid', 'favlist'].map(name => Math.round(body.bottom - rect(`#gatcha-pool-${name}-options > :first-child`).top)),
        inline: uid.right <= slider.left && slider.right <= favorites.left && favorites.right <= body.right + 0.5, slider: slider.width, body: [body.top, body.bottom], innerHeight};
    }, language);
    const detail = JSON.stringify({width, language, ...box});
    assert.ok(box.shown.every(value => value >= 24), detail);
    assert.ok(box.inline && box.slider >= 200, detail);
  }
});

// Held sideways, the two lists used to shrink to nothing: no track could be chosen.
test('a phone held sideways still offers both part lists', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {remote: true});
  await page.evaluate(() => {
    const pages = [1, 2, 3, 4].map(page => ({page, part: `Karaoke version with a rather long part name ${page}`, duration: 240}));
    openBindingSheet({url: 'https://www.bilibili.com/video/BV17x411w7KC'}, {pages, preferred_page: 1});
    document.getElementById('binding-video-toggle').click(); // The audio list is open from the start.
  });
  for (const [width, height] of [[667, 375], [740, 360], [844, 390]]) {
    await page.setViewportSize({width, height});
    const view = await page.evaluate(async () => {
      for (let i = 0; i < 4; i += 1) await new Promise(requestAnimationFrame);
      const box = node => node.getBoundingClientRect(), id = name => document.getElementById(name);
      const lists = ['video', 'audio'].map(kind => { const list = box(id(`binding-sheet-${kind}-options-wrap`)), row = box(id(`binding-sheet-${kind}-options`).firstElementChild);
        return {height: Math.round(list.height), whole: row.height <= list.height, left: list.left, right: list.right, bottom: list.bottom}; });
      const panel = box(id('binding-sheet').querySelector('.binding-sheet-panel')), actions = box(id('binding-sheet-confirm'));
      return {lists, apart: lists[0].right <= lists[1].left, above: lists.every(list => list.bottom <= actions.top), inside: panel.top >= 0 && panel.bottom <= innerHeight && actions.bottom <= panel.bottom};
    });
    assert.ok(view.lists.every(list => list.height >= 90 && list.whole) && view.apart && view.above && view.inside, `${width}x${height}: ${JSON.stringify(view)}`);
  }
});

test('the part picker names what is chosen in the language in use', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {remote: true});
  const seen = await page.evaluate(() => {
    openBindingSheet({url: 'https://www.bilibili.com/video/BV17x411w7KC'}, {pages: [1, 2].map(page => ({page, part: `Part ${page}`, duration: 240})), preferred_page: 1});
    const values = () => [...document.querySelectorAll('.binding-accordion-value')].map(node => node.textContent);
    const open = ['video', 'audio'].map(kind => document.getElementById(`binding-${kind}-toggle`).getAttribute('aria-expanded'));
    document.querySelectorAll('#binding-sheet-audio-options input:checked').forEach(input => input.click());
    const before = values(); setLanguage('ja');
    return {open, before, after: values(), none: t('binding.none')};
  });
  assert.deepEqual([seen.open, seen.before[0], seen.after], [['false', 'true'], 'P1', ['P1', seen.none]], JSON.stringify(seen));
  assert.notEqual(seen.before[1], seen.none);
});

// The 80px toolbar kept its full air in half of a split screen while lists went without a visible row.
test('a split-screen phone window gives its toolbar 60px and keeps the content inside', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android');
  for (const [height, toolbar] of [[400, 60], [480, 60], [736, 80]]) {
    await page.setViewportSize({width: 360, height});
    for (const name of ['request', 'queue', 'my']) {
      await page.locator(`[data-android-page="${name}"]`).click();
      const bar = await page.evaluate(() => {
        const box = document.querySelector('.topbar').getBoundingClientRect(), parts = [...document.querySelectorAll('#android-page-heading :is(h2, .section-tag, button)')].filter(node => node.checkVisibility()).map(node => node.getBoundingClientRect());
        return {height: box.height, inside: parts.length > 0 && parts.every(part => part.top >= box.top && part.bottom <= box.bottom)};
      });
      assert.deepEqual(bar, {height: toolbar, inside: true}, `${name} at ${height}px`);
    }
  }
});

test('renaming on Remote keeps Cancel and Save on one row and registration fills it', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const page = await browser.newPage({viewport: {width: 320, height: 640}});
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof state !== 'undefined' && document.styleSheets.length > 5 && state.data && state.translationsLoaded);
  for (const theme of ['light', 'dark']) for (const language of ['zh', 'en', 'ja']) {
    const [rename, register, app] = await page.evaluate(([language, theme]) => {
      document.documentElement.dataset.theme = theme;
      setLanguage(language);
      document.getElementById('remote-identity-modal').classList.remove('hidden');
      const cancel = document.getElementById('remote-identity-cancel'), exit = document.getElementById('remote-identity-mode-exit'), submit = document.getElementById('remote-identity-submit');
      // Rename, an ordinary registration, and a registration inside the Android App.
      return [[true, false], [false, false], [false, true]].map(shown => {
        [cancel, exit].forEach((button, index) => button.classList.toggle('hidden', !shown[index]));
        const row = submit.parentElement.getBoundingClientRect(), box = node => { const {left, right, top, bottom} = node.getBoundingClientRect(); return {left, right, top, bottom}; };
        const range = document.createRange(); range.selectNodeContents(submit);
        return {row: row.width, submit: box(submit), other: shown.includes(true) && box(shown[0] ? cancel : exit), lines: new Set([...range.getClientRects()].map(rect => Math.round(rect.top))).size};
      });
    }, [language, theme]);
    assert.ok(Math.abs(register.submit.right - register.submit.left - register.row) <= 1, `${language} registration: ${JSON.stringify(register)}`);
    for (const [name, view] of Object.entries({rename, app})) {
      assert.ok(Math.abs(view.other.top - view.submit.top) <= 1 && Math.abs(view.other.bottom - view.submit.bottom) <= 1 && view.other.right + 8 <= view.submit.left && (view.lines === 1 || name === 'app'),
        `${theme} ${language} ${name}: one row with the primary action last: ${JSON.stringify(view)}`);
    }
    const label = await page.evaluate(() => {
      const name = document.getElementById('remote-identity-name'), label = name.previousElementSibling; name.textContent = 'Alexandra Montgomery';
      const range = document.createRange(); range.selectNodeContents(label);
      return {lines: new Set([...range.getClientRects()].map(rect => Math.round(rect.top))).size, name: name.clientWidth, cut: name.scrollWidth > name.clientWidth};
    });
    assert.deepEqual({lines: label.lines, cut: label.cut, readable: label.name >= 24}, {lines: 1, cut: true, readable: true}, `${language}: a long name yields before its label: ${JSON.stringify(label)}`);
  }
  // Renaming can be left like any other dialog; a new device cannot skip its name.
  const close = await page.evaluate(() => {
    const button = elements.remoteIdentityClose, card = button.closest('.remote-identity-card'), shown = () => button.getClientRects().length > 0;
    renderRemoteIdentity();
    const register = shown();
    applyRemoteIdentity({registered: true, name: 'A', session_id: state.data.remote_session_id});
    openRemoteIdentityRename(); card.getAnimations().forEach(animation => animation.finish());
    const box = button.getBoundingClientRect(), frame = card.getBoundingClientRect(), title = elements.remoteIdentityTitle.getBoundingClientRect();
    const place = {right: Math.round(frame.right - box.right), top: Math.round(box.top - frame.top), size: box.width, clear: title.right <= box.left};
    button.click();
    return {register, place, mode: state.remoteIdentityModalMode};
  });
  assert.deepEqual(close, {register: false, place: {right: close.place.top, top: close.place.top, size: 32, clear: true}, mode: 'register'});
});

test('a source card on a phone keeps its fetch status and every digit of its count', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android');
  const cards = await page.evaluate(async () => {
    const grid = document.createElement('div'), found = [];
    grid.className = 'request-panel'; grid.style.cssText = 'display:block;position:fixed;inset:0 auto auto 0;z-index:9999';
    document.body.append(grid);
    for (const language of ['zh', 'en', 'ja']) {
      setLanguage(language);
      for (const [width, state] of [[104, ''], [104, 'pending'], [104, 'active'], [104, 'failed'], [220, 'failed'], [220, '']]) {
        const card = document.createElement('button'); card.className = 'follow-up-button'; card.dataset.uid = '7'; card.style.width = `${width}px`;
        card.innerHTML = '<span class="follow-up-name">Name</span><span class="follow-up-count"></span><img class="follow-up-avatar" alt="">';
        const line = card.querySelector('.follow-up-count'); line.textContent = t('follow.countSongs', {count: 1280});
        grid.replaceChildren(card);
        const job = {uid: '7'};
        BilikaraSourceStatus.syncCard(card, {source_queue: state === 'active' ? {active: job} : state ? {[state]: [job]} : {}}, t);
        await new Promise(requestAnimationFrame);
        const box = line.getBoundingClientRect(), inside = node => {
          const range = document.createRange(); range.selectNodeContents(node);
          const rects = node.childNodes.length ? [...range.getClientRects()] : [node.getBoundingClientRect()];
          return rects.length > 0 && rects.every(rect => rect.width && rect.top >= box.top - 2 && rect.bottom <= box.bottom + 2 && rect.right <= box.right - 31.5);
        };
        const digits = document.createRange(), text = line.querySelector('.source-card-amount')?.firstChild ?? line.firstChild;
        digits.setStart(text, 0); digits.setEnd(text, 4);
        const mark = line.querySelector('.source-card-status, .source-card-spinner');
        found.push({language, width, state, mark: mark ? inside(mark) : null, digits: digits.getBoundingClientRect().bottom <= box.bottom + 2 && digits.getBoundingClientRect().right <= box.right - 31.5,
          clipped: getComputedStyle(line).textOverflow === 'ellipsis', text: line.textContent});
      }
    }
    grid.remove();
    return found;
  });
  for (const card of cards) {
    assert.equal(card.mark, card.state ? true : null, `the status stays in view: ${JSON.stringify(card)}`);
    assert.ok(!card.clipped && card.text.startsWith('1280'), JSON.stringify(card));
    if (!card.state || card.width === 220) assert.equal(card.digits, true, `the count keeps every digit: ${JSON.stringify(card)}`);
  }
});

test('the Remote export dialog stays above the playback bar', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'remote', {remote: true});
  for (const size of [{width: 360, height: 640}, {width: 393, height: 600}, {width: 1024, height: 700}]) {
    await page.setViewportSize(size);
    const box = await page.evaluate(async () => {
      openHistoryExportDialog();
      const dialog = elements.historyExportDialog; dialog.getAnimations().forEach(animation => animation.finish());
      await new Promise(requestAnimationFrame);
      const {top, bottom, left, right} = dialog.getBoundingClientRect(), dock = elements.playbackDock.getBoundingClientRect();
      closeHistoryExportDialog({restoreFocus: false}); dialog.close?.();
      return {top, below: dock.top - bottom, left, right: innerWidth - right, middle: (top + bottom) / 2 - dock.top / 2};
    });
    assert.ok(box.top >= 8 && box.below >= 8 && Math.abs(box.left - box.right) <= 1 && Math.abs(box.middle) <= 12, `${size.width}x${size.height}: ${JSON.stringify(box)}`);
  }
});

test('the Remote export dialog covers the playback bar on a short screen rather than cut its actions', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'remote', {remote: true});
  for (const size of [{width: 852, height: 393}, {width: 393, height: 520}]) {
    await page.setViewportSize(size);
    const box = await page.evaluate(async () => {
      openHistoryExportDialog();
      const dialog = elements.historyExportDialog; dialog.getAnimations().forEach(animation => animation.finish());
      await new Promise(requestAnimationFrame);
      const {top, bottom} = dialog.getBoundingClientRect(), actions = [...dialog.querySelectorAll('button')].map(node => node.getBoundingClientRect().bottom);
      const over = dialog.scrollHeight - dialog.clientHeight;
      closeHistoryExportDialog({restoreFocus: false}); dialog.close?.();
      return {top, below: innerHeight - bottom, over, inside: bottom - Math.max(...actions)};
    });
    assert.ok(box.top >= 8 && box.below >= 8 && box.over <= 0 && box.inside >= 12, `${size.width}x${size.height}: ${JSON.stringify(box)}`);
  }
});

test('the retry icon in a Remote queue row has a full touch target beside the row menu', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'remote', {remote: true});
  await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {};
    applyStateSnapshot({...state.data, state_revision: currentStateRevision() + 1,
      playlist: [{id: 'song', item_incarnation_id: 'song', display_title: 'Song', requester_name: 'A', cache_status: 'failed', cache_message: 'x', audio_variants: []}]});
  });
  await page.locator('.queue-retry-button').first().waitFor();
  const hit = await page.evaluate(() => {
    document.querySelector('.queue-item[data-id="song"]').scrollIntoView({block: 'center'});
    const row = document.querySelector('.queue-item[data-id="song"]'), retry = row.querySelector('.queue-retry-button'), menu = row.querySelector('.menu-toggle');
    const at = (node, x, y) => { const box = node.getBoundingClientRect(), found = document.elementFromPoint(box.left + box.width / 2 + x, box.top + box.height / 2 + y); return found?.closest('button') === node; };
    return {size: retry.getBoundingClientRect().width, retry: [[-21, 0], [21, 0], [0, -21], [0, 21]].map(([x, y]) => at(retry, x, y)), menu: [[-21, 0], [21, 0]].map(([x, y]) => at(menu, x, y))};
  });
  assert.deepEqual(hit, {size: 32, retry: [true, true, true, true], menu: [true, true]});
});

test('the runtime menu keeps its rows apart in a short window on a touch screen', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  // Shorter than the menu, whichever rows it has.
  await page.setViewportSize({width: 700, height: 440});
  await (await page.context().newCDPSession(page)).send('Emulation.setTouchEmulationEnabled', {enabled: true});
  await page.locator('#cache-settings-toggle').click();
  await page.locator('#cache-panel').waitFor({state: 'visible'});
  for (const language of ['zh', 'en', 'ja']) {
    const found = await page.evaluate(language => {
      setLanguage(language);
      const panel = document.querySelector('#cache-panel');
      const box = node => { const {top, bottom} = node.getBoundingClientRect(); return {top, bottom}; };
      const usage = [...document.querySelectorAll('#cache-usage-row *')].filter(node => node.offsetHeight).map(box);
      return {coarse: matchMedia('(pointer: coarse)').matches, scrolls: panel.scrollHeight > panel.clientHeight, scrolled: panel.scrollTop,
        panel: box(panel), top: Math.min(...usage.map(b => b.top)), bottom: Math.max(...usage.map(b => b.bottom)), next: box(document.querySelector('#cache-capacity-row'))};
    }, language);
    assert.ok(found.coarse && found.scrolls && !found.scrolled, language + ' ' + JSON.stringify(found));
    assert.ok(found.top >= found.panel.top + 12, `${language}: the first line is cut: ${JSON.stringify(found)}`);
    assert.ok(found.next.top >= found.bottom + 8, `${language}: usage runs into the next row: ${JSON.stringify(found)}`);
  }
});

test('the Remote\'s lost-connection notice keeps its sentence whole above the action', {skip, timeout: 60000}, async t => {
  const {page: remote} = await open(t, chromium, 'remote', {remote: true});
  for (const [language, width, lines] of [['zh', 360, 1], ['zh', 320, 2], ['en', 360, 2], ['ja', 320, 3], ['ja', 393, 2]]) {
    await remote.setViewportSize({width, height: 780});
    const seen = await remote.evaluate(language => {
      setLanguage(language); setAppMessage(t('remote.connectionOfflineToast'), true, true);
      const range = document.createRange(); range.selectNodeContents(document.getElementById('remote-toast-message'));
      const lines = [...new Set([...range.getClientRects()].map(rect => Math.round(rect.top)))].length;
      const action = document.getElementById('remote-issue-reconnect').getBoundingClientRect(), text = range.getBoundingClientRect();
      return {lines, below: action.top >= text.bottom - 6, centered: Math.abs(action.left + action.width / 2 - innerWidth / 2) <= 1.5};
    }, language);
    assert.deepEqual(seen, {lines, below: true, centered: true}, `${language} ${width}`);
  }
});

// The songs of this fixture have no available_cids, so the Host cannot prepare them and marks the current one as failed. Its
// retry button would then lie on the handle that these two cases drag, and what they look at is only the scrolling.
test('dragging the current song scrolls the list that a short phone window scrolls', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {history: true});
  await page.setViewportSize({width: 320, height: 380});
  await page.locator('[data-android-page="queue"]').click();
  await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const [song] = state.data.playlist;
    state.data = {...state.data, current_item: {...state.data.current_item, cache_status: 'pending', cache_message: ''}, playlist: Array.from({length: 12}, (_, n) => ({...song, id: `song-${n}`, item_incarnation_id: `incarnation-${n}`, display_title: `Song ${n}`}))};
    document.documentElement.style.fontSize = '24px'; render();
  });
  await page.waitForFunction(() => document.getElementById('list-stage').classList.contains('is-whole-list-scrollable'));
  const at = await page.evaluate(() => { const box = node => node.getBoundingClientRect(), stage = box(elements.listStage), badge = box(elements.queueCurrentProgressBadge);
    return {x: badge.x + badge.width / 2, y: badge.y + badge.height / 2, bottom: stage.bottom - 12, top: elements.listStage.scrollTop}; });
  await page.mouse.move(at.x, at.y); await page.mouse.down();
  await page.mouse.move(at.x, at.y + 20); await page.mouse.move(at.x, at.bottom, {steps: 4});
  await page.waitForFunction(top => document.getElementById('list-stage').scrollTop > top + 60, at.top, {timeout: 3000});
  // The song named under the pointer is one that can be seen.
  assert.equal(await page.evaluate(() => { const node = document.querySelector('.defer-drop-before, .defer-drop-after'), box = node?.getBoundingClientRect(), stage = elements.listStage.getBoundingClientRect();
    return Boolean(box && box.top < stage.bottom && box.bottom > stage.top); }), true);
  await page.keyboard.press('Escape'); await page.mouse.up();
});

test('dragging the current song scrolls the queue from the edge above a native dock', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'ios', {history: true});
  await page.locator('[data-android-page="queue"]').click();
  await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const root = document.documentElement;
    root.dataset.iosNativeDock = 'true'; root.style.setProperty('--ios-native-dock-height', '83px');
    const [first] = state.data.playlist;
    state.data = {...state.data, current_item: {...state.data.current_item, cache_status: 'pending', cache_message: ''}, playlist: Array.from({length: 30}, (_, index) => ({...first, id: `q${index}`, item_incarnation_id: `q${index}-1`, display_title: `Song ${index}`}))};
    render();
  });
  const handle = await page.locator('#queue-current-progress-badge').boundingBox();
  const bottom = await page.evaluate(() => innerHeight - 83);
  await page.mouse.move(handle.x + 20, handle.y + 20); await page.mouse.down();
  await page.mouse.move(handle.x + 60, bottom - 120, {steps: 4}); await page.waitForTimeout(250);
  const scrolled = () => page.locator('#playlist').evaluate(node => (node.closest('.is-whole-list-scrollable') || node).scrollTop);
  const middle = await scrolled();
  await page.mouse.move(handle.x + 60, bottom - 24, {steps: 4}); await page.waitForTimeout(300);
  const edge = await scrolled();
  await page.keyboard.press('Escape'); await page.mouse.move(handle.x + 20, handle.y + 20); await page.mouse.up();
  assert.equal(middle, 0, 'the middle of the list stays still');
  assert.ok(edge > 40, `the visible bottom edge scrolls (${edge})`);
});

test('the Remote delay reset keeps its label centered on 320px phones', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {remote: true});
  await page.setViewportSize({width: 320, height: 640});
  for (const language of ['zh', 'en', 'ja']) {
    const inset = await page.evaluate(language => {
      setLanguage(language);
      openPlaybackSheet({animate: false});
      const button = document.getElementById('remote-av-offset-reset-button'), box = button.getBoundingClientRect(), range = document.createRange();
      range.selectNodeContents(button);
      const text = range.getBoundingClientRect();
      return {left: text.left - box.left, right: box.right - text.right, lines: range.getClientRects().length};
    }, language);
    assert.ok(Math.abs(inset.left - inset.right) <= 1 && inset.lines === 1, `${language}: ${JSON.stringify(inset)}`);
  }
});

// The count's last characters stood under the first action in English and Japanese desktop columns, phones cut
// "History" to "His…" and the Remote put the count on a third line. Both lines are read whole everywhere now.
const listHeading = (page, id) => page.evaluate(async id => {
  await document.fonts.ready;
  for (let i = 0; i < 6; i += 1) await new Promise(requestAnimationFrame);
  const ink = node => { const range = document.createRange(); range.selectNodeContents(node); return range.getBoundingClientRect(); };
  const heading = document.getElementById(id), [title, count] = heading.children, tag = heading.parentElement.querySelector('.section-tag, .panel-tag');
  const box = heading.getBoundingClientRect(), beside = getComputedStyle(count).position !== 'absolute';
  const own = tag.dataset.listCount, small = own ?? heading.closest('.queue-card-heading')?.dataset.count, phone = heading.closest('.android-page-heading');
  // The count on the small line: whole on a phone line, clear of a desktop action that reaches up beside it.
  const smallEnd = () => {
    const style = getComputedStyle(own ? tag : heading.closest('.queue-card-heading'), '::after'), pen = document.createElement('canvas').getContext('2d');
    pen.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
    const gap = own ? parseFloat(style.marginInlineStart) : parseFloat(getComputedStyle(heading.parentElement).columnGap);
    return ('listCountOnly' in tag.dataset ? tag.getBoundingClientRect().left : ink(tag).right + gap) + pen.measureText(small).width;
  };
  const actions = heading.closest('.queue-card-head')?.querySelector('.queue-toolbar').getBoundingClientRect().left - 6;
  return {title: ink(title).right <= box.right + 0.5, count: beside ? ink(count).right <= box.right + 0.5 : small === count.textContent && smallEnd() <= (phone || !actions ? box.right + 1 : actions),
    lines: heading.parentElement.classList.contains('queue-panel-heading') ? Math.round(heading.parentElement.offsetHeight / 23) : 2};
}, id);
const whole = {title: true, count: true, lines: 2};
for (const [platform, sizes] of [['desktop', [[1024, 768], [1280, 800]]], ['android', [[393, 852], [360, 800], [320, 640]]], ['ios', [[375, 812], [320, 568]]], ['remote', [[393, 852], [360, 800], [320, 640]]]])
test(`Queue and History titles keep the whole count beside or below them, ${platform}`, {skip, timeout: 90000}, async t => {
  const remote = platform === 'remote', {page} = await open(t, chromium, remote ? 'android' : platform, {history: true, remote});
  await useShippedFont(page);
  await page.evaluate(() => { state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {}; });
  for (const view of ['queue', 'history']) {
    if (remote) await page.locator(`#${view}-view-button`).click();
    else await page.evaluate(view => activateHostWorkspace(view), view);
    for (const [width, height] of sizes) for (const language of ['zh', 'en', 'ja']) {
      await page.setViewportSize({width, height});
      await page.evaluate(language => { setLanguage(language); renderListHeader(Array(120), Array(120)); }, language);
      assert.deepEqual(await listHeading(page, remote ? 'list-title' : `workspace-${view}-heading`), whole, `${view} ${width}px ${language}`);
      // The shorter export label is enough here: the buttons keep their own inner space.
      if (platform === 'desktop') assert.deepEqual(await page.evaluate(view => [...new Set([...document.getElementById(`workspace-${view}-heading`).closest('.queue-card-head')
        .querySelectorAll('.toolbar-button')].filter(button => button.getClientRects().length).map(button => getComputedStyle(button).paddingInlineStart))], view), ['14px'], `${view} ${width}px ${language} buttons`);
    }
  }
});

// The system font size scales every size and line height; the shared tokens stand in for it.
const enlarge = page => page.evaluate(() => {
  const root = document.documentElement, css = getComputedStyle(root);
  for (const role of ['caption', 'help', 'passage', 'body', 'title', 'song', 'section', 'page', 'page-phone', 'card-title', 'list-title']) for (const name of [`--text-${role}`, `--text-${role}-line`]) {
    const size = parseFloat(css.getPropertyValue(name));
    if (size) root.style.setProperty(name, `${size * 1.3}px`);
  }
});
test('a phone with enlarged text keeps the history title and count whole', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {history: true});
  await page.setViewportSize({width: 360, height: 800});
  await page.evaluate(() => { setLanguage('zh'); activateHostWorkspace('history'); });
  const tight = () => page.evaluate(() => document.querySelector('.android-page-heading').hasAttribute('data-heading-tight'));
  assert.deepEqual([await listHeading(page, 'workspace-history-heading'), await tight()], [whole, false]);
  await enlarge(page);
  assert.deepEqual([await listHeading(page, 'workspace-history-heading'), await tight()], [whole, true]);
});

test('a Remote queue state wraps before enlarged text reaches the singer', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {history: true, remote: true});
  await page.setViewportSize({width: 360, height: 800});
  const state = () => page.evaluate(async () => {
    setLanguage('ja');
    const node = document.querySelector('.queue-item .queue-state'), row = node.closest('.queue-item'); node.textContent = '準備完了';
    for (let i = 0; i < 4; i += 1) await new Promise(requestAnimationFrame);
    const range = document.createRange(); range.selectNodeContents(node);
    const text = range.getBoundingClientRect(), main = row.querySelector('.queue-main').getBoundingClientRect();
    return {clear: text.right <= main.left && text.left >= row.getBoundingClientRect().left, rows: new Set([...range.getClientRects()].map(r => Math.round(r.top))).size};
  });
  assert.deepEqual(await state(), {clear: true, rows: 1});
  await enlarge(page);
  assert.deepEqual(await state(), {clear: true, rows: 2});
});

test("a phone browser's own bar takes the color of the Remote theme", {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'remote', {remote: true});
  for (const theme of ['dark', 'blue', 'light']) {
    const [bar, top] = await page.evaluate(theme => {
      applyTheme(theme);
      const probe = document.createElement('i'); document.body.append(probe);
      const color = value => { probe.style.color = value; return getComputedStyle(probe).color; };
      return [color(document.querySelector('meta[name="theme-color"]').content), color(getComputedStyle(document.documentElement).getPropertyValue('--bg-top'))];
    }, theme);
    assert.equal(bar, top, theme);
  }
});
