// Reading and pointing: text, wrapping, contrast and pointer feedback on the
// shipped Host, Remote and audience pages of a real native Host.
import assert from 'node:assert/strict';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {launch, open, prepareHost, settled, skip} from './browser/native_page.mjs';

before(prepareHost, {timeout: 300000});

test('the stage has no dark outline during a light countdown and no card inset in browser fullscreen', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  await page.setViewportSize({width: 900, height: 700});
  await page.waitForFunction(() => document.documentElement.dataset.hostColumns === 'compact');
  const frame = () => page.evaluate(() => { const s = getComputedStyle(elements.playerFrame); return s.backgroundImage + s.backgroundColor; });
  for (const theme of ['dark', 'blue', 'light']) {
    await page.evaluate(theme => { document.documentElement.dataset.theme = theme; ensurePlayerDelayOverlay().className = 'player-delay-overlay hidden'; }, theme);
    const idle = await frame();
    await page.evaluate(() => { ensurePlayerDelayOverlay().className = 'player-delay-overlay is-compact is-visible'; });
    if (theme !== 'light') assert.equal(await frame(), idle, `${theme}: the stage keeps its own surface`);
  }
  await settled(page);
  // The smoothed pixels of each corner lie between the page and the countdown, never below both.
  const {x, y, width, height} = await page.evaluate(() => elements.playerFrame.getBoundingClientRect().toJSON());
  for (const [cx, cy] of [[x, y], [x + width - 24, y], [x, y + height - 24], [x + width - 24, y + height - 24]]) {
    const png = (await page.screenshot({clip: {x: cx, y: cy, width: 24, height: 24}})).toString('base64');
    const [darkest, outside, inside] = await page.evaluate(async ([png, left, top]) => {
      const image = new Image(); image.src = 'data:image/png;base64,' + png; await image.decode();
      const c = Object.assign(document.createElement('canvas'), {width: 24, height: 24}).getContext('2d'); c.drawImage(image, 0, 0);
      const data = c.getImageData(0, 0, 24, 24).data, sum = (px, py) => { const i = (py * 24 + px) * 4; return data[i] + data[i + 1] + data[i + 2]; };
      const all = Array.from({length: 576}, (_, i) => sum(i % 24, i / 24 | 0)), far = near => near ? 23 : 0;
      return [Math.min(...all), sum(far(!left), far(!top)), sum(far(left), far(top))];
    }, [png, cx === x, cy === y]);
    assert.ok(darkest >= Math.min(outside, inside) - 24, `no dark arc in the corner at ${Math.round(cx)},${Math.round(cy)}: ${darkest} beside ${outside} and ${inside}`);
  }
  await page.evaluate(() => {
    const button = Object.assign(document.createElement('button'), {id: 'fullscreen-probe', textContent: 'full'});
    button.style.cssText = 'position:fixed;inset:0 auto auto 0;z-index:2147483647';
    button.onclick = () => elements.playerPanel.requestFullscreen().then(() => button.remove());
    document.body.append(button);
  });
  await page.locator('#fullscreen-probe').click();
  await page.waitForFunction(() => document.fullscreenElement === elements.playerPanel);
  assert.deepEqual(await page.evaluate(() => {
    const {x, y, width, height} = elements.playerFrame.getBoundingClientRect();
    return [x, y, width === innerWidth, height === innerHeight];
  }), [0, 0, true, true]);
});

const rgb = value => value.match(/[\d.]+/g).slice(0, 3).map(Number);
function contrast(a, b) {
  const luminance = color => rgb(color).map(c => c / 255).map(c => c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4)
    .reduce((sum, c, i) => sum + c * [.2126, .7152, .0722][i], 0);
  const [x, y] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (x + .05) / (y + .05);
}

test('error sentences stay readable on their panel in every theme on Host and Remote', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const cases = [
    [host.base, [['app-toast is-error'], ['bbdown-login-message is-error'], ['search-message is-error'], ['gatcha-message is-error'], ['', 'cast-error'], ['', 'ktv-host-session-error'], ['', 'network-status-button', 'network-status']]],
    [host.base + '/remote', [['app-toast is-error'], ['message error'], ['tag-browser-message is-error'], ['gatcha-message is-error'], ['', 'ear-monitor-error'], ['', 'ktv-remote-error'], ['is-error', 'remote-rescan-status']]],
  ];
  for (const [url, samples] of cases) {
    const context = await browser.newContext({viewport: {width: 1280, height: 800}});
    if (url === host.base) await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    const page = await context.newPage();
    await page.goto(url);
    await page.waitForFunction(() => typeof state !== 'undefined' && document.styleSheets.length > 5);
    for (const theme of ['light', 'dark', 'blue']) {
      const colors = await page.evaluate(([theme, samples]) => {
        document.documentElement.dataset.theme = theme;
        const surface = `rgb(${getComputedStyle(document.documentElement).getPropertyValue('--modal-surface-rgb')})`;
        return samples.map(([name, id, parent]) => {
          // A fresh node avoids hidden ancestors; the real id owner steps aside for the reading.
          const owners = [id, parent].filter(Boolean).map(value => document.getElementById(value)), node = document.createElement('p');
          owners.forEach(owner => { owner.dataset.id = owner.id; owner.id = ''; });
          node.className = name; if (id) node.id = id;
          let host = node;
          if (parent) { host = document.createElement('div'); host.id = parent; host.dataset.poor = 'true'; host.append(node); }
          node.style.transition = 'none'; document.body.append(host);
          const color = getComputedStyle(node).color; host.remove();
          owners.forEach(owner => { owner.id = owner.dataset.id; delete owner.dataset.id; });
          return {sample: id || name, color, surface};
        });
      }, [theme, samples]);
      for (const {sample, color, surface} of colors) assert.ok(contrast(color, surface) >= 4.5, `${theme} ${sample}: ${color} on ${surface} is ${contrast(color, surface).toFixed(2)}`);
    }
    await context.close();
  }
});

test('the unfilled part of every slider stays visible in Dark and Blue on Host and Remote', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const sliders = {
    [host.base]: ['volume-slider', 'gatcha-pool-weight-slider', 'cache-limit-slider', 'advance-delay-slider'],
    [host.base + '/remote']: ['remote-volume-slider', 'gatcha-pool-weight-slider'],
  };
  for (const [url, ids] of Object.entries(sliders)) {
    const context = await browser.newContext({viewport: {width: 1280, height: 800}});
    if (url === host.base) await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    const page = await context.newPage();
    await page.goto(url);
    await page.waitForFunction(() => typeof state !== 'undefined' && document.styleSheets.length > 5);
    for (const theme of ['light', 'dark', 'blue']) {
      const surface = await page.evaluate(([theme, ids]) => {
        document.documentElement.dataset.theme = theme;
        document.getElementById('slider-probe')?.remove();
        const probe = document.createElement('div'), color = `rgb(${getComputedStyle(document.documentElement).getPropertyValue('--modal-surface-rgb')})`;
        probe.id = 'slider-probe'; probe.style.cssText = `position:fixed;inset:0;z-index:2147483647;background:${color}`;
        probe.append(...ids.map((id, index) => {
          const source = document.getElementById(id), row = document.createElement('div'), slider = source.cloneNode();
          if (source.closest('.volume-control')) row.className = 'volume-control';
          row.style.cssText = `position:absolute;left:0;top:${index * 50}px;width:240px;height:44px`;
          slider.style.cssText = '--range-fill-percent:0%;--slider-progress:0%;display:block;width:240px;height:44px;margin:0';
          slider.value = slider.min; row.append(slider); return row;
        }));
        (document.querySelector('dialog[open]') || document.body).append(probe);
        return color;
      }, [theme, ids]);
      const image = (await page.screenshot({clip: {x: 0, y: 0, width: 240, height: ids.length * 50}})).toString('base64');
      const tracks = await page.evaluate(async ([image, count]) => {
        const picture = new Image(); picture.src = 'data:image/png;base64,' + image; await picture.decode();
        const canvas = document.createElement('canvas'); canvas.width = picture.width; canvas.height = picture.height;
        const paint = canvas.getContext('2d'); paint.drawImage(picture, 0, 0);
        return Array.from({length: count}, (_, index) => `rgb(${[...paint.getImageData(180, index * 50 + 22, 1, 1).data].slice(0, 3)})`);
      }, [image, ids.length]);
      tracks.forEach((track, index) => {
        const ratio = contrast(track, surface), name = `${theme} ${ids[index]}: ${track} on ${surface} is ${ratio.toFixed(2)}`;
        assert.ok(ratio >= (theme === 'light' ? 1.1 : 1.5), name);
      });
    }
    await context.close();
  }
});

test('artwork that fails to load leaves a themed placeholder on Host and Remote', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  for (const url of [host.base, host.base + '/remote']) {
    const context = await browser.newContext({viewport: {width: 1280, height: 800}});
    if (url === host.base) await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    await context.route('https://i0.hdslb.com/**', route => route.abort());
    const page = await context.newPage();
    await page.goto(url);
    await page.waitForFunction(() => typeof state !== 'undefined' && typeof searchDetailController !== 'undefined' && searchDetailController);
    await page.evaluate(() => {
      const item = {bvid: 'BV17x411w7KC', title: 'Missing artwork', url: 'https://www.bilibili.com/video/BV17x411w7KC', cover_url: 'https://i0.hdslb.com/missing.jpg'};
      const probe = document.createElement('div'); probe.id = 'artwork-probe'; probe.append(typeof createSearchResultItem === 'function' ? createSearchResultItem(item) : createSearchResultCover(item));
      const avatar = document.createElement('img'); avatar.className = 'follow-browser-avatar'; avatar.src = 'https://i0.hdslb.com/avatar.jpg'; probe.append(avatar);
      document.body.append(probe); probe.querySelector('.search-result-cover img').loading = 'eager'; searchDetailController.open(item);
    });
    const failed = () => {
      const result = document.querySelector('#artwork-probe .search-result-cover'), detail = document.querySelector('.song-detail-cover img');
      return result.querySelector('.search-result-cover-fallback')?.textContent && !result.querySelector('img')
        && getComputedStyle(detail).visibility === 'hidden' && getComputedStyle(document.querySelector('#artwork-probe .follow-browser-avatar')).display === 'none';
    };
    await page.waitForFunction(failed, null, {timeout: 5000}).catch(() => assert.fail(`${url}: the browser's broken-picture marks are still shown`));
    for (const theme of ['dark', 'blue']) {
      const [cover, surface] = await page.evaluate(theme => {
        document.documentElement.dataset.theme = theme;
        const panel = getComputedStyle(document.documentElement).getPropertyValue('--modal-surface-rgb').split(',').map(Number);
        const rating = document.createElement('div'); rating.className = 'rating-cover'; document.body.append(rating);
        const over = node => { const [r, g, b, a = 1] = getComputedStyle(node).backgroundColor.match(/[\d.]+/g).map(Number);
          return `rgb(${panel.map((value, i) => value * (1 - a) + [r, g, b][i] * a)})`; };
        const covers = [document.querySelector('.song-detail-cover'), rating].map(over); rating.remove();
        return [covers, `rgb(${panel})`];
      }, theme);
      cover.forEach(color => assert.ok(contrast(color, surface) < 1.5, `${theme} cover ${color} glares on ${surface}`));
    }
    await context.close();
  }
});

test('compact request cards split a name between words before inside one', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android');
  const lines = await page.evaluate(async names => {
    const grid = document.createElement('div'); grid.style.cssText = 'position:fixed;inset:0 auto auto 0;z-index:9999';
    for (const name of names) {
      const title = document.createElement('div'); title.className = 'tag-browser-tag-name'; title.textContent = name;
      title.style.cssText = 'width:76px;font-size:14px;font-weight:700'; grid.append(title);
    }
    document.body.append(grid);
    await document.fonts.ready;
    for (let i = 0; i < 4; i += 1) await new Promise(requestAnimationFrame);
    const read = [...grid.children].map(title => [...title.querySelectorAll('.request-card-title-line')].map(line => line.firstChild.textContent ?? line.textContent));
    grid.remove();
    return read;
  }, ['Alan Walker', 'ALI PROJECT', '华语经典KTV', 'Aimer', 'Supercalifragilistic', '初音未来应援团', '宝可梦音乐馆', '動画歌曲收藏室', 'ひなたカラオケ']);
  assert.deepEqual(lines.slice(0, 4), [['Alan ', 'Walker'], ['ALI ', 'PROJECT'], ['华语经典', 'KTV'], ['Aimer', '']]);
  // One long word still fills the first line.
  assert.ok(lines[4][0].length > 5 && lines[4].join('') === 'Supercalifragilistic', JSON.stringify(lines[4]));
  // Names without spaces break between words, and no line holds a single character.
  assert.deepEqual(lines.slice(5, 8), [['初音未来', '应援团'], ['宝可梦', '音乐馆'], ['動画歌曲', '收藏室']]);
  assert.ok(lines[8].join('') === 'ひなたカラオケ' && lines[8][1].length > 1, JSON.stringify(lines[8]));
});

test('every enabled action on a phone answers a press', {skip, timeout: 120000}, async t => {
  const {host, browser} = await launch(t, chromium);
  await host.api('/api/session-users/add', {name: 'Kai'});
  for (const [url, theme] of [['/', 'dark'], ['/', 'light'], ['/remote', 'blue']]) {
    const context = await browser.newContext({viewport: {width: 390, height: 844}, hasTouch: true, isMobile: true});
    if (url === '/') await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    await context.addInitScript(theme => localStorage.setItem('bilikara.ui.theme', theme), theme);
    await context.route(host.base + '/', async route => { const response = await route.fetch();
      return route.fulfill({response, body: (await response.text()).replace('<html', '<html data-host-platform="ios"')}); });
    const page = await context.newPage(), cdp = await context.newCDPSession(page);
    await page.goto(host.base + url);
    await page.waitForFunction(() => typeof state !== 'undefined' && document.styleSheets.length > 5 && state.data);
    if (url === '/remote') await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Kai', claim: true})));
    await page.addStyleTag({content: '*, *::before, *::after { transition: none !important; animation: none !important; }'});
    await cdp.send('DOM.enable'); await cdp.send('CSS.enable');
    const silent = [], flat = [], seen = new Set(), raised = value => JSON.parse(value)[0][1].split(/,(?![^(]*\))/).map(layer => layer.trim()).filter(layer => layer !== 'none' && !layer.includes('inset') && !/^rgba\([^)]*, 0\)/.test(layer));
    for (const view of url === '/' ? ['playback', 'queue', 'history', 'request', 'users', 'my', 'settings'] : ['page']) {
      if (url === '/') await page.evaluate(view => activateHostWorkspace(view), view);
      await page.waitForTimeout(400);
      const count = await page.evaluate(() => [...document.querySelectorAll('button')].filter(node => {
        delete node.dataset.press;
        return node.getClientRects().length && !node.disabled && !node.closest('[inert]') && node.getAttribute('aria-disabled') !== 'true' && node.checkVisibility({opacityProperty: true, visibilityProperty: true})
          && !node.matches('.queue-drag-handle, .queue-current-drag-handle');
      }).map((node, index) => { node.dataset.press = index; }).length);
      const {root: documentNode} = await cdp.send('DOM.getDocument', {depth: 0});
      for (let index = 0; index < count; index++) {
        const read = () => page.evaluate(index => { const node = document.querySelector(`[data-press="${index}"]`), paint = target => { const style = getComputedStyle(...target); return [style.backgroundColor, style.boxShadow, style.borderTopColor, style.filter, style.opacity]; };
          return [node.id || node.className || node.textContent.trim(), JSON.stringify([[node], [node, '::before'], [node.parentElement]].map(paint))]; }, index);
        const {nodeId} = await cdp.send('DOM.querySelector', {nodeId: documentNode.nodeId, selector: `[data-press="${index}"]`});
        const [name, rest] = await read(); if (seen.has(name)) continue; seen.add(name);
        await cdp.send('CSS.forcePseudoState', {nodeId, forcedPseudoClasses: ['active']});
        const [, held] = await read(); if (held === rest) silent.push(`${view} ${name}`);
        if (raised(rest).some(layer => !raised(held).includes(layer))) flat.push(`${view} ${name}: ${raised(rest)}`);
        await cdp.send('CSS.forcePseudoState', {nodeId, forcedPseudoClasses: []});
      }
    }
    if (url === '/') assert.equal(await page.evaluate(() => document.documentElement.dataset.hostLayout), 'portrait');
    assert.deepEqual(silent, [], `${url} ${theme}`);
    assert.deepEqual(flat, [], `${url} ${theme}: a pressed surface keeps the shadow it rests on`);
    assert.ok(seen.size >= (url === '/' ? 25 : 10), `${url} covers the page: ${seen.size}`);
    await context.close();
  }
});

test('Japanese confirmations end on a phrase and keep a number with its counter', {skip, timeout: 90000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const page = await browser.newPage({viewport: {width: 360, height: 780}, locale: 'ja'});
  await page.addInitScript(() => localStorage.setItem('bilikara.ui.language', 'ja'));
  await page.goto(host.base + '/remote');
  await page.waitForFunction(() => typeof t === 'function' && document.documentElement.lang.startsWith('ja') && document.styleSheets.length > 5);
  const found = await page.evaluate(async () => {
    await document.fonts.ready;
    const texts = [...['service.clearCacheConfirm', 'service.resetPlayerConfirm', 'list.clearConfirm', 'history.clearConfirm'].map(key => [key, t(key)]),
      ...['夜に駆ける', 'アイドル', 'シャルル', '残酷な天使のテーゼ', '踊り子'].flatMap(title => [['duplicate', t('request.duplicateSession', {title, count: 2})], ['move', t('remote.queueOrderMessage', {title, index: 3})]])];
    const problems = [], box = document.createElement('p');
    box.className = 'confirm-text'; box.style.cssText = 'position:fixed;left:0;top:0;margin:0;font-size:14px';
    document.body.append(box);
    for (const [name, text] of texts) for (let width = 220; width <= 320; width += 20) {
      box.style.width = `${width}px`; box.textContent = text;
      const node = box.firstChild, lines = []; let top = null;
      for (let index = 0; index < text.length; index++) {
        const range = document.createRange(); range.setStart(node, index); range.setEnd(node, index + 1);
        const rect = [...range.getClientRects()].pop();
        if (!rect?.width) { if (lines.length) lines[lines.length - 1] += text[index]; continue; }
        if (top === null || rect.top > top + 4) { lines.push(''); top = rect.top; }
        lines[lines.length - 1] += text[index];
      }
      if (lines.length > 1 && lines.at(-1).trim().length < 4) problems.push(`${name} ${width}: ${lines.at(-1)}`);
      if (lines.some((line, index) => index && /^(?:回|番目)/.test(line) && /\d\s*$/.test(lines[index - 1]))) problems.push(`${name} ${width}: number split`);
    }
    box.remove();
    return problems;
  });
  assert.deepEqual(found, []);
});

test('a 24-character singer and a one-word title stay inside the page and beside the row menu', {skip, timeout: 90000}, async t => {
  const {host, browser} = await launch(t, chromium);
  for (const [entry, width, height, row, main] of [['/', 1440, 900, '.song-item', '.song-main'], ['/', 700, 600, '.song-item', '.song-main'], ['/remote', 360, 740, '.queue-item', '.queue-main'], ['/remote', 320, 640, '.queue-item', '.queue-main']]) {
    const context = await browser.newContext({viewport: {width, height}});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    const page = await context.newPage();
    await page.goto(host.base + entry);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    const rows = await page.evaluate(async ([row, main]) => {
      state.eventSource?.close();
      await document.fonts.ready;
      const song = (i, requester_name, display_title) => ({id: `long-${i}`, item_incarnation_id: `long-${i}`, display_title, requester_name, cache_status: 'ready', audio_variants: []});
      const songs = [song(0, 'W'.repeat(24), 'Karaoke_Version_'.repeat(8)), song(1, '超级无敌爱唱歌的小可爱同学今天也要加油唱到天亮呀', '残酷な天使のテーゼ '.repeat(8)), song(2, 'Leo', 'A')];
      if (typeof renderQueue === 'function') renderQueue(songs); else { activateHostWorkspace('queue'); renderPlaylist(songs, null, state.data.cache_policy); }
      // Measured at once: a snapshot still on its way replaces these rows.
      return [...document.querySelectorAll(row)].map(node => {
        const box = selector => node.querySelector(selector).getBoundingClientRect();
        const menu = box('.menu-toggle'), name = box('.requester-meta'), title = node.querySelector(`${main} h3`);
        return {sameLine: menu.top < name.bottom && name.top < menu.bottom, clear: name.right <= menu.left, wide: title.scrollWidth - title.clientWidth, column: menu.right, page: document.documentElement.scrollWidth - innerWidth};
      });
    }, [row, main]);
    assert.equal(rows.length, 3, entry);
    for (const item of rows) assert.ok(item.sameLine && item.clear && item.wide <= 1 && Math.abs(item.column - rows[2].column) < 1 && item.page <= 0, `${entry} ${width}px ${JSON.stringify(rows)}`);
    await context.close();
  }
});

test('the row menu, page number field and login button keep their fills and edges in dark themes', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  for (const entry of ['/', '/remote']) {
    const context = await browser.newContext({viewport: {width: 393, height: 852}});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    const page = await context.newPage();
    await page.goto(host.base + entry);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    const menu = await page.evaluate(() => ['light', 'dark', 'blue'].map(theme => {
      document.documentElement.dataset.theme = theme;
      const row = document.createElement('div'); row.className = 'song-actions media-row-actions menu-content';
      row.innerHTML = '<button class="icon-button secondary-button queue-move-button" style="transition:none">↓</button><button class="secondary-button" style="transition:none">Next</button>';
      document.body.append(row);
      const [move, next] = [...row.children].map(node => getComputedStyle(node).backgroundColor);
      row.firstChild.disabled = true; const {opacity, cursor} = getComputedStyle(row.firstChild); row.remove();
      return [move === next, opacity, cursor];
    }));
    assert.deepEqual(menu, Array(3).fill([true, '0.48', 'not-allowed']), `${entry}: move buttons match the other row menu actions and dim at the ends of the queue`);
    const refresh = await page.evaluate(() => {
      const button = document.getElementById('presentation-refresh-button'); if (!button) return '0.48';
      button.style.transition = 'none'; button.disabled = true; button.classList.remove('is-loading');
      return getComputedStyle(button).opacity;
    });
    assert.equal(refresh, '0.48', 'the display refresh button dims while displays are unsupported');
    const edges = await page.evaluate(() => ['dark', 'blue'].flatMap(theme => {
      document.documentElement.dataset.theme = theme;
      const pager = document.createElement('div'); pager.className = 'result-pager'; pager.innerHTML = '<input>'; document.body.append(pager);
      const field = getComputedStyle(pager.firstChild), login = document.getElementById('bbdown-login-button');
      return [field.borderTopWidth + field.borderTopStyle, login ? /inset/.test(getComputedStyle(login).boxShadow) : true];
    }));
    assert.deepEqual(edges, ['1pxsolid', true, '1pxsolid', true], `${entry}: page number field and login button edges`);
    await context.close();
  }
});

for (const platform of ['android', 'ios']) test(`${platform} Host shows the whole rating dialog on a phone held sideways`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, platform);
  for (const [width, height] of [[844, 390], [800, 360]]) {
    await page.setViewportSize({width, height});
    const box = await page.evaluate(async () => {
      document.querySelector('.rating-modal')?.remove();
      openRatingPrompt({id: 'rate-1', play_id: 'rate-1', bvid: 'BV17x411w7KC', title: '【4K60帧】残酷な天使のテーゼ 新世纪福音战士 OP 完整版 高桥洋子 中日字幕 卡拉OK双音轨修复版', owner_name: 'Uploader', owner_mid: 42, url: 'https://www.bilibili.com/video/BV17x411w7KC'}, {manual: true});
      await Promise.all([document.fonts.ready, new Promise(resolve => setTimeout(resolve, 350))]);
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished));
      const body = document.querySelector('.rating-body'), song = body.querySelector('[data-rating-content]');
      body.querySelector('.rating-message')?.remove(); // Why this fixture cannot be rated; it takes a line of its own.
      const rect = selector => body.querySelector(selector).getBoundingClientRect(), actions = rect('.rating-actions');
      return {hidden: body.scrollHeight - body.clientHeight + song.scrollHeight - song.clientHeight, cover: rect('.song-detail-cover').bottom <= actions.top, stars: rect('.rating-stars').bottom <= actions.top};
    });
    assert.deepEqual(box, {hidden: 0, cover: true, stars: true}, `${width}x${height}`);
  }
});

// A lost connection used to show the engine's own English words in every language.
test('a request the browser gives up on is explained in the interface language', {skip, timeout: 120000}, async t => {
  for (const engine of [chromium, webkit]) for (const remote of [false, true]) {
    const {page} = await open(t, engine, 'desktop', {remote});
    await page.route('**/api/ui-offline', route => route.abort());
    const shown = await page.evaluate(async remote => {
      const show = async request => { try { await request(); } catch (error) { setAppMessage(error.message, true); }
        return (elements.toastMessage || elements.appToast).textContent; };
      const read = {};
      for (const language of ['zh', 'en', 'ja']) {
        setLanguage(language);
        read[language] = {offline: await show(() => apiPost('/api/ui-offline')), stopped: await show(() => fetch('/api/state', {signal: AbortSignal.abort()})),
          expected: [t(remote ? 'remote.connectionOfflineToast' : 'error.requestFailed'), t('error.requestTimeout')]};
        // Places that keep an error beside their own controls instead of the toast.
        if (!remote) await fetch('/api/ui-offline').catch(error => {
          setGatchaMessage(error.message, true); poolConfigSetMessage(error.message, true);
          read[language].inline = [elements.gatchaMessage, elements.poolConfigMessage].map(node => node.textContent);
        });
      }
      return read;
    }, remote);
    for (const [language, {offline, stopped, expected, inline = [expected[0], expected[0]]}] of Object.entries(shown)) {
      assert.deepEqual([offline, stopped], expected, `${engine.name()} ${remote ? 'Remote' : 'Host'} ${language}`);
      assert.deepEqual(inline, [expected[0], expected[0]], `${engine.name()} ${language} beside the control`);
    }
  }
});

// Catalog maintenance: unreadable grey cards in Dark and Blue, a bare search field,
// "none" beside a failure, and a confirm button cut off in longer languages.
test('catalog tools stay readable and keep their confirm action in every theme and language', {skip, timeout: 90000}, async t => {
  for (const platform of ['android', 'desktop']) {
    const {page} = await open(t, chromium, platform);
    await page.route('**/api/admin-*/**', route => route.abort());
    await page.evaluate(() => { setDeveloperMode(true); state.bilikaraSecret = 'fixture'; });
    await page.locator(platform === 'android' ? '[data-android-page="request"]' : '#work-rail-request').click();
    await page.locator('[data-request-view="discover"]').click();
    for (const theme of ['dark', 'blue', 'light']) for (const language of ['en', 'ja']) {
      const view = await page.evaluate(async ([theme, language]) => {
        document.documentElement.dataset.theme = theme; setLanguage(language);
        const settle = async () => { for (let i = 0; i < 4; i += 1) await new Promise(requestAnimationFrame); };
        const pen = document.createElement('canvas').getContext('2d', {willReadFrequently: true});
        const solid = (...colors) => { pen.fillStyle = '#000'; pen.fillRect(0, 0, 1, 1); for (const color of colors) { pen.fillStyle = color; pen.fillRect(0, 0, 1, 1); } return [...pen.getImageData(0, 0, 1, 1).data].slice(0, 3); };
        const light = rgb => { const [r, g, b] = rgb.map(v => v / 255 <= .04045 ? v / 255 / 12.92 : ((v / 255 + .055) / 1.055) ** 2.4); return .2126 * r + .7152 * g + .0722 * b; };
        const ratio = (a, b) => { const [hi, lo] = [light(a), light(b)].sort((x, y) => y - x); return (hi + .05) / (lo + .05); };
        const tool = name => document.querySelector(`[data-catalog-tool="${name}"]`).click();
        tool('maintenance'); await settle();
        const card = document.querySelector('.maintenance-job-card'), base = getComputedStyle(document.documentElement).getPropertyValue('--bg').trim();
        const fill = solid(base, getComputedStyle(card).backgroundColor), text = ratio(solid(base, getComputedStyle(card).backgroundColor, getComputedStyle(card.querySelector('p')).color), fill);
        tool('blacklist');
        const field = document.querySelector('.blacklist-search-form input'), panel = document.querySelector('[data-blacklist-view]'), failed = () => panel.querySelector('[data-blacklist-message]').textContent === t('error.requestFailed');
        for (const limit = performance.now() + 5000; !failed() && performance.now() < limit;) await settle();
        await settle();
        const blacklist = {radius: getComputedStyle(field).borderTopLeftRadius, height: field.offsetHeight, error: failed(), none: Boolean(panel.querySelector('.search-empty'))};
        openDeveloperTagResetModal({bvid: 'BV1xx411c7mD', fields: {bvid: 'BV1xx411c7mD', mid: '123456789', title: 'Fixture'}}, 'delete-entry'); await settle();
        const dialog = document.querySelector('.developer-tag-reset-card').getBoundingClientRect(), inside = [...document.querySelectorAll('.developer-tag-reset-card button:not(.hidden)')].every(node => { const box = node.getBoundingClientRect(); return box.left >= dialog.left && box.right <= dialog.right && box.top >= dialog.top && box.bottom <= dialog.bottom; });
        closeDeveloperTagResetModal(); return {text: Math.round(text * 100) / 100, blacklist, inside};
      }, [theme, language]);
      assert.ok(view.text >= 4.5 && view.inside, JSON.stringify({platform, theme, language, view}));
      assert.deepEqual(view.blacklist, {radius: '14px', height: 44, error: true, none: false}, JSON.stringify({platform, theme, language}));
    }
  }
});

for (const engine of [chromium, webkit]) {
  test(engine.name() + ' landscape tablets keep a control row on one line when it fits and the picture near full width', {skip, timeout:60000}, async t => {
    const {page} = await open(t, engine, engine === webkit ? 'ios' : 'android');
    for (const [width, height] of [[1112,834],[1138,712],...Array.from({length:10}, (_, index) => [1024, 680 + index * 12])]) {
      await page.setViewportSize({width, height});
      await page.waitForFunction(() => document.documentElement.dataset.hostColumns === 'two');
      const view = await page.evaluate(async () => {
        const title = 'YOASOBI「夜に駆ける」 Official Music Video 完整歌词字幕版';
        state.data.current_item = {...state.data.current_item, display_title: title}; setTextContent(elements.currentTitleText, title);
        schedulePersistentStageMeasurement();
        for (let index = 0; index < 4; index += 1) await new Promise(requestAnimationFrame);
        const style = getComputedStyle(elements.playerPanel), column = elements.playerPanel.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight);
        const rows = [...elements.stageExtendedControls.children].filter(node => node.offsetHeight).map(panel => {
          const [copy, controls] = [...panel.children].map(node => node.getBoundingClientRect());
          return {id: panel.id, inline: controls.top < copy.bottom && copy.top < controls.bottom,
            fits: copy.width + parseFloat(getComputedStyle(panel).columnGap) + controls.width <= panel.clientWidth + 1};
        });
        const tray = document.querySelector('.stage-control-tray');
        return {rows, shown: tray.scrollHeight <= tray.clientHeight + 1, gap: column - elements.playerFrame.getBoundingClientRect().width, lines: elements.currentTitle.dataset.visibleLines};
      });
      const evidence = JSON.stringify({width, height, view});
      assert.ok(view.rows.length >= 3 && view.rows.every(row => row.inline === row.fits), evidence);
      if (width > 1100) assert.ok(view.rows.filter(row => row.inline).length >= 2, evidence);
      assert.equal(view.lines, '2', evidence);
      // The picture gives up at most the 16px of height that let every row show.
      assert.ok(view.gap * 9 / 16 <= (view.shown ? 17 : 1), evidence);
    }
  });
}

test('the mouse pointer tells usable, unavailable and busy controls apart, and segments answer hover in place', {skip, timeout: 90000}, async t => {
  const {host, browser} = await launch(t, chromium);
  for (const client of ['/', '/remote']) {
    const context = await browser.newContext({viewport: {width: 1440, height: 900}});
    if (client === '/') await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    const page = await context.newPage();
    await page.goto(host.base + client);
    await page.waitForFunction(() => typeof state !== 'undefined' && document.styleSheets.length > 5 && state.data && t('error.requestTimeout') !== 'error.requestTimeout');
    const wrong = await page.evaluate(() => {
      const cursor = node => getComputedStyle(node).cursor, name = node => `${node.tagName.toLowerCase()}#${node.id}.${node.className} ${node.disabled ? 'disabled' : 'enabled'} ${cursor(node)}`;
      // A song badge without a drag to offer is a status mark, and the restart hint is a sentence.
      const controls = [...document.querySelectorAll('button, select, summary, input[type="checkbox"], input[type="radio"]')].filter(node => !node.matches('.queue-current-drag-handle:disabled, .is-hint > *, .window-control-button'));
      const listed = controls.filter(node => node.disabled ? !['not-allowed', 'progress'].includes(cursor(node)) : ['default', 'auto', 'not-allowed'].includes(cursor(node))).map(name);
      const sample = document.body.appendChild(Object.assign(document.createElement('button'), {disabled: true})); sample.setAttribute('aria-busy', 'true');
      if (cursor(sample) !== 'progress') listed.push('busy ' + cursor(sample)); sample.remove();
      return {listed, count: controls.length};
    });
    assert.ok(wrong.count > 40, `${client}: ${wrong.count} controls`);
    assert.deepEqual(wrong.listed, [], client);
    if (client !== '/') continue;
    const tab = page.locator('.request-subview-tabs > button:not([aria-selected="true"])').first();
    await tab.waitFor({state: 'visible'});
    for (const theme of ['light', 'dark', 'blue']) {
      await page.evaluate(theme => { document.documentElement.dataset.theme = theme; }, theme);
      await page.mouse.move(1, 1); await page.waitForTimeout(240);
      const read = () => tab.evaluate(node => { const box = node.getBoundingClientRect(), probe = document.body.appendChild(document.createElement('i')); probe.style.color = 'var(--ink)'; const ink = getComputedStyle(probe).color; probe.remove(); return {color: getComputedStyle(node).color, ink, box: [box.x, box.y, box.width, box.height]}; });
      const rest = await read(); await tab.hover(); await page.waitForTimeout(240); await tab.evaluate(node => Promise.allSettled(node.getAnimations({subtree: true}).map(a => a.finished))); const hover = await read();
      assert.notEqual(rest.color, hover.color, `${theme}: a waiting segment answers the pointer`);
      assert.equal(hover.color, hover.ink, theme); assert.deepEqual(hover.box, rest.box, `${theme}: without moving`);
    }
  }
});

test('an unused Host points to Session Users, and the idle Remote dock shows its whole sentence', {skip, timeout: 90000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const context = await browser.newContext({viewport: {width: 1280, height: 720}});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  const page = await context.newPage();
  await page.goto(host.base + '/');
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data && t('error.requestTimeout') !== 'error.requestTimeout');
  await page.evaluate(() => { setLanguage('en'); activateHostWorkspace('request'); activateRequestSubview('quick'); });
  const entry = page.locator('#requester-empty-button');
  await entry.waitFor({state: 'visible'});
  const shape = await entry.evaluate(button => {
    const mark = getComputedStyle(button, '::after'), text = document.createRange(); text.selectNodeContents(button);
    const notice = document.getElementById('request-session-user-notice');
    return {width: mark.width, height: mark.height, edge: mark.borderRightWidth, gap: parseFloat(mark.marginLeft), textLeft: text.getBoundingClientRect().left - button.getBoundingClientRect().left, bounds: button.getBoundingClientRect().height, notice: getComputedStyle(notice).textAlign};
  });
  assert.ok(shape.width === '8px' && shape.height === '8px' && shape.edge === '2px' && shape.gap > 40 && shape.textLeft < 20 && shape.bounds === 44 && shape.notice === 'center',
    `the row leads somewhere and its hint is centred: ${JSON.stringify(shape)}`);
  await entry.click();
  await page.waitForFunction(() => document.activeElement?.id === 'session-user-input');
  await page.evaluate(() => { activateHostWorkspace('request'); document.getElementById('requester-empty-button').hidden = true; });
  assert.equal(await entry.isVisible(), false, 'the row still hides once somebody is added');

  const remote = await browser.newPage({viewport: {width: 360, height: 740}});
  await remote.goto(host.base + '/remote');
  await remote.waitForFunction(() => typeof state !== 'undefined' && document.styleSheets.length > 5 && state.data && state.translationsLoaded
    && document.getElementById('playback-dock').classList.contains('is-idle'));
  for (const language of ['zh', 'en', 'ja']) {
    const dock = await remote.evaluate(async language => {
      setLanguage(language);
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const text = document.querySelector('#playback-dock-title .playback-dock-marquee-text'), cover = document.querySelector('.playback-dock-cover').getBoundingClientRect();
      return {text: text.textContent, over: text.scrollWidth - text.clientWidth, cover: [cover.width, cover.height]};
    }, language);
    assert.ok(dock.text && dock.over <= 0, `${language}: the idle sentence fits at 360px: ${JSON.stringify(dock)}`);
    assert.deepEqual(dock.cover, [46, 46], `${language}: no picture, no 16:9 gap`);
  }
});

test('a queue title never leaves one character on its last line', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  // A queue row whose title is one character too long for the line.
  const last = await page.evaluate(() => ['song-title', 'queue-current-title', 'history-title'].map(name => {
    const title = document.body.appendChild(document.createElement('h3')), text = document.createRange();
    title.className = name;
    title.textContent = '千本桜 feat.初音ミク';
    title.style.cssText = 'position:fixed;top:0;left:0;flex:none;width:max-content;';
    title.style.width = `${title.getBoundingClientRect().width - 4}px`;
    text.setStart(title.firstChild, 0); text.setEnd(title.firstChild, 1); const one = text.getBoundingClientRect().width;
    text.selectNodeContents(title); const lines = [...text.getClientRects()];
    title.remove();
    return {name, lines: lines.length, characters: lines.at(-1).width / one};
  }));
  for (const title of last) assert.ok(title.lines === 2 && title.characters > 1.5, JSON.stringify(title));
});

test('clicking a delay or key value only edits it on the Host and the Remote', {skip, timeout: 90000}, async t => {
  for (const [platform, fields] of [['desktop', ['#av-offset-input', '#key-shift-input']], ['remote', ['#remote-av-offset-input', '#remote-key-shift-input']]]) {
    const {page} = await open(t, chromium, platform, {history: true, remote: platform === 'remote'});
    if (platform === 'remote') await page.evaluate(() => { if (!openPlaybackSheet({animate: false})) throw Error('sheet unavailable'); });
    for (const field of fields) {
      const input = page.locator(field);
      await input.evaluate(node => { node.disabled = false; node.scrollIntoView({block: 'center'}); });
      await settled(page);
      const {x, y, width, height} = await input.boundingBox(), before = await input.inputValue();
      // The browser's own arrows sit at the right end, upper and lower half.
      for (const share of [.25, .75]) await page.mouse.click(x + width - 5, y + height * share);
      assert.equal(await input.inputValue(), before, `${platform} ${field}`);
      assert.equal(await input.evaluate(node => node === document.activeElement), true, field);
    }
  }
});

test('waiting songs keep the current song\'s badge size and title inset in a narrow window', {skip, timeout: 90000}, async t => {
  for (const [platform, width, height] of [['desktop', 700, 600], ['ios', 744, 1133]]) {
    const {page} = await open(t, chromium, platform, {history: true});
    await page.setViewportSize({width, height});
    await settled(page);
    const rows = await page.evaluate(async () => {
      document.querySelector('.app-shell').classList.remove('host-tool-sheet-closed');
      activateHostWorkspace('queue');
      await new Promise(resolve => setTimeout(resolve, 300));
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished));
      const at = (badge, title) => { const b = document.querySelector(badge).getBoundingClientRect(), t = document.querySelector(title).getBoundingClientRect(); return [b.left, b.width, b.height, t.left]; };
      return {current: at('#queue-current-progress-badge, .queue-current-progress-badge', '.queue-current-title'), waiting: at('.song-item .song-progress-badge', '.song-item .song-title')};
    });
    assert.ok(rows.current[1] > 0 && rows.waiting.every((v, i) => Math.abs(v - rows.current[i]) <= .5), `${platform} ${JSON.stringify(rows)}`);
  }
});

test('compact Back keeps 8px from the selected request tab in English and Japanese', {skip, timeout: 90000}, async t => {
  const {host, browser} = await launch(t, chromium);
  for (const [width, language] of [[360, 'en'], [360, 'ja'], [393, 'en'], [393, 'ja']]) {
    const page = await browser.newPage({viewport: {width, height: 780}});
    await page.goto(host.base + '/remote');
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data && !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Back fixture', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    const row = await page.evaluate(async language => {
      await setLanguage(language); document.querySelector('[data-remote-request-view="search"]').click();
      await document.fonts.ready; await new Promise(resolve => setTimeout(resolve, 300));
      await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished));
      const back = document.querySelector('#remote-request-secondary-back'), range = document.createRange(); range.selectNodeContents(back.querySelector('span'));
      const tabs = [...document.querySelectorAll('#remote-request-secondary-slot [role="tab"]')].filter(n => n.getClientRects().length).map(n => n.getBoundingClientRect());
      return {gap: tabs[0].left - range.getBoundingClientRect().right, right: tabs.at(-1).right, limit: document.querySelector('#remote-request-secondary-nav').getBoundingClientRect().right};
    }, language);
    assert.ok(row.gap >= 7.5 && row.right <= row.limit + 1, `${width} ${language} ${JSON.stringify(row)}`);
    await page.close();
  }
});

test('blue header actions stay visible on their dialog without a border', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  const contrast = await page.evaluate(() => {
    applyTheme('blue');
    const parse = text => text.match(/[\d.]+/g).map(Number), panel = [17, 25, 40];
    const lum = rgb => { const [r, g, b] = rgb.map(v => { v /= 255; return v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4; }); return .2126 * r + .7152 * g + .0722 * b; };
    return ['#cast-discover', '#confirm-close', '#cast-modal .banner-close'].map(selector => {
      const [r, g, b, a = 1] = parse(getComputedStyle(document.querySelector(selector)).backgroundColor);
      return (lum([r, g, b].map((v, i) => v * a + panel[i] * (1 - a))) + .05) / (lum(panel) + .05);
    });
  });
  assert.ok(contrast.every(value => value >= 1.3), JSON.stringify(contrast));
});

test('a song title on the stage, in a notice or in its details never ends in a lone character', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  const lone = await page.evaluate(() => {
    const found = [], text = '买辣椒也用券 - 起风了（旧版）高音质 KTV 字幕';
    for (const name of ['player-delay-song-title', 'fullscreen-request-toast-title', 'current-title-text', 'song-detail-title']) {
      const holder = document.createElement('div'), title = document.createElement('div');
      if (name === 'current-title-text') { holder.id = 'current-title'; holder.className = 'is-two-line'; document.querySelector('#current-title').id = ''; }
      title.className = name; title.textContent = text; title.style.paddingRight = '0'; holder.append(title); document.body.append(holder);
      const size = parseFloat(getComputedStyle(title).fontSize), range = document.createRange(), node = title.firstChild;
      let wrapped = 0;
      for (let width = size * 12; width < size * 24; width += size / 4) {
        holder.style.width = `${width}px`;
        const tops = []; for (let i = 0; i < text.length; i++) { range.setStart(node, i); range.setEnd(node, i + 1); const r = range.getClientRects()[0]; if (r?.width) tops.push(Math.round(r.top)); }
        const last = tops.filter(top => top === tops.at(-1)).length;
        if (last < tops.length) wrapped++;
        if (last === 1) found.push([name, width]);
      }
      if (!wrapped) found.push([name, 'never wrapped']);
      holder.remove();
    }
    return found;
  });
  assert.deepEqual(lone, []);
});

test('desktop lists draw the shared scrollbar; phones keep the system one', {skip, timeout: 60000}, async t => {
  for (const platform of ['desktop', 'android']) {
    const {page} = await open(t, chromium, platform, {history: true});
    const seen = await page.evaluate(() => ['#playlist', '#history-list', '#session-user-list'].map(selector => {
      const list = document.querySelector(selector); if (!list) return selector;
      // Chromium ignores the drawn parts as soon as a standard property is set.
      return [getComputedStyle(list).scrollbarColor, getComputedStyle(list).scrollbarWidth, getComputedStyle(list, '::-webkit-scrollbar').width].join(' ');
    }));
    assert.deepEqual([...new Set(seen)], [platform === 'desktop' ? 'auto auto 8px' : 'auto auto auto'], platform);
  }
});

test('each Reset and Mute is announced with the setting it belongs to', {skip, timeout: 60000}, async t => {
  for (const platform of ['desktop', 'remote']) {
    const {page} = await open(t, chromium, platform, {history: true, remote: platform === 'remote'});
    for (const language of ['zh', 'en', 'ja']) {
      const groups = await page.evaluate(language => {
        setLanguage(language);
        return [...document.querySelectorAll('#av-offset-reset-button, #key-shift-reset-button, #remote-av-offset-reset-button, #remote-key-shift-reset-button, #volume-mute-button, #remote-volume-mute-button')].map(button => {
          const group = button.closest('[role="group"]');
          return [group?.getAttribute('aria-label'), group?.querySelector('.section-tag, .panel-tag').textContent];
        });
      }, language);
      assert.equal(groups.length, 3, platform);
      for (const [name, heading] of groups) assert.ok(name && name === heading, `${platform} ${language}: ${name} / ${heading}`);
      assert.equal(new Set(groups.map(([name]) => name)).size, 3);
    }
  }
});

// Windows' "Text size" at 150% leaves the smallest window 467px of page width.
test('the smallest window keeps queue actions and list titles whole under enlarged system text', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  await page.setViewportSize({width: 467, height: 400});
  for (const language of ['zh', 'en', 'ja']) {
    await page.evaluate(language => setLanguage(language), language);
    const cut = await page.evaluate(async () => {
      const cut = [], inside = (node, box) => node.getBoundingClientRect().right <= box.getBoundingClientRect().right - 4;
      for (const tab of ['history', 'queue']) {
        const button = document.querySelector(`#work-rail-${tab}`), panel = document.querySelector(`#host-workspace-${tab}`);
        if (!panel?.getClientRects().length) button.click();
        await new Promise(resolve => setTimeout(resolve, 300));
        const title = document.querySelector(tab === 'history' ? '#history-title' : '#queue-title') ?? panel.querySelector('h2');
        if (title.scrollWidth > title.clientWidth + 1) cut.push(`${tab} title ${title.scrollWidth}/${title.clientWidth}`);
        const card = panel.querySelector('.queue-current');
        if (card) for (const action of card.querySelectorAll('button')) if (action.getClientRects().length && !inside(action, card)) cut.push(action.textContent.trim());
      }
      return cut;
    });
    assert.deepEqual(cut, [], language);
  }
});

test('a failure reason and an announcement never leave one character on their last line', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {history: true});
  const lone = await page.evaluate(() => {
    const found = [];
    for (const [tag, name, holderName, text] of [
      ['p', 'song-note', 'song-meta-info', '视频不存在、已下架或不可访问'],
      ['li', '', 'announcement-markdown', 'Windows、macOS、Linux、Android 和 iOS 都能独立播放。'],
      ['p', '', 'announcement-markdown', 'Windows、macOS、Linux、Android 和 iOS 都能独立播放。']]) {
      const holder = document.createElement('div'), node = document.createElement(tag);
      holder.className = holderName; node.className = name; node.textContent = text; holder.append(node); document.body.append(holder);
      const size = parseFloat(getComputedStyle(node).fontSize), range = document.createRange(), leaf = node.firstChild;
      let wrapped = 0;
      for (let width = size * 8; width < size * (text.length + 1); width += size / 4) {
        node.style.cssText = `flex:none;box-sizing:content-box;width:${width}px`;
        const tops = []; for (let i = 0; i < text.length; i++) { range.setStart(leaf, i); range.setEnd(leaf, i + 1); const r = range.getClientRects()[0]; if (r?.width) tops.push(Math.round(r.top)); }
        const last = tops.filter(top => top === tops.at(-1)).length;
        if (last < tops.length) wrapped++;
        // A closing full stop does not make one character two.
        if (last <= (text.endsWith('。') ? 2 : 1)) found.push([tag, name, width]);
      }
      if (!wrapped) found.push([tag, name, 'never wrapped']);
      holder.remove();
    }
    return found;
  });
  assert.deepEqual(lone, []);
});

test('evenly wrapped text leaves one-line labels on one line', {skip, timeout: 90000}, async t => {
  const {page} = await open(t, webkit, 'ios');
  await page.setViewportSize({width: 393, height: 852});
  const seen = await page.evaluate(async () => {
    setLanguage('ja');
    openGatchaFavlistModal('42', {uid: '42', public_folder_count: 1, folders: [{id: 7, title: 'KTV', media_count: 3, matches_keywords: true}]});
    await new Promise(resolve => setTimeout(resolve, 400));
    await Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished));
    const lines = ['cancel', 'confirm'].map(name => {
      const range = document.createRange(); range.selectNodeContents(document.getElementById(`gatcha-favlist-modal-${name}`));
      return new Set([...range.getClientRects()].filter(rect => rect.width).map(rect => Math.round(rect.top))).size;
    });
    const count = document.querySelector('.session-user-selection-count');
    return {lines, count: getComputedStyle(count).whiteSpace};
  });
  assert.deepEqual(seen, {lines: [1, 1], count: 'nowrap'});
});

for (const remote of [false, true]) test(`every written explanation on the ${remote ? 'Remote' : 'Host'} breaks Japanese between phrases`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {remote});
  const split = language => page.evaluate(language => {
    setLanguage(language);
    // Sentences only: a name, a title and a control's label have rules of their own.
    return [...document.querySelectorAll('[data-i18n]')].filter(node => /[。、]/.test(node.textContent) && node.textContent.trim().length > 14 && !node.children.length)
      .map(node => [node.dataset.i18n, getComputedStyle(node).wordBreak]).filter(([, rule]) => rule !== 'auto-phrase').map(([key]) => key);
  }, language);
  assert.deepEqual(await split('ja'), []);
});

test('gacha pool heads wrap together in every language', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  for (const [language, width, height, chosen] of [['ja', 1180, 820, '選択'], ['zh', 700, 600, '已选'], ['en', 900, 700, 'Selected'], ['zh', 1180, 820, '已选']]) {
    await page.setViewportSize({width, height});
    const heads = await page.evaluate(async ([language, chosen]) => {
      await setLanguage(language);
      const card = document.querySelector('.gatcha-pool-config-card');
      for (let node = card; node && node !== document.body; node = node.parentElement) { node.hidden = false; node.classList.remove('hidden'); }
      const dialog = card.closest('dialog'); if (dialog && !dialog.open) dialog.showModal();
      for (const [name, value] of [['uid', `${chosen} 10 / 12`], ['favlist', `${chosen} 10 / 11`]]) {
        const node = document.querySelector(`[data-pool-count="${name}"]`); node.hidden = false; node.textContent = value;
      }
      await new Promise(requestAnimationFrame);
      return [...card.querySelectorAll('.pool-config-list-head')].map(head => { const box = head.getBoundingClientRect(), tools = head.querySelector('.pool-config-bulk-actions').getBoundingClientRect(); return {top: box.top, height: box.height, tools: tools.top - box.top}; });
    }, [language, chosen]);
    assert.equal(heads.length, 2);
    assert.ok(Math.abs(heads[0].top - heads[1].top) <= 1 && Math.abs(heads[0].height - heads[1].height) <= 1 && Math.abs(heads[0].tools - heads[1].tools) <= 1, JSON.stringify({language, width, heads}));
  }
});

test('a button with an icon alone tells its name to the mouse of the Host and to a finger that rests on it', {skip, timeout: 120000}, async t => {
  const {host, browser} = await launch(t, chromium);
  await host.api('/api/session-users/add', {name: 'Momo'});
  const enter = async (entry, options) => {
    const context = await browser.newContext({reducedMotion: 'reduce', ...options});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    const page = await context.newPage(); await page.goto(host.base + entry);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data && t('common.close') !== 'common.close');
    await page.evaluate(() => setLanguage('zh'));
    return page;
  };
  const hint = page => page.evaluate(() => [...document.querySelectorAll('.icon-hint.is-visible')].map(node => {
    const box = node.getBoundingClientRect();
    return box.left >= 8 && box.right <= innerWidth - 8 && box.top >= 0 && box.bottom <= innerHeight ? node.textContent : 'outside the window';
  }).join());
  const named = (page, text) => page.waitForFunction(text => document.querySelector('.icon-hint.is-visible')?.textContent === text, text);
  const gone = page => page.waitForFunction(() => !document.querySelector('.icon-hint.is-visible'));

  const desktop = await enter('/', {viewport: {width: 1280, height: 800}}), mute = desktop.locator('#volume-mute-button');
  await mute.hover(); await named(desktop, '静音');
  assert.equal(await hint(desktop), '静音');
  assert.equal(await mute.getAttribute('title'), null, 'the browser shows no second one');
  await desktop.locator('[data-host-workspace="settings"]').hover(); await gone(desktop);
  assert.equal(await mute.getAttribute('title'), '静音');
  await desktop.waitForTimeout(700);
  assert.equal(await hint(desktop), '', 'a button with a label needs none');
  await desktop.locator('[data-host-workspace="settings"]').click();
  await desktop.locator('#settings-find-trigger').hover(); await named(desktop, '查找设置');
  // In a dialog, above everything else.
  await desktop.evaluate(() => document.getElementById('licenses-dialog').showModal());
  await desktop.locator('#licenses-close').hover(); await named(desktop, '关闭');
  assert.ok(await desktop.evaluate(() => { const node = document.querySelector('.icon-hint.is-visible'); return node.matches(':popover-open'); }));
  await desktop.locator('#licenses-close').click(); await gone(desktop);
  // The search buttons have a name from the start, and in every language.
  for (const [language, name] of [['en', 'Search'], ['ja', '検索'], ['zh', '搜索']]) {
    await desktop.evaluate(language => setLanguage(language), language);
    assert.equal(await desktop.locator('#search-button').getAttribute('aria-label'), name);
  }

  const phone = {viewport: {width: 390, height: 844}, hasTouch: true, isMobile: true};
  const remote = await enter('/remote', phone);
  await remote.waitForFunction(() => !state.remoteIdentityChecking);
  await remote.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Momo', claim: true})));
  await remote.locator('#remote-identity-modal').waitFor({state: 'hidden'});
  const finger = await remote.context().newCDPSession(remote), pencil = await remote.locator('#remote-identity-rename').boundingBox();
  const at = {x: pencil.x + pencil.width / 2, y: pencil.y + pencil.height / 2}, touch = (type, touchPoints) => finger.send('Input.dispatchTouchEvent', {type, touchPoints});
  const modal = () => remote.locator('#remote-identity-modal').isVisible();
  await touch('touchStart', [at]); await named(remote, '重命名');
  await touch('touchEnd', []); await gone(remote); await remote.waitForTimeout(150);
  assert.equal(await modal(), false, 'the press that showed the name does nothing else');
  // A finger that moves on scrolls, and a short press is a press.
  await touch('touchStart', [at]); await touch('touchMove', [{x: at.x, y: at.y + 30}]); await remote.waitForTimeout(650);
  assert.equal(await hint(remote), ''); await touch('touchEnd', []);
  await remote.locator('#remote-identity-rename').tap(); await remote.waitForTimeout(700);
  assert.deepEqual([await modal(), await hint(remote)], [true, '']);
});
