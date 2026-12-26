// The composited cast draws the Audience page's notices and screens itself
// (rust-runtime/.../cast_session/overlay). Both sides are held to
// fixtures/cast_stage.json: this file reads the real page, and the unit test
// `the_stage_matches_the_audience_page` reads the renderer.
// CAST_STAGE_UPDATE=1 rewrites the fixture from the page.
import assert from 'node:assert/strict';
import {readFile, writeFile} from 'node:fs/promises';
import test from 'node:test';
import {chromium} from 'playwright';

const root = new URL('../static/', import.meta.url);
const fixture = new URL('./fixtures/cast_stage.json', import.meta.url);
const origin = 'http://audience.test';
const types = {html: 'text/html', js: 'text/javascript', json: 'application/json', css: 'text/css'};
const session = {generation: 42, mode: 'localDualScreen', phase: 'active', controllerReady: true,
  playbackAuthority: 'host', mediaRendererOwner: 'host'};
const viewport = {width: 1280, height: 720};
// A line as high as its font asks for differs from one machine to the next, so
// the page gets the font that the renderer uses.
const font = 'fonts/SourceHanSans-VF.ttf';

async function audience(browser) {
  const page = await browser.newPage({viewport, locale: 'zh-CN'});
  await page.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.href === `${origin}/${font}`) return route.fulfill({body: await readFile(new URL(font, root)), contentType: 'font/ttf'});
    const name = url.pathname.slice(1), contentType = types[name.split('.').at(-1)];
    if (url.origin !== origin || !contentType || !/^[a-z0-9.-]+$/i.test(name)) return route.fulfill({status: 404});
    return route.fulfill({body: await readFile(new URL(name, root)), contentType});
  });
  await page.addInitScript(session => {
    const listeners = new Map();
    window.__TAURI__ = {core: {invoke: async () => session},
      event: {listen: async (name, callback) => { listeners.set(name, callback); return () => listeners.delete(name); }}};
    window.emitMaster = payload => listeners.get('bilikara-presentation-output-state')({payload});
  }, session);
  // Notices expire by the clock: a slow machine must not outlast them.
  await page.clock.install({time: 1_800_000_000_000});
  await page.goto(`${origin}/controller.html?presentationGeneration=42`);
  await page.waitForFunction(() => !document.querySelector('#controller-exit').disabled);
  await page.addStyleTag({content: `@font-face{font-family:Cast;src:url(/${font});font-weight:250 900}:root{--font-sans:Cast!important}`});
  assert.equal(await page.evaluate(async () => (await document.fonts.load('400 13px Cast', '曲')).length), 1, 'the bundled font');
  await page.clock.pauseAt(await page.evaluate(() => Date.now()) + 60_000);
  let sequence = 0;
  page.send = async (scene, extra = {}) => {
    await page.evaluate(({scene, extra, sequence}) => {
    const later = notice => notice && {...notice, expiresAt: Date.now() + notice.lasts};
    const feedback = (extra.feedback || []).map(later);
    window.emitMaster(BilikaraPresentationSync.makeEnvelope('master-state', {
      scene: {generation: 42, language: 'zh', ...scene, overlay: scene.overlay
        && {...scene.overlay, deadline: Date.now() + 60_000, durationMs: 60_000}},
      clock: {}, language: 'zh', incomingRequest: later(extra.toast) || null,
      remoteAccess: extra.remoteAccess,
      actionFeedback: feedback.length ? {...feedback.at(-1), entries: feedback} : null,
    }, {senderId: 'host', sequence, sentAt: Date.now()}));
  }, {scene, extra, sequence: ++sequence});
    await page.clock.runFor(100);
  };
  return page;
}

/** Where each color of overlay/theme.rs comes from: the shared token that the
 * page's own rule names, or null where that rule spells the value out. A value
 * that is neither the token's nor the fixture's fails. */
const sources = theme => {
  const own = (light, token) => theme === 'light' ? light : token;
  return {
    ink: ['.player-delay-song-title', 'color', '--ink'],
    muted: ['.player-delay-requester', 'color', '--muted'],
    accent: ['.presentation-download-status progress', 'accentColor', '--accent'],
    accent_text: ['.player-delay-section-title', 'color', '--accent-text'],
    feedback_value: ['.presentation-feedback-value', 'color', '--accent-text'],
    line: ['.presentation-feedback-card', 'border', '--modal-card-border'],
    surface: ['.presentation-feedback-card', 'backgroundColor', '--modal-card-bg'],
    toast: ['.fullscreen-request-toast', 'backgroundColor', '--fullscreen-toast-bg'],
    toast_border: ['.fullscreen-request-toast', 'border', '--fullscreen-toast-border'],
    toast_label: ['.fullscreen-request-toast-label', 'backgroundColor', '--fullscreen-toast-label-bg'],
    toast_label_ink: ['.fullscreen-request-toast-label', 'color', '--fullscreen-toast-label-color'],
    glow: ['.player-delay-overlay', 'background', '--delay-overlay-bg'],
    backdrop: ['.player-delay-overlay', 'background', '--delay-overlay-bg'],
    count: ['.player-delay-countdown', 'backgroundColor', '--delay-countdown-bg'],
    count_track: ['.player-delay-count-track', 'stroke', '--countdown-track'],
    count_progress: ['.player-delay-count-progress', 'stroke', '--countdown-progress'],
    feature: ['.player-delay-now-row', 'background', own(null, '--dark-feature-row-bg')],
    feature_border: ['.player-delay-now-row', 'borderTopColor', own(null, '--dark-feature-row-border-color')],
    feature_shadows: ['.player-delay-now-row', 'boxShadow', own(null, '--dark-feature-row-shadow')],
    chip: ['.player-delay-total', 'backgroundColor', own(null, '--dark-muted-chip-bg')],
    chip_ink: ['.player-delay-total', 'color', own('--ink', '--muted')],
    row: ['.player-delay-list-row', 'backgroundColor', '--delay-list-row-bg'],
    row_border: ['.player-delay-list-row', 'borderTopColor', '--delay-list-row-border'],
    badge: ['.player-delay-list-row .queue-order', 'backgroundColor', '--queue-order-bg'],
    badge_border: ['.player-delay-list-row .queue-order', 'borderTopColor', '--queue-order-border'],
    badge_shadow: ['.player-delay-list-row .queue-order', 'boxShadow', '--queue-order-shadow'],
    pending: ['.player-delay-list-row .queue-order', 'color', '--muted'],
    ready: ['[data-cache-state="ready"] .queue-order', 'color', '--green'],
    ready_border: ['[data-cache-state="ready"] .queue-order', 'borderTopColor', '--queue-ready-border-color'],
    ready_halo: ['[data-cache-state="ready"] .queue-order', 'boxShadow', '--queue-ready-shadow'],
    failed: ['[data-cache-state="failed"] .queue-order', 'color', '--red'],
    failed_halo: ['[data-cache-state="failed"] .queue-order', 'boxShadow', '--danger-btn-bg', '0 0 0 3px '],
  };
};
/** Computes every token on its own, next to the element that should show it. */
function trace(table) {
  const probe = document.createElement('div');
  document.body.append(probe);
  const wrong = [], colors = value => value.match(/rgba?\([^)]*\)/g) || [];
  for (const [key, [selector, property, token, prefix = '']] of Object.entries(table)) {
    if (!token) continue;
    const shown = property === 'background' ? 'backgroundImage' : property === 'border' || token.endsWith('-border') ? 'borderTopColor' : property;
    probe.style.cssText = '';
    probe.style[shown === 'borderTopColor' && token.endsWith('-border') ? 'border' : property] = `${prefix}var(${token})`;
    const ours = colors(getComputedStyle(probe)[shown]), page = colors(getComputedStyle(document.querySelector(selector))[shown]);
    // A row's badge stacks its state's halo on the shared shadow.
    if (!ours.length || !ours.every(color => page.includes(color))) wrong.push(`${key}: ${token} is ${ours}, the page shows ${page}`);
  }
  probe.remove();
  return wrong;
}

/** What the renderer copies from the page: colors per theme, then lengths. */
function measure() {
  const at = (selector, n = 0) => document.querySelectorAll(selector)[n];
  const css = (selector, n) => getComputedStyle(at(selector, n));
  const rgba = value => { const [r, g, b, a = 1] = value.match(/[\d.]+/g).map(Number); return [r, g, b, a]; };
  const shadows = value => value === 'none' ? [] : value.split(/,(?=\s*rgba?\()/).map(part => {
    const [x, y, blur, spread] = part.replace(/rgba?\([^)]*\)/, '').match(/-?[\d.]+(?=px)/g).map(Number);
    return {color: rgba(part.match(/rgba?\([^)]*\)/)[0]), x, y, blur, spread, inset: part.includes('inset')};
  });
  const colors = value => (value.match(/rgba?\([^)]*\)/g) || []).map(rgba);
  const stops = value => (value.match(/rgba?\([^)]*\)(?:\s+[\d.]+%)?/g) || []).map(stop =>
    [...rgba(stop.match(/rgba?\([^)]*\)/)[0]), Number(stop.match(/([\d.]+)%$/)?.[1] ?? NaN)]);
  const box = (selector, n) => { const r = at(selector, n).getBoundingClientRect();
    return [r.x, r.y, r.width, r.height].map(v => Math.round(v * 100) / 100); };
  const type = (selector, n) => { const s = css(selector, n), size = parseFloat(s.fontSize);
    return [Math.round(size * 1000) / 1000, Number(s.fontWeight), s.lineHeight === 'normal' ? null : Math.round(parseFloat(s.lineHeight) * 1000) / 1000]; };
  const [glow, backdrop] = css('.player-delay-overlay').backgroundImage.split(/,\s*(?=linear-gradient)/);
  const badge = n => css('.player-delay-list-row .queue-order', n);
  const halo = value => shadows(value).find(s => s.spread)?.color ?? null;
  const theme = {
    ink: rgba(css('.player-delay-song-title').color), muted: rgba(css('.player-delay-requester').color),
    accent: rgba(css('.presentation-download-status progress').accentColor), accent_text: rgba(css('.player-delay-section-title').color),
    feedback_value: rgba(css('.presentation-feedback-value').color),
    line: rgba(css('.presentation-feedback-card').borderTopColor), surface: rgba(css('.presentation-feedback-card').backgroundColor),
    toast: rgba(css('.fullscreen-request-toast').backgroundColor), toast_border: rgba(css('.fullscreen-request-toast').borderTopColor),
    toast_label: rgba(css('.fullscreen-request-toast-label').backgroundColor), toast_label_ink: rgba(css('.fullscreen-request-toast-label').color),
    glow: [...colors(glow)[0], stops(glow).at(-1)[4]],
    backdrop: stops(backdrop).map(([r, g, b, , at]) => [r, g, b, at]),
    count: rgba(css('.player-delay-countdown').backgroundColor),
    count_track: rgba(css('.player-delay-count-track').stroke), count_progress: rgba(css('.player-delay-count-progress').stroke),
    feature: colors(css('.player-delay-now-row').backgroundImage), feature_border: rgba(css('.player-delay-now-row').borderTopColor),
    feature_shadows: shadows(css('.player-delay-now-row').boxShadow),
    chip: rgba(css('.player-delay-total').backgroundColor), chip_ink: rgba(css('.player-delay-total').color),
    row: rgba(css('.player-delay-list-row').backgroundColor), row_border: rgba(css('.player-delay-list-row').borderTopColor),
    badge: rgba(badge(0).backgroundColor), badge_border: rgba(badge(0).borderTopColor), badge_shadow: shadows(badge(0).boxShadow), pending: rgba(badge(0).color),
    ready: rgba(badge(1).color), ready_border: rgba(badge(1).borderTopColor), ready_halo: halo(badge(1).boxShadow),
    failed: rgba(badge(2).color), failed_halo: halo(badge(2).boxShadow),
  };
  // Duration, curve and the offset a notice enters from and leaves to.
  const motion = selector => {
    const node = at(selector), s = css(selector);
    const read = () => {
      document.getAnimations().forEach(animation => animation.finish());
      return new DOMMatrix(getComputedStyle(node).transform);
    };
    const shown = read();
    node.classList.remove('is-visible');
    const hidden = read();
    node.classList.add('is-visible');
    read();
    return [s.transitionDuration.split(',')[0], s.transitionTimingFunction.split(/,(?![^(]*\))/)[0],
      [hidden.e - shown.e, hidden.f - shown.f]];
  };
  const lengths = {
    // Boxes whose size does not depend on the installed fonts.
    toast: {x: box('.fullscreen-request-toast')[0], y: box('.fullscreen-request-toast')[1], height: box('.fullscreen-request-toast')[3],
      chip_height: box('.fullscreen-request-toast-label')[3], max_width: css('.fullscreen-request-toast').maxWidth,
      padding: css('.fullscreen-request-toast').padding, gap: css('.fullscreen-request-toast').columnGap,
      chip_padding: css('.fullscreen-request-toast-label').padding, radius: css('.fullscreen-request-toast').borderRadius, chip_radius: css('.fullscreen-request-toast-label').borderRadius,
      title: type('.fullscreen-request-toast-title'), label: type('.fullscreen-request-toast-label'),
      label_spacing: Math.round(parseFloat(css('.fullscreen-request-toast-label').letterSpacing) / parseFloat(css('.fullscreen-request-toast-label').fontSize) * 1000) / 1000,
      motion: motion('.fullscreen-request-toast')},
    feedback: {cards: [box('.presentation-feedback-card', 0), box('.presentation-feedback-card', 1)],
      radius: css('.presentation-feedback-card').borderRadius, icon: box('.presentation-feedback-icon svg').slice(2),
      gap: css('.presentation-feedback-card').rowGap, label: type('.presentation-feedback-label'), value: type('.presentation-feedback-value'),
      shadow: css('.presentation-feedback-card').boxShadow, motion: motion('.presentation-feedback-card')},
    next: {circle: box('.player-delay-countdown'), ring: box('.player-delay-count-ring'), feature: box('.player-delay-now-row'),
      radius: css('.player-delay-now-row').borderRadius, badge: box('.player-delay-now-row .queue-order'),
      heading: type('.player-delay-heading'), count: type('.player-delay-countdown'), title: type('.player-delay-now-row .player-delay-song-title'),
      meta: type('.player-delay-requester'), section: type('.player-delay-section-title'), song: type('.player-delay-list-row .player-delay-song-title'),
      number: type('.player-delay-list-row .queue-order'), total: type('.player-delay-total'),
      title_x: box('.player-delay-now-row .player-delay-song-title')[0], requester_x: box('.player-delay-now-row .player-delay-requester')[0],
      row_x: box('.player-delay-list-row .queue-order')[0], row_height: box('.player-delay-list-row')[3],
      row_y: [0, 1, 4].map(n => box('.player-delay-list-row', n)[1]), row_radius: css('.player-delay-list-row').borderRadius},
  };
  return {theme, lengths};
}
function status() {
  const css = selector => getComputedStyle(document.querySelector(selector));
  const box = selector => { const r = document.querySelector(selector).getBoundingClientRect(); return [r.x, r.width, r.height]; };
  const type = selector => { const s = css(selector); return [parseFloat(s.fontSize), Number(s.fontWeight)]; };
  const rule = part => [...document.styleSheets].flatMap(sheet => [...sheet.cssRules]).flatMap(rule => rule.styleSheet ? [...rule.styleSheet.cssRules] : rule)
    .find(rule => rule.selectorText === `.presentation-download-status progress::-webkit-progress-${part}`).style.background;
  return {background: css('.presentation-download-status').backgroundImage, track: rule('bar'), fill: rule('value'), ink: css('.presentation-download-title').color,
    title: type('.presentation-download-title'), detail: type('.presentation-download-detail'),
    max_width: css('.presentation-download-title').maxWidth, gap: css('.presentation-download-status').rowGap,
    bar: box('.presentation-download-status progress'), empty: type('.presentation-output-empty p'), empty_ink: css('.presentation-output-empty p').color,
    empty_background: css('.presentation-output-empty').backgroundImage};
}
/** Nothing to play: the Remote's QR beside what to do with it. */
function invite() {
  const css = selector => getComputedStyle(document.querySelector(`.presentation-idle-invite ${selector}`));
  const type = selector => { const s = css(selector); return [Math.round(parseFloat(s.fontSize) * 1000) / 1000, Number(s.fontWeight), Math.round(parseFloat(s.lineHeight) * 1000) / 1000]; };
  const code = css('.presentation-idle-qr'), image = css('.presentation-idle-qr > img');
  return {code: parseFloat(code.width), margin: Math.round((1 - parseFloat(image.width) / parseFloat(code.width)) * 50), radius: code.borderRadius,
    wide: Math.round(parseFloat(css('> div').maxWidth) / innerWidth * 100) / 100, gaps: [getComputedStyle(document.querySelector('.presentation-idle-invite')).columnGap, css('> div').rowGap].map(v => Math.round(parseFloat(v) * 100) / 100),
    title: type('strong'), hint: type('span:not(.presentation-idle-qr)'), url: type('b'), inks: {title: css('strong').color, hint: css('div > span').color, url: css('b').color},
    words: [...document.querySelectorAll('.presentation-idle-invite div > *')].map(node => node.textContent)};
}
function alert() {
  const node = document.querySelector('.presentation-output-error'), s = getComputedStyle(node), box = node.getBoundingClientRect();
  const width = parseFloat(s.lineHeight);
  return {alert_ink: s.color, alert_background: s.backgroundColor, alert_border: s.borderTopColor, alert: [box.y, box.height],
    alert_shape: [s.borderRadius, s.padding, s.maxWidth, s.textAlign], alert_text: [parseFloat(s.fontSize), Number(s.fontWeight), Number.isNaN(width) ? null : width]};
}

const luminance = rgb => rgb.slice(0, 3).map(v => (v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
  .reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
function contrast(a, b) {
  const [high, low] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (high + 0.05) / (low + 0.05);
}

async function pageStage(browser) {
  const page = await audience(browser);
  const row = (title, cacheStatus) => ({title, requester: 'A', duration: '4:21', cacheStatus});
  const result = {viewport, themes: {}, tokens: {}, lengths: null, status: null, invite: null};
  for (const theme of ['light', 'dark', 'blue']) {
    await page.send({theme, currentItemIdentity: 'song', overlay: {visible: true, heading: '即将播放', ...row('曲', 'ready'), queueHeading: '后续',
      rows: [row('一', 'pending'), row('二', 'ready'), row('三', 'failed'), row('四', ''), row('五', '')], totalText: '共 5 首'}},
    {toast: {key: `toast-${theme}`, title: '曲', lasts: 4000}, feedback: [{key: `a-${theme}`, kind: 'volume', value: '80%', lasts: 2000},
      {key: `b-${theme}`, kind: 'pitch', value: '+2', lasts: 2000}]});
    await page.waitForFunction(() => document.querySelectorAll('.presentation-feedback-card.is-visible').length === 2
      && document.querySelector('.fullscreen-request-toast.is-visible'));
    await page.evaluate(() => document.getAnimations().forEach(animation => animation.finish()));
    const {theme: colors, lengths} = await page.evaluate(measure);
    assert.deepEqual(await page.evaluate(trace, sources(theme)), [], `${theme}: a color no longer comes from its token`);
    assert.deepEqual(Object.keys(colors).sort(), Object.keys(sources(theme)).sort(), 'every color names its source');
    result.themes[theme] = colors;
    result.tokens[theme] = Object.fromEntries(Object.entries(sources(theme)).map(([key, [, , token]]) => [key, token]));
    const ratio = contrast(colors.feedback_value, colors.surface);
    assert.ok(ratio >= 4.5, `${theme}: an operation value reads on its card (${ratio.toFixed(2)}:1)`);
    if (result.lengths) assert.deepEqual(lengths, result.lengths, `${theme}: a theme must not move anything`);
    result.lengths = lengths;
  }
  await page.send({theme: 'light', currentItemIdentity: 'song', title: '曲',
    displayMetadata: {cacheStatus: 'downloading', cacheDetail: '缓存中 42%', cacheProgress: 42}});
  await page.waitForFunction(() => document.querySelector('.presentation-download-status:not([hidden])'));
  result.status = await page.evaluate(status);
  await page.send({theme: 'light'}, {remoteAccess: {preferred_url: 'http://192.0.2.7:8080/remote'}});
  await page.waitForFunction(() => document.querySelector('.presentation-idle-invite')?.checkVisibility());
  result.invite = await page.evaluate(invite);
  // A video that cannot be loaded: its frame stays black under one line.
  await page.send({theme: 'light', currentItemIdentity: 'song', title: '曲', videoUrl: `${origin}/broken.mp4`});
  await page.waitForFunction(() => document.querySelector('.presentation-output-error:not(.hidden)'));
  Object.assign(result.status, await page.evaluate(alert));
  await page.close();
  return result;
}

test('the cast stage fixture is what the real Audience page computes', {timeout: 60_000}, async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await pageStage(browser);
  if (process.env.CAST_STAGE_UPDATE) await writeFile(fixture, `${JSON.stringify(page, null, 1)}\n`);
  assert.deepEqual(page, JSON.parse(await readFile(fixture, 'utf8')),
    'the page changed: update the renderer (overlay/theme.rs, stage.rs) and this fixture together');
});

test('the up-next countdown stays clear of the Audience corner button at every window size', {timeout: 60_000}, async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await audience(browser);
  const row = {title: '曲', requester: 'A', duration: '4:21', cacheStatus: 'ready'};
  await page.send({theme: 'dark', currentItemIdentity: 'song', overlay: {visible: true, heading: '即将播放', ...row, queueHeading: '后续', rows: [row, row], totalText: '共 2 首'}});
  await page.waitForFunction(() => document.querySelector('.player-delay-countdown')?.checkVisibility());
  for (const [width, height] of [[480, 640], [640, 480], [800, 600], [1024, 768], [1080, 1920], [1240, 700], [1280, 720], [1344, 720], [1366, 768], [1920, 1080]]) {
    await page.setViewportSize({width, height});
    const {overlap, button, count} = await page.evaluate(() => {
      // Where they come to rest, not a moment of their way in.
      document.getAnimations().forEach(animation => { if (animation.effect.getTiming().iterations !== Infinity) animation.finish(); });
      const box = selector => { const {left, top, right, bottom} = document.querySelector(selector).getBoundingClientRect(); return {left, top, right, bottom}; };
      const button = box('#controller-exit'), count = box('.player-delay-countdown');
      return {button, count, overlap: Math.min(button.right, count.right) > Math.max(button.left, count.left)
        && Math.min(button.bottom, count.bottom) > Math.max(button.top, count.top)};
    });
    assert.ok(!overlap, `${width}x${height}: ${JSON.stringify({button, count})}`);
  }
});

test('the list shows as many songs as fit, whole, and titles of two lines keep their distance', {timeout: 60_000}, async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await audience(browser);
  const long = 'INFINITE SKY - KOTOKO - 『蒼の彼方のフォーリズム』 オープニングテーマ '.repeat(2);
  const row = (title, n) => ({title, requester: 'A', duration: '4:21', cacheStatus: 'ready', key: n});
  for (const [titles, shown] of [[Array(9).fill('曲'), 6], [Array(9).fill(long), 4], [['曲', '曲', '曲'], 2]]) {
    await page.send({theme: 'light', currentItemIdentity: 'song', overlay: {visible: true, heading: '即将播放', ...row(titles[0]), queueHeading: '后续',
      rows: titles.slice(1).map(row), totalText: '共 4 首'}});
    await page.evaluate(() => document.getAnimations().forEach(animation => animation.finish()));
    const seen = await page.evaluate(() => {
      const box = node => { const r = node.getBoundingClientRect(); return {x: r.x, y: r.y, right: r.right, bottom: r.bottom, height: r.height}; };
      const list = box(document.querySelector('.player-delay-list')), total = box(document.querySelector('.player-delay-total'));
      const cards = [...document.querySelectorAll('.player-delay-now-row, .player-delay-list-row')].map(node => ({...box(node), title: box(node.querySelector('.player-delay-song-title'))}));
      return {list, total, cards: cards.filter(card => card.x < list.right)};
    });
    const detail = JSON.stringify({titles, ...seen});
    assert.equal(seen.cards.length, shown + 1, detail);
    for (const card of seen.cards) assert.ok(card.title.y >= card.y + 6 && card.title.bottom <= card.bottom - 6, detail);
    for (const card of seen.cards.slice(1)) assert.ok(card.bottom <= seen.list.bottom + 0.5, detail);
    assert.ok(seen.list.bottom <= seen.total.y, detail);
  }
  await page.close();
});

// The Host repeats its state every 250 ms; the reason for a black display went with the next one.
test('a video that fails on the Audience says so until another song takes its place', {timeout: 60_000}, async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await audience(browser), error = page.locator('#controller-error');
  const song = {theme: 'dark', title: '曲', currentItemIdentity: 'broken', videoUrl: '/media/missing.mp4'};
  await page.send(song);
  await error.waitFor();
  for (let repeat = 0; repeat < 4; repeat++) await page.send(song);
  const words = JSON.parse(await readFile(new URL('i18n.json', root), 'utf8')).languages.zh;
  assert.equal(await error.textContent(), words['controller.outputVideoFailed']);
  await page.send({...song, currentItemIdentity: 'next', videoUrl: ''});
  await error.waitFor({state: 'hidden'});
});
