// Phone karaoke-stats deck: only explicit controls and swipes page on
// the real native alpha Host (Android phone layout) and the LAN Remote at
// phone widths. Touches go through Chromium's input pipeline (CDP), so native
// horizontal scrolling and click generation behave as on a touch device.
import assert from 'node:assert/strict';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const skip = process.platform !== 'linux' && !process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY
  && 'Linux browser presentation; set BILIKARA_TEST_NATIVE_ALPHA_BINARY elsewhere';
let alpha;
before(async () => {
  if (skip) return;
  alpha = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY || await buildNativeAlpha();
}, {timeout: 300000});

const SONG = {bvid: 'BV1234567890', title: 'Fixture song', cover_url: ''};
// The native summary shape (rust-runtime app_state/play_stats.rs), six cards.
const summary = range => ({ok: true, data: {scope: 'device', range, generated_at: 1765400000, from: 1765000000, to: 1765400000,
  timezone: 'Asia/Tokyo', utc_offset_minutes: 540, counting: {threshold_only: true, merge_pages: true, day_boundary_local: '05:00'},
  totals: {plays: 15, distinct_songs: 15, sessions: 3, distinct_singers: 2, unnamed_plays: 0},
  top_songs: [{rank: 1, ...SONG, owner_name: 'Owner', count: 2, last_played_at: 1765300000, top_singer: 'Singer'}],
  top_tags: [{rank: 1, tag: 'J-POP', count: 4, distinct_songs: 3, cover_bvids: [SONG.bvid], share: 0.5}],
  tag_coverage: 1, tag_unavailable: false,
  night_owl: {singer: 'Night', latest_local_time: '02:10', latest_at: 1765300000, night_minutes: 130, song: SONG, late_night_count: 2},
  karaoke_king: [{rank: 1, singer: 'King', count: 7, distinct_songs: 5, favorite_song: {...SONG, count: 3}, share: 0.6}]}});
const CARDS = ['intro', 'song', 'tag', 'night', 'king', 'summary'];

async function open(t, kind, width, {reducedMotion = 'no-preference', height = 844, data = summary} = {}) {
  const home = mkdtempSync(path.join(tmpdir(), 'bilikara-stats-swipe-'));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally { try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true}); } }
  });
  host = await RunningHost.start(alpha, home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  // An old WebView's engine snaps in its own way: set this to run the deck in one.
  const executablePath = process.env.BILIKARA_TEST_WEBVIEW_CHROMIUM;
  // On Windows the headless shell often stops a released swipe between two cards,
  // even on a bare page of snapping boxes. The full browser does not.
  browser = await chromium.launch({headless: true, executablePath, channel: !executablePath && process.platform === 'win32' ? 'chromium' : undefined});
  const context = await browser.newContext({viewport: {width, height}, hasTouch: true, isMobile: true, deviceScaleFactor: 2, reducedMotion});
  if (kind === 'host') await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => localStorage.setItem('bilikara.update.automatic', 'false'));
  await context.route('**/*', route => new URL(route.request().url()).origin === host.base ? route.continue() : route.abort());
  const page = await context.newPage(), errors = [];
  page.on('pageerror', error => errors.push(error.message));
  t.after(() => assert.deepEqual(errors, []));
  await page.route('**/api/stats/summary?*', route => route.fulfill({json: data(new URL(route.request().url()).searchParams.get('range'))}));
  await page.goto(host.base + (kind === 'remote' ? '/remote' : ''));
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data?.session_user_entries?.length === 1);
  if (kind === 'remote') {
    await page.waitForFunction(() => !state.remoteIdentityChecking);
    await page.evaluate(async () => applyRemoteIdentity(await apiPost('/api/remote-identity/register', {name: 'Singer', claim: true})));
    await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    await page.locator('#history-view-button').click();
  } else {
    await page.locator('[data-android-page="queue"]').click();
    await page.locator('[data-android-workspace="history"]').click();
  }
  await page.locator('#history-stats-button').click();
  await page.locator('#play-stats .deck .sc.is-active').waitFor();
  await page.locator('#play-stats .sc--intro.is-active').evaluate(node => Promise.allSettled(node.getAnimations().map(a => a.finished)));
  // The queue's titles and the page's headings are ink; on a poster they would be dark on dark.
  const large = await page.locator('#play-stats .sc:not(.sc--summary) :is(.sc-h, .song-title, .tag-hero, .night-user, .king-name)').evaluateAll(nodes =>
    nodes.map(node => [node.className, node.closest('.sc').className, getComputedStyle(node).color, getComputedStyle(node.closest('.sc')).color]));
  assert.ok(large.length >= 5, JSON.stringify(large));
  for (const [name, card, color, own] of large) assert.equal(color, own, `${card}: ${name} has its card's colour`);
  const cdp = await context.newCDPSession(page);
  return {page, cdp};
}

const read = page => page.evaluate(() => {
  const deck = document.querySelector('#play-stats .deck');
  return {active: deck.querySelector('.sc.is-active')?.dataset.card,
    count: document.querySelector('#play-stats .sr-only[aria-live]').textContent,
    hint: Boolean(document.querySelector('#play-stats .deck-hint.is-visible')),
    snapped: getComputedStyle(deck).scrollSnapType,
    scroll: deck.scrollLeft, max: deck.scrollWidth - deck.clientWidth,
    range: document.querySelector('#play-stats [data-range="all"]').getAttribute('aria-pressed')};
});

// Wait until a card is selected and its (possibly smooth) scroll has settled.
const landed = async (page, card) => {
  try {
    await page.waitForFunction(card => {
      const deck = document.querySelector('#play-stats .deck'), current = deck.querySelector('.sc.is-active');
      return current?.dataset.card === card && Math.abs(deck.scrollLeft - (current.offsetLeft - deck.children[0].offsetLeft)) < 1;
    }, card, {timeout: 5000});
  } catch (error) {
    console.log('landed timeout', JSON.stringify({card, ...(await read(page))}));
    throw error;
  }
};

async function touch(page, cdp, points, delay = 16) {
  await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [points[0]]});
  for (const point of points.slice(1)) {
    await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [point]});
    await page.waitForTimeout(delay);
  }
  await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
}
// A swipe of a fixed duration, after which the finger may rest before it lifts and
// so leaves no momentum. The browser reckons the finger's speed from the times of
// the events, so each has the time it is due and none waits for the answer to the
// one before, however busy the machine is.
async function timedSwipe(cdp, points, {duration, rest}) {
  const start = Date.now(), sent = [];
  for (let i = 0; i <= points.length; i++) {
    const due = start + duration * i / points.length + (i === points.length ? rest : 0);
    await new Promise(resolve => setTimeout(resolve, Math.max(0, due - Date.now())));
    const type = i === points.length ? 'touchEnd' : i ? 'touchMove' : 'touchStart';
    sent.push(cdp.send('Input.dispatchTouchEvent', {type, touchPoints: points.slice(i, i + 1), timestamp: due / 1000}));
  }
  await Promise.all(sent);
}
const line = (from, to, steps) => Array.from({length: steps + 1}, (_, i) => ({x: from.x + (to.x - from.x) * i / steps, y: from.y + (to.y - from.y) * i / steps}));

async function geometry(page) {
  const box = await page.locator('#play-stats .sc.is-active').boundingBox();
  return {box, y: box.y + box.height * 0.45};
}


// A tap at a fraction of the visible card's width, at 45% of its height.
async function tapAt(page, fraction) {
  const box = await page.evaluate(() => {
    const deck = document.querySelector('#play-stats .deck');
    const step = deck.children[1].offsetLeft - deck.children[0].offsetLeft;
    const r = deck.children[Math.round(deck.scrollLeft / step)].getBoundingClientRect();
    return {x: r.x, y: r.y, width: r.width, height: r.height};
  });
  await page.touchscreen.tap(box.x + box.width * fraction, box.y + box.height * 0.45);
}

// A pen press at `from`, optionally moved to `to` before lifting.
async function pen(cdp, from, to = from) {
  const event = (type, point, extra) => cdp.send('Input.dispatchMouseEvent', {type, x: point.x, y: point.y, pointerType: 'pen', ...extra});
  await event('mouseMoved', from);
  await event('mousePressed', from, {button: 'left', buttons: 1, clickCount: 1});
  if (to !== from) await event('mouseMoved', to, {button: 'left', buttons: 1});
  await event('mouseReleased', to, {button: 'left', buttons: 0, clickCount: 1});
}

for (const kind of ['host', 'remote']) {
  for (const width of [360, 390, 412]) {
    test(`${kind} ${width}px stats cards leave both sides available for reading`, {skip, timeout: 120000}, async t => {
      const {page, cdp} = await open(t, kind, width);
      const first = await page.locator('#play-stats .sc--intro').elementHandle();
      await page.locator('#play-stats .deck-hint.is-visible').waitFor();
      // The left third of the first card has nowhere to go.
      await tapAt(page, 0.15);
      await page.waitForTimeout(400);
      let state = await read(page);
      assert.deepEqual([state.active, state.count, state.scroll], ['intro', '1 / 6', 0], 'the first card stays put');
      await tapAt(page, 0.8);
      await page.waitForTimeout(350);
      assert.equal((await read(page)).active,'intro');
      const progress = page.locator('#play-stats .progress button');
      await progress.nth(1).tap();
      await landed(page, 'song');
      state = await read(page);
      assert.deepEqual([state.count, state.hint], ['2 / 6', false]);
      for (const x of [0.2,0.45,0.8]) {
        await tapAt(page, x);
        await page.waitForTimeout(350);
        assert.equal((await read(page)).active, 'song');
      }
      // A horizontal swipe pages natively once, never adding a tap page.
      const box = await page.locator('#play-stats .sc.is-active').boundingBox();
      const y = box.y + box.height * 0.45;
      await touch(page, cdp, line({x: box.x + box.width * 0.8, y}, {x: box.x + box.width * 0.2, y}, 12));
      await landed(page, 'tag');
      await page.waitForTimeout(300);
      assert.equal((await read(page)).active, 'tag', 'one swipe, one card');
      // A long press and a vertical drag never page.
      await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x: box.x + box.width * 0.8, y}]});
      await page.waitForTimeout(700);
      await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
      await touch(page, cdp, line({x: box.x + box.width * 0.8, y: y + 120}, {x: box.x + box.width * 0.8, y: y - 120}, 12));
      await page.waitForTimeout(500);
      assert.equal((await read(page)).active, 'tag', 'long press and vertical drag stay');
      // A tap made while text is selected only clears the selection; once it
      // is gone, taps page again.
      const selected = await page.evaluate(() => {
        // A static heading: count-up numbers rewrite their text and drop ranges.
        // Native platform pages suppress selection (ui-surfaces.css); a browser
        // Remote without that marker keeps it, so the card opts back in here;
        // a tap elsewhere in its text then clears the selection before click.
        const inner = document.querySelector('#play-stats .sc.is-active .sc-inner');
        for (const el of [inner, ...inner.querySelectorAll('*')]) {
          el.style.userSelect = 'text';
          el.style.webkitUserSelect = 'text';
        }
        const heading = inner.querySelector(':is(.sc-eb, .sc-h)');
        const range = document.createRange();
        range.selectNodeContents(heading);
        getSelection().removeAllRanges();
        getSelection().addRange(range);
        return {text: String(getSelection()), heading: heading.outerHTML.slice(0, 120)};
      });
      assert.ok(selected.text.trim(), `the card text is selected ${JSON.stringify(selected)}`);
      await tapAt(page, 0.8);
      await page.waitForTimeout(400);
      state = await read(page);
      assert.deepEqual([state.active, state.count], ['tag', '3 / 6'], 'clearing a selection does not page');
      assert.equal(await page.evaluate(() => String(getSelection())), '', 'the tap cleared the selection');
      await progress.nth(1).tap();
      await landed(page, 'song');
      assert.equal(await first.evaluate(el => el.isConnected && el.matches('#play-stats .deck > .sc--intro')), true,
        'progress paging keeps the card nodes');
      // English widens the replay button into the back third (the layout the
      // review measured); the language change repaints the deck.
      await page.evaluate(() => setLanguage('en'));
      // The last card stays put; its replay button keeps its own action.
      await page.locator('#play-stats .deck').focus();
      await page.keyboard.press('End');
      await landed(page, 'summary');
      await tapAt(page, 0.85);
      await page.waitForTimeout(400);
      state = await read(page);
      assert.deepEqual([state.active, state.count], ['summary', '6 / 6'], 'the last card stays put');
      assert.ok(Math.abs(state.scroll - state.max) < 1);
      // A pen press that starts on the replay button and slips off it is not a
      // page tap, even when its click lands on the card's back third.
      const replay = page.locator('#play-stats .sc.is-active [data-act="replay"]');
      const edge = await replay.evaluate(el => {
        const button = el.getBoundingClientRect(), card = el.closest('.sc').getBoundingClientRect();
        return {left: button.left, y: button.top + button.height / 2, third: card.left + card.width / 3};
      });
      assert.ok(edge.left - 3 < edge.third, `the slip ends in the back third ${JSON.stringify(edge)}`);
      await pen(cdp, {x: edge.left + 2, y: edge.y}, {x: edge.left - 3, y: edge.y});
      await page.waitForTimeout(400);
      state = await read(page);
      assert.deepEqual([state.active, state.count], ['summary', '6 / 6'], 'a press that starts on a control does not page');
      await replay.tap();
      await landed(page, 'intro');
      state = await read(page);
      assert.deepEqual([state.count, state.range], ['1 / 6', 'true'], 'replay ran; the range stays on all history');
      // A pen tap also leaves the card in place.
      const intro = await page.locator('#play-stats .sc.is-active').boundingBox();
      await pen(cdp, {x: intro.x + intro.width * 0.8, y: intro.y + intro.height * 0.45});
      await page.waitForTimeout(350);
      assert.equal((await read(page)).active,'intro');
      await progress.nth(1).tap();
      await landed(page,'song');
      // Keyboard paging still works after taps.
      await page.locator('#play-stats .deck').focus();
      await page.keyboard.press('ArrowLeft');
      await landed(page, 'intro');
      assert.equal(await page.locator('#play-stats [data-range="30d"]').getAttribute('aria-pressed'), 'false');
      const card = await page.locator('#play-stats .sc.is-active').boundingBox();
      await page.mouse.click(card.x + card.width * 0.8, card.y + card.height * 0.45);
      await page.waitForTimeout(400);
      assert.equal((await read(page)).active, 'intro', 'a mouse click does not page');
      assert.equal(await page.locator('#play-stats .deck > :not(.sc)').count(), 0,
        'tap paging adds no zones or focus targets to the deck');
    });
  }

  test(`${kind} stats progress paging is immediate with reduced motion`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, kind, 360, {reducedMotion: 'reduce'});
    await tapAt(page, 0.8);
    assert.equal((await read(page)).active,'intro');
    await page.locator('#play-stats .progress button').nth(1).tap();
    await landed(page, 'song');
    await tapAt(page, 0.1);
    assert.equal((await read(page)).active,'song');
    await page.keyboard.press('Home');
    await landed(page, 'intro');
  });
}

test('a landscape phone gives the statistics poster most of the screen', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, 'remote', 667, {height: 375, reducedMotion: 'reduce'});
  for (const [width, height, language] of [[667, 375, 'zh'], [667, 375, 'en'], [568, 320, 'ja'], [844, 390, 'en']]) {
    await page.setViewportSize({width, height});
    const fit = await page.evaluate(async language => {
      await setLanguage(language); await document.fonts.ready;
      for (let i = 0; i < 4; i += 1) await new Promise(requestAnimationFrame);
      const rect = node => node.getBoundingClientRect(), panel = document.querySelector('#play-stats'), seg = rect(panel.querySelector('.seg')), close = rect(panel.querySelector('.icon-close'));
      const lead = [...panel.querySelectorAll('.stats-title, .scope-chip, .stats-sub')].filter(node => node.closest('.stats-meta')?.clientWidth !== 1).map(rect);
      // The source and the period are there whole, or not at all.
      const meta = panel.querySelector('.stats-meta'), row = rect(meta), parts = meta.clientWidth === 1 ? [] : [meta.querySelector('.scope-chip span'), meta.querySelector('.stats-sub')];
      const whole = parts.every(node => node.scrollWidth <= node.clientWidth + 1 || rect(node).top >= row.bottom);
      return {whole, phone: panel.classList.contains('phone-mode'), poster: rect(panel.querySelector('.sc.is-active')).height / innerHeight,
        clear: lead.every(box => box.right <= seg.left + 0.5) && seg.right <= close.left, level: Math.abs((seg.top + seg.bottom) / 2 - (close.top + close.bottom) / 2)};
    }, language);
    assert.ok(fit.whole && fit.phone && fit.poster >= 0.55 && fit.clear && fit.level <= 1, JSON.stringify({width, language, ...fit}));
  }
});

for (const kind of ['host', 'remote']) test(`${kind}: the statistics title never runs under the range in a short window, and the first poster starts at its top`, {skip, timeout: 90000}, async t => {
  const {page} = await open(t, kind, 360, {height: 400, reducedMotion: 'reduce'});
  // Two split-screen windows, both sides of the one-line limit, and the narrowest landscape phone.
  for (const [width, height] of [[360, 400], [393, 440], [559, 400], [560, 400], [568, 320]]) for (const language of ['zh', 'en', 'ja']) {
    await page.setViewportSize({width, height});
    const at = await page.evaluate(async language => {
      await setLanguage(language); await document.fonts.ready;
      for (let i = 0; i < 4; i += 1) await new Promise(requestAnimationFrame);
      const panel = document.querySelector('#play-stats'), rect = node => { const {left, right, top, bottom} = node.getBoundingClientRect(); return {left, right, top, bottom}; };
      const line = document.createRange(); line.selectNodeContents(panel.querySelector('.stats-title'));
      const [title, seg, close, poster] = [line, ...['.seg', '.icon-close', '.sc.is-active'].map(name => panel.querySelector(name))].map(rect);
      const apart = (a, b) => a.right <= b.left - 8 || a.bottom <= b.top;
      return {phone: panel.classList.contains('phone-mode'), clear: apart(title, seg) && apart(title, close) && (seg.right <= close.left || close.bottom <= seg.top),
        oneLine: title.bottom > seg.top, poster: (poster.bottom - poster.top) / innerHeight, inside: title.left >= 0 && seg.right <= innerWidth && poster.bottom <= innerHeight, title, seg, close,
        // Taller than its card, a centred poster would put its first lines where no scroll reaches them.
        lead: rect(panel.querySelector('.sc--intro .sc-eb')).top - rect(panel.querySelector('.sc--intro')).top};
    }, language);
    assert.ok(at.phone && at.clear && at.inside && at.lead >= 0 && at.oneLine === width >= 560 && at.poster >= 0.4, JSON.stringify({width, height, language, ...at}));
  }
});

test('poster sentences never leave one character on their last line, and a count stays with its unit', {skip, timeout: 60000}, async t => {
  const data = range => { const value = summary(range); value.data.totals = {...value.data.totals, plays: 1234, distinct_songs: 193, distinct_singers: 12, sessions: 28};
    value.data.night_owl.song = {...SONG, title: '红日（KTV 字幕高音质完整版）'}; return value; };
  const {page} = await open(t, 'host', 393, {reducedMotion: 'reduce', data});
  const found = await page.evaluate(async () => {
    const found = [], said = new Set(), lines = text => { const range = document.createRange(), rows = []; for (let i = 0; i < text.length; i++) { range.setStart(text, i); range.setEnd(text, i + 1); const rect = range.getClientRects()[0]; if (rect?.width) rows.push(Math.round(rect.top)); } return rows; };
    for (const language of ['zh', 'en', 'ja']) {
      // The posters are written again after the page has its new language.
      setLanguage(language); await new Promise(requestAnimationFrame); await document.fonts.ready;
      const sentences = [...document.querySelectorAll('.sc--night .sc-p > b, .sc--night .night-song > span')];
      said.add(sentences[0]?.textContent);
      if (sentences.length !== 3) found.push([language, 'sentences', sentences.length]);
      for (let width = 200; width <= 340; width += 5) {
        for (const paragraph of document.querySelectorAll('.sc--night .sc-p, .sc--intro .sc-p')) paragraph.style.width = `${width}px`;
        for (const sentence of sentences) { const rows = lines(sentence.firstChild), last = rows.filter(top => top === rows.at(-1)).length; if (last < rows.length && last <= (language === 'en' ? 1 : 2)) found.push([language, width, sentence.textContent]); }
        const counts = [...document.querySelectorAll('.sc--intro .sc-p')].at(-1);
        for (const [match] of counts.textContent.matchAll(/[\d,]+ [^·]+[^· ]/g)) {
          const walker = document.createTreeWalker(counts, NodeFilter.SHOW_TEXT); let node; while ((node = walker.nextNode()) && !node.data.includes(match));
          const at = node.data.indexOf(match), range = document.createRange(); range.setStart(node, at); range.setEnd(node, at + match.length);
          if (new Set([...range.getClientRects()].map(rect => Math.round(rect.top))).size > 1) found.push([language, width, match]);
        }
      }
    }
    if (said.size !== 3) found.push(['languages', ...said]);
    return found;
  });
  assert.deepEqual(found, []);
});

test('small text on the summary keeps the color made for its surface, and the podium is a list of singers', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, 'host', 393, {reducedMotion: 'reduce', data: range => { const value = summary(range); value.data.top_tags = []; value.data.totals.plays = 3; return value; }});
  for (const theme of ['light', 'dark', 'blue']) {
    const seen = await page.evaluate(theme => {
      applyTheme(theme);
      const probe = document.createElement('i'); document.body.append(probe);
      const token = name => { probe.style.color = `var(${name})`; return getComputedStyle(probe).color; };
      const colors = selector => [...document.querySelectorAll(selector)].map(node => getComputedStyle(node).color);
      const seen = {quiet: [...new Set(colors('#play-stats .sum-stats span, #play-stats .t-none > *'))], few: colors('#play-stats .sc--summary .chip-few'),
        muted: token('--muted'), idle: token('--remote-segmented-control-idle-color'), selected: token('--remote-segmented-control-active-color'),
        singers: [...document.querySelectorAll('#play-stats .podium > :not([aria-hidden])')].map(node => node.getAttribute('role'))};
      probe.remove(); return seen;
    }, theme);
    assert.deepEqual([seen.quiet, seen.few, seen.singers], [[theme === 'light' ? seen.muted : seen.idle], [seen.selected], ['listitem']], `${theme} ${JSON.stringify(seen)}`);
  }
});

// A card becomes active while the finger or the snap still moves the deck.
// Chromium up to 120 snapped back to the old card when that changed the box of
// a snap target; newer ones ignore it, so the box itself is checked as well.
// Every swipe starts from a deck at rest and has fixed event times; if one fails,
// its touches and frames are printed.
for (const kind of ['host', 'remote']) test(`${kind} one stats swipe moves straight to the next card and marks it`, {skip, timeout: 120000}, async t => {
  const {page, cdp} = await open(t, kind, 393);
  // The sheet itself grows a little while it opens.
  await page.locator('#play-stats').evaluate(node => Promise.allSettled(node.getAnimations().map(a => a.finished)));
  const box = await page.locator('#play-stats .sc.is-active').boundingBox(), y = box.y + box.height * 0.6;
  const at = fraction => ({x: box.x + box.width * fraction, y});
  // A drag moves the deck about three quarters of a card and rests before it is
  // let go; a flick moves it little more than half of one and keeps its momentum.
  // Momentum after a long way, or a faster flick, takes a current Chromium past
  // a card in spite of scroll-snap-stop, on a bare page of snapping boxes as well.
  const DRAG = {ends: [at(0.92), at(0.07)], duration: 400, rest: 150}, FLICK = {ends: [at(0.85), at(0.2)], duration: 400, rest: 0};
  await page.evaluate(() => {
    const deck = document.querySelector('#play-stats .deck');
    window.swipeFrames = []; window.swipeTouches = [];
    let scrolling = false, lastScroll = -Infinity;
    deck.addEventListener('scroll', () => { scrolling = true; lastScroll = performance.now(); });
    deck.addEventListener('scrollend', () => { scrolling = false; });
    // Before 114 Chromium has no scrollend.
    const moving = () => 'onscrollend' in window ? scrolling : performance.now() - lastScroll < 300;
    const animated = () => [...deck.children].filter(card => card.getAnimations().some(animation => animation.playState === 'running')).length;
    window.deckAtRest = () => !moving() && !animated();
    for (const type of ['touchstart', 'touchmove', 'touchend', 'touchcancel', 'pointercancel']) window.addEventListener(type, event => window.swipeTouches.push(
      {type, now: performance.now(), sent: event.timeStamp, x: event.changedTouches?.[0].clientX, at: deck.scrollLeft}), {capture: true, passive: true});
    const frame = () => {
      // Rendered against laid out, both without rounding: 1 means no transform.
      const scale = Math.min(...[...deck.children].map(card => card.getBoundingClientRect().width / parseFloat(getComputedStyle(card).width)));
      window.swipeFrames.push({now: performance.now(), at: deck.scrollLeft, scale, moving: moving(), animated: animated(), snap: getComputedStyle(deck).scrollSnapType, card: [...deck.children].findIndex(card => card.matches('.is-active'))});
      requestAnimationFrame(frame);
    };
    frame();
  });
  let from = 0;
  for (const [direction, steps, way] of [[1, 10, DRAG], [1, 6, DRAG], [1, 10, DRAG], [1, 6, DRAG], [1, 10, DRAG], [-1, 6, DRAG], [-1, 10, DRAG], [-1, 6, FLICK]]) try {
    const to = from + direction, label = `${CARDS[from]} to ${CARDS[to]}, ${steps} moves${way === FLICK ? ', flick' : ''}`;
    await page.waitForFunction(() => window.deckAtRest());
    await page.evaluate(() => { window.swipeFrames.length = window.swipeTouches.length = 0; });
    await timedSwipe(cdp, line(...(direction > 0 ? way.ends : [...way.ends].reverse()), steps), way);
    await landed(page, CARDS[to]);
    // A late snap would still move it.
    await page.waitForTimeout(400);
    const seen = await page.evaluate(() => {
      const deck = document.querySelector('#play-stats .deck'), cards = [...deck.children];
      return {frames: window.swipeFrames.slice(), step: cards[1].offsetLeft - cards[0].offsetLeft, count: document.querySelector('#play-stats .sr-only[aria-live]').textContent,
        active: cards.map(card => card.matches('.is-active')), open: cards.map(card => !card.hasAttribute('inert') && card.getAttribute('aria-hidden') === 'false'),
        played: cards.map(card => card.matches('.play')), current: [...document.querySelectorAll('#play-stats [data-go]')].map(button => button.getAttribute('aria-current') === 'true')};
    });
    const places = seen.frames.map(frame => frame.at), marks = seen.frames.map(frame => frame.card);
    const back = Math.max(...places.slice(1).map((value, i) => (places[i] - value) * direction));
    assert.ok(back < 2, `${label}: the deck went back by ${back}px ${JSON.stringify(places)}`);
    assert.ok(Math.abs(places.at(-1) - to * seen.step) < 1.5, `${label}: rests on the next card ${JSON.stringify({rest: places.at(-1), step: seen.step})}`);
    assert.deepEqual([...marks.filter((card, i) => card !== marks[i - 1])], [from, to], `${label}: the mark changes once`);
    const scale = Math.min(...seen.frames.map(frame => frame.scale));
    assert.ok(scale > 0.999, `${label}: a snap target keeps its box, not ${scale}`);
    const only = CARDS.map((_, i) => i === to);
    assert.deepEqual([seen.active, seen.open, seen.current, seen.count, seen.played[to]], [only, only, only, `${to + 1} / 6`, true], label);
    from = to;
  } catch (error) {
    console.log('swipe failed', JSON.stringify({kind, from: CARDS[from], direction, steps, flick: way === FLICK, ...await page.evaluate(() => ({touches: window.swipeTouches, frames: window.swipeFrames}))}, (key, value) => typeof value === 'number' ? +value.toFixed(2) : value));
    throw error;
  }
});

test('the six-card fixture renders the expected deck order', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, 'remote', 390);
  assert.deepEqual(await page.locator('#play-stats .deck > .sc').evaluateAll(cards => cards.map(card => card.dataset.card)), CARDS);
  // Read in the same task as the scroll: the card is still inactive, and no
  // later layout has had a chance to correct its snap position.
  const place = await page.locator('#play-stats .deck').evaluate(deck => {
    const card = deck.children[1], want = card.offsetLeft - deck.children[0].offsetLeft;
    deck.scrollTo({left: want, behavior: 'instant'});
    return {active: card.matches('.is-active'), want, got: deck.scrollLeft};
  });
  assert.equal(place.active, false, 'the target card is not active yet');
  assert.ok(Math.abs(place.got - place.want) < 1, `an inactive card snaps at its own place ${JSON.stringify(place)}`);
});

// Every card filled, so each line a star or the moon could touch is present.
const fullSummary = range => { const value = summary(range), long = {...SONG, title: 'Official Music Video '.repeat(3).trim()};
  Object.assign(value.data, {
    totals: {plays: 428, distinct_songs: 193, sessions: 17, distinct_singers: 9, unnamed_plays: 12},
    top_songs: [1, 2, 3].map(rank => ({...value.data.top_songs[0], ...long, rank, count: 30 - rank * 7})),
    top_tags: [1, 2, 3, 4, 5].map(rank => ({...value.data.top_tags[0], rank, share: .4 - rank * .07})),
    karaoke_king: ['King', 'Queen', 'Jack'].map((singer, i) => ({...value.data.karaoke_king[0], singer, rank: i + 1, favorite_song: {...long, count: 9}})),
    night_owl: {...value.data.night_owl, song: long},
  });
  return value;
};

for (const kind of ['host', 'remote']) test(`${kind} poster stars and moon stay clear of the text in every language`, {skip, timeout: 120000}, async t => {
  const {page} = await open(t, kind, 360, {reducedMotion: 'reduce', data: fullSummary});
  for (const width of [360, 393]) for (const language of ['zh', 'en', 'ja']) {
    await page.setViewportSize({width, height: width === 360 ? 740 : 852});
    await page.evaluate(value => setLanguage(value), language);
    for (let index = 0; index < CARDS.length - 1; index++) {
      await page.locator('#play-stats .progress button').nth(index).evaluate(button => button.click());
      await page.locator(`#play-stats .sc--${CARDS[index]}.is-active`).waitFor();
      const hits = await page.locator('#play-stats .sc.is-active').evaluate(card => {
        const lines = [], walker = document.createTreeWalker(card.querySelector('.sc-inner'), NodeFilter.SHOW_TEXT);
        for (let node; (node = walker.nextNode());) if (node.data.trim()) {
          const range = document.createRange(); range.selectNodeContents(node);
          lines.push(...[...range.getClientRects()].map(rect => [node.data.trim(), rect]));
        }
        // The path itself is empty towards its corners; compare with its inked core.
        return [...card.querySelectorAll('.sc-deco .night-moon, .sc-deco svg:has(> .twinkle)')].flatMap(shape => {
          const box = shape.getBoundingClientRect(), slack = box.width * .18;
          return lines.filter(([, line]) => line.left < box.right - slack && line.right > box.left + slack
            && line.top < box.bottom - slack && line.bottom > box.top + slack).map(([text]) => text);
        });
      });
      assert.deepEqual(hits, [], `${CARDS[index]} ${width}px ${language}`);
    }
  }
});

test('the share of a tag is one of the songs that can carry tags', {skip, timeout: 60000}, async t => {
  // 4 of 15 plays, of which 7 came from elsewhere; an older Host does not name the number.
  for (const [plays, share, lead] of [[8, '50%', 'stats.tagOfBilibili'], [15, '27%', 'stats.tagOf'], [undefined, '27%', 'stats.tagOf']]) {
    const {page} = await open(t, 'host', 390, {reducedMotion: 'reduce', data: range => { const reply = summary(range); reply.data.tag_plays = plays; return reply; }});
    const seen = await page.evaluate(key => {
      const card = document.querySelector('#play-stats .sc--tag'), line = document.querySelector('#play-stats .sc--summary .t-tag');
      return {share: card.querySelector('.big').textContent.trim().slice(-3), bar: card.querySelector('.tag-bars .pc').textContent, lead: [...card.querySelectorAll('.sc-p')].some(n => n.textContent === t(key)), tile: line.textContent.includes('27%') ? '27%' : line.textContent.includes('50%') ? '50%' : line.textContent};
    }, lead);
    assert.deepEqual(seen, {share, bar: share, lead: true, tile: share}, String(plays));
  }
});
