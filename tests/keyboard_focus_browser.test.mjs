// Keyboard, screen reader and high contrast: where the focus goes and what is
// announced, on the shipped Host and Remote pages of a real native Host.
import assert from 'node:assert/strict';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {launch, open, prepareHost, settled, skip} from './browser/native_page.mjs';

before(prepareHost, {timeout: 300000});

for (const remote of [false, true]) {
  test(`contrast themes keep selection, switches, sliders and check marks of the ${remote ? 'Remote' : 'Host'} visible`, {skip, timeout: 120000}, async t => {
    const {page} = await open(t, chromium, 'desktop', {remote});
    for (const colorScheme of ['light', 'dark']) {
      await page.emulateMedia({forcedColors: 'active', colorScheme});
      const seen = await page.evaluate(async remote => {
        if (!remote) activateHostWorkspace('request');
        const box = document.createElement('label'); box.className = 'binding-option'; box.innerHTML = '<input type="checkbox" checked>'; document.body.append(box);
        await new Promise(requestAnimationFrame);
        const style = node => getComputedStyle(node);
        const tabs = [...document.querySelectorAll('.request-mode-tabs button, .request-subview-tabs button, .remote-request-tabs button')];
        const picked = tabs.find(n => n.getAttribute('aria-selected') === 'true'), idle = tabs.find(n => n.getAttribute('aria-selected') === 'false');
        const toggle = document.querySelector('.cache-preview-switch, .cache-hires-switch'), thumb = toggle.firstElementChild, range = document.querySelector('input[type="range"]');
        const primary = document.querySelector('#shared-search-button');
        const categories = document.createElement('div'); categories.innerHTML = '<button type="button" class="category-browser-tab"></button><button type="button" class="category-browser-tab active"></button>'; document.body.append(categories);
        // The external display's switch is a button: its thumb shows in each state, and a heading that only opens rows has no box around its text.
        const displays = () => {
          const output = document.querySelector('#presentation-output-button'), knob = output.firstElementChild, row = document.createElement('button'); output.style.transition = 'none';
          row.className = 'cast-device-toggle'; document.body.append(row);
          const shown = [['false', false], ['true', false], ['false', true]].map(([on, off]) => { output.setAttribute('aria-checked', on); output.disabled = off; return style(knob).backgroundColor; });
          const probe = document.body.appendChild(document.createElement('i')); probe.style.forcedColorAdjust = 'none';
          const wanted = ['ButtonText', 'HighlightText', 'GrayText'].map(name => { probe.style.backgroundColor = name; return style(probe).backgroundColor; });
          return [String(shown) === String(wanted), style(row).outlineStyle, style(document.querySelector('#internet-remote-disclosure')).outlineStyle];
        };
        // On, the thumb stands on Highlight; off, on a Canvas track with a drawn edge.
        // Rating stars keep their own shape: hollow, then filled, never a filled tile.
        const stars = document.body.appendChild(document.createElement('div')); stars.className = 'rating-stars'; stars.innerHTML = '<button type="button">★</button><button type="button" class="active">★</button>';
        const given = [...stars.children].map(node => [style(node).backgroundColor, style(node).color, style(node).outlineStyle]);
        const setting = toggle.previousElementSibling; toggle.style.transition = thumb.style.transition = 'none';
        setting.checked = true; const seenOn = [style(thumb).backgroundColor, style(toggle).backgroundColor];
        setting.checked = false;
        return {tab: [style(picked).backgroundColor, style(idle).backgroundColor], on: seenOn, off: [style(thumb).backgroundColor, style(toggle).backgroundColor],
          track: style(toggle).boxShadow, range: [style(range).getPropertyValue('--accent').trim(), style(range).getPropertyValue('--range-track-bg').trim(), style(range).forcedColorAdjust],
          check: style(box.firstElementChild).appearance, primary: [style(primary).outlineStyle, style(primary).outlineWidth],
          categories: [...categories.children].map(node => style(node).outlineWidth), given, ...(!remote ? {display: displays()} : {})};
      }, remote);
      const name = `${colorScheme} ${JSON.stringify(seen)}`;
      assert.notEqual(seen.tab[0], seen.tab[1], name);
      assert.notEqual(seen.on[0], seen.on[1], name);
      assert.notEqual(seen.off[0], seen.off[1], name);
      assert.notEqual(seen.track, 'none', name);
      assert.deepEqual(seen.range, ['Highlight', 'GrayText', 'none'], name);
      assert.deepEqual([seen.check, ...seen.primary], ['auto', 'solid', '1px'], name);
      assert.deepEqual(seen.categories, ['1px', '3px'], name);
      assert.deepEqual([seen.given[1][0], seen.given[1][2], seen.given[0][1] === seen.given[1][1]], ['rgba(0, 0, 0, 0)', 'none', false], name);
      if (seen.display) assert.deepEqual(seen.display, [true, 'none', 'none'], name);
    }
  });
}

test('confirmations and the rating dialog take the keyboard, keep it inside and hand it back', {skip, timeout: 90000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const context = await browser.newContext({viewport: {width: 1440, height: 900}});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  const page = await context.newPage();
  await page.goto(host.base + '/');
  await page.waitForFunction(() => typeof state !== 'undefined' && state.data && t('error.requestTimeout') !== 'error.requestTimeout');
  await page.evaluate(() => {
    fetchState = async () => {}; state.eventSource?.close();
    globalThis.opener = document.body.appendChild(Object.assign(document.createElement('button'), {id: 'opener', textContent: 'open'}));
    opener.style.cssText = 'position:fixed;left:0;top:50%;z-index:1';
  });
  const active = () => page.evaluate(() => document.activeElement?.id || document.activeElement?.className || document.activeElement?.tagName);
  const inside = scope => page.evaluate(scope => Boolean(document.activeElement?.closest(scope)), scope);
  const loop = async (scope, name) => {
    const count = await page.evaluate(scope => document.querySelector(scope).querySelectorAll('button, select, input').length, scope);
    for (const key of ['Tab', 'Shift+Tab']) for (let step = 0; step < count + 2; step++) {
      await page.keyboard.press(key);
      assert.equal(await inside(scope), true, `${name}: ${key} ${step + 1} stays in the dialog, not ${await active()}`);
    }
  };
  for (const [type, start] of [['clear-playlist', 'confirm-cancel'], ['clear-history', 'confirm-cancel'], ['reset-data', 'confirm-cancel'], ['export-history', 'confirm-close']]) {
    await page.evaluate(type => { opener.onclick = () => openConfirm({type, message: 'x', x: 400, y: 300}); opener.focus(); }, type);
    await page.keyboard.press('Enter');
    await page.locator('#confirm-popover').waitFor({state: 'visible'});
    assert.equal(await active(), start, `${type} starts on its safe control`);
    await loop('#confirm-popover', type);
    await page.keyboard.press('Escape');
    await page.locator('#confirm-popover').waitFor({state: 'hidden'});
    assert.equal(await active(), 'opener', `${type} hands the keyboard back`);
  }

  const song = {id: 'a', title: '夜空', display_title: '夜空', requester_name: '小明', owner_name: 'UP', resolved_url: '', url: '', bvid: 'BV1GJ411x7h7'};
  await page.evaluate(song => { opener.onclick = () => openRatingPrompt(song, {manual: true}); opener.focus(); }, song);
  await page.keyboard.press('Enter');
  await page.locator('.rating-modal').waitFor({state: 'visible'});
  assert.equal(await inside('.rating-modal'), true, `the rating dialog takes the keyboard, not ${await active()}`);
  await loop('.rating-modal', 'rating');
  await page.evaluate(() => closeRatingPrompt());
  // Between songs the prompt opens by itself; it must not take a text field's keystrokes.
  const typed = await page.evaluate(song => {
    isItemRateable = () => true;
    const field = document.body.appendChild(document.createElement('input')); field.focus();
    openRatingPrompt({...song, id: 'b'});
    const kept = document.activeElement === field; closeRatingPrompt();
    field.blur(); openRatingPrompt({...song, id: 'c'});
    const taken = Boolean(document.activeElement?.closest('.rating-modal')); closeRatingPrompt(); field.remove();
    return {kept, taken};
  }, song);
  assert.deepEqual(typed, {kept: true, taken: true});

  // Waiting disables a button, which drops its focus. It returns unless the reader moved on.
  for (const [moved, expected] of [[false, 'opener'], [true, 'elsewhere']]) {
    await page.evaluate(() => {
      document.getElementById('elsewhere')?.remove();
      document.body.appendChild(Object.assign(document.createElement('button'), {id: 'elsewhere', textContent: 'else'}));
      opener.onclick = () => {
        opener.disabled = true; opener.setAttribute('aria-busy', 'true');
        globalThis.finish = () => { opener.disabled = false; opener.removeAttribute('aria-busy'); };
      };
      opener.focus();
    });
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => opener.disabled && document.activeElement === document.body);
    if (moved) await page.evaluate(() => document.getElementById('elsewhere').focus());
    await page.evaluate(() => finish()); await page.waitForTimeout(60);
    assert.equal(await active(), expected);
  }
  // A key press that started nothing claims no focus once a pointer is in use.
  await page.evaluate(() => { opener.onclick = null; opener.focus(); });
  await page.keyboard.press('Enter');
  await page.mouse.click(720, 4);
  await page.evaluate(() => { document.activeElement.blur(); opener.disabled = true; opener.setAttribute('aria-busy', 'true'); });
  await page.waitForTimeout(60);
  await page.evaluate(() => { opener.disabled = false; opener.removeAttribute('aria-busy'); }); await page.waitForTimeout(60);
  assert.equal(await active(), 'BODY');
});

// WebKit gives no focus to a tapped button and then draws the ring wherever a script puts the focus.
test('a dialog opened by touch on an iPhone shows no ring on its close button until a key is used', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, webkit, 'ios');
  const ring = () => page.evaluate(() => { const button = document.activeElement, style = getComputedStyle(button);
    return {id: button.id, visible: button.matches(':focus-visible'), line: style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) > 0}; });
  await page.touchscreen.tap(8, 8);
  await page.evaluate(() => { document.activeElement?.blur(); document.getElementById('android-remote-dialog').showModal(); });
  assert.deepEqual(await ring(), {id: 'android-remote-close', visible: true, line: false}, 'the engine asks for a ring, the page draws none');
  await page.keyboard.press('Shift');
  assert.equal((await ring()).line, true, 'a key brings it back');
});

// Whatever a script gives the focus to after a touch: a dialog, a heading, a list, a link, a switch. Only text
// fields and selects show it then, and the first key shows it everywhere. Hidden parts are shown for the look.
for (const [name, platform, remote] of [['desktop Host', 'desktop', false], ['phone Host', 'ios', false], ['Remote', 'ios', true]]) test(`after a touch no control of the ${name} but a field draws a focus ring`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, webkit, platform, {remote});
  const sweep = () => page.evaluate(() => {
    const still = document.createElement('style'); still.textContent = '*,*::before,*::after{transition:none!important;animation:none!important}'; document.head.append(still);
    const line = (node, part) => { const s = getComputedStyle(node, part); return s.outlineStyle === 'none' || !parseFloat(s.outlineWidth) ? '' : s.outlineWidth; };
    const look = node => node ? [line(node), line(node, '::before'), line(node, '::after'), getComputedStyle(node).boxShadow].join() : '';
    const show = node => { for (; node && node !== document.documentElement; node = node.parentElement) {
      node.inert = node.hidden = false; if (['dialog', 'details'].includes(node.localName)) node.setAttribute('open', '');
      const style = getComputedStyle(node); if (style.display === 'none') node.style.setProperty('display', 'flex', 'important');
      if (style.visibility !== 'visible') node.style.setProperty('visibility', 'visible', 'important');
    } };
    const drawn = new Set(); let asked = 0;
    for (const node of document.querySelectorAll('button, [role="button"], a[href], summary, dialog, [tabindex], input:is([type="checkbox"], [type="radio"], [type="range"], [type="file"])')) {
      if (!node.isConnected || node.matches('select')) continue;
      if (node.localName === 'dialog') node.tabIndex = -1;
      show(node); node.disabled = false; document.activeElement?.blur();
      const around = () => [node, node.nextElementSibling, node.parentElement].map(look).join(' ');
      const popover = node.nextElementSibling && getComputedStyle(node.nextElementSibling).display, before = around();
      node.focus({preventScroll: true});
      if (document.activeElement !== node) continue;
      if (node.matches(':focus-visible')) asked++;
      if (around() !== before && (!node.nextElementSibling || getComputedStyle(node.nextElementSibling).display === popover) && !node.matches('[aria-describedby]')) drawn.add(node.id || node.className || node.localName);
    }
    return {asked, drawn: [...drawn]};
  });
  // Before anybody did anything, and after a touch.
  assert.equal(await page.evaluate(() => document.documentElement.dataset.hostInputModality || document.documentElement.dataset.remoteInputModality), 'pointer');
  // The engine wants a ring everywhere, as WebKit does after a touch: only the page knows better.
  await page.keyboard.press('Tab');
  await page.evaluate(() => document.dispatchEvent(new PointerEvent('pointerdown', {bubbles: true})));
  const touched = await sweep();
  assert.ok(touched.asked > 150, String(touched.asked));
  assert.deepEqual(touched.drawn, []);
  await page.keyboard.press('Tab');
  const keyed = await sweep();
  assert.ok(keyed.drawn.length > 80, `a key brings the rings back: ${keyed.drawn.length}`);
});

// The keyboard on the screen sends keys as well, and its Done submits without a pointer.
for (const [engine, platform, remote] of [[webkit, 'ios', false], [chromium, 'android', false], [webkit, 'ios', true], [chromium, 'android', true]]) test(`${engine.name()} ${remote ? 'Remote' : platform + ' Host'}: typing on the screen leaves no focus line on the dialog that opens next`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, platform, {remote});
  const seen = () => page.evaluate(() => {
    const data = document.documentElement.dataset, button = [...document.querySelectorAll('button')].find(node => node.getClientRects().length && !node.disabled);
    button.focus({preventScroll: true}); const style = getComputedStyle(button);
    return {modality: data.hostInputModality || data.remoteInputModality, focused: document.activeElement === button, line: style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) > 0};
  });
  await page.evaluate(() => {
    const form = document.createElement('form'); form.id = 'typed-form'; form.innerHTML = '<input id="typed-field" type="text"><button type="submit">Go</button>';
    form.addEventListener('submit', event => { event.preventDefault(); form.dataset.sent = 'true'; }); document.body.append(form);
  });
  await page.locator('#typed-field').focus();
  await page.keyboard.type('Singer'); await page.keyboard.press('Enter');
  await page.waitForFunction(() => document.querySelector('#typed-form').dataset.sent === 'true');
  assert.deepEqual(await seen(), {modality: 'pointer', focused: true, line: false});
  // A real keyboard moves with Tab, also out of a field.
  await page.locator('#typed-field').focus(); await page.keyboard.press('Tab');
  assert.deepEqual(await seen(), {modality: 'keyboard', focused: true, line: true});
});

test('closing a song detail from the keyboard returns to a card with the shared focus line', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const line = await page.evaluate(() => {
    activateHostWorkspace('request');
    const probe = (html) => { const node = document.createElement('div'); node.innerHTML = html; document.querySelector('#host-workspace-request').append(node); return node.firstElementChild; };
    return [probe('<article class="search-result-item" tabindex="-1">A</article>'), probe('<button type="button">B</button>')].map((node, i) => (node.id = `focus-probe-${i}`, node.id));
  });
  const read = async id => { await page.keyboard.press('Shift'); await page.locator('#' + id).focus(); return page.locator('#' + id).evaluate(node => { const s = getComputedStyle(node); return [node.matches(':focus-visible'), s.outlineStyle, s.outlineWidth, s.outlineColor, s.outlineOffset]; }); };
  const [card, button] = [await read(line[0]), await read(line[1])];
  assert.equal(card[0], true);
  assert.deepEqual(card, button);
});

test('reduced motion stops the refresh icon, and the up-next page only fades', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const read = () => page.evaluate(() => {
    const overlay = playerDelayOverlay(), card = overlay.querySelector('.player-delay-card');
    const refresh = document.querySelector('.presentation-refresh-button');
    refresh.classList.add('is-loading');
    const phases = ['is-entering', 'is-leaving', 'is-compact is-entering', 'is-compact is-leaving'].map(names => {
      overlay.className = `player-delay-overlay ${names}`;
      const style = getComputedStyle(card);
      return {fades: getComputedStyle(overlay).animationName !== 'none', moves: style.animationName !== 'none' || style.transform !== 'none'};
    });
    const spins = getComputedStyle(refresh.querySelector('svg')).animationName !== 'none';
    refresh.classList.remove('is-loading');
    overlay.className = 'player-delay-overlay hidden';
    return {phases, spins};
  });
  await page.emulateMedia({reducedMotion: 'no-preference'});
  const moving = await read();
  assert.ok(moving.spins && moving.phases.every(phase => phase.fades && phase.moves), JSON.stringify(moving));
  await page.emulateMedia({reducedMotion: 'reduce'});
  const still = await read();
  assert.ok(!still.spins && still.phases.every(phase => phase.fades && !phase.moves), JSON.stringify(still));
});

test('typed links, names and song searches are never autocorrected or underlined as misspelled', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  for (const [entry, links] of [['/', ['url-input', 'modal-follow-uid-input', 'modal-favlist-uid-input']], ['/remote', ['url-input', 'sources-follow-uid-input', 'sources-favlist-uid-input']]]) {
    const context = await browser.newContext({viewport: {width: 393, height: 852}});
    await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
    const page = await context.newPage();
    await page.goto(host.base + entry);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    // Each page builds its search fields the first time they open.
    await page.evaluate(() => {
      for (const id of ['shared-search-query', 'search-query']) BilikaraBrowseSearch.primary(document.getElementById(id).form, {translate: t});
      for (const input of document.querySelectorAll('#follow-search-query, #favlist-search-query, #sources-follow-search-query, [data-d1-browse-search] input, [data-category-browse-search] input')) {
        const form = input.form;
        BilikaraBrowseSearch.sync(form, form.parentElement.insertBefore(document.createElement('div'), form), {translate: t, title: ''});
      }
    });
    const seen = await page.evaluate(links => ({
      checked: [...document.querySelectorAll('input:not([type]), input[type="text"], input[type="search"], input[type="url"]')]
        .filter(input => input.spellcheck && input.inputMode !== 'numeric').map(input => input.id || input.outerHTML.slice(0, 80)),
      links: links.map(id => [document.getElementById(id).autocapitalize, document.getElementById(id).getAttribute('autocorrect')]),
      searches: ['shared-search-query', 'search-query'].map(id => [document.getElementById(id).getAttribute('autocorrect'), document.getElementById(id).enterKeyHint]),
    }), links);
    assert.deepEqual(seen, {checked: [], links: links.map(() => ['none', 'off']), searches: [['off', 'search'], ['off', 'search']]}, entry);
    await context.close();
  }
});

test('the rating stars are announced as one named group of buttons', {skip, timeout: 60000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const seen = await page.evaluate(() => {
      setLanguage('en');
      openRatingPrompt({id: 'a', title: 'Song', requester_name: 'A', bvid: 'BV1GJ411x7h7'}, {manual: true});
      const row = document.querySelector('.rating-modal .rating-stars');
      return [row.getAttribute('role'), row.getAttribute('aria-label') === t('rating.scoreLabel'), [...row.children].map(star => [star.localName, star.getAttribute('aria-label')])];
    });
    assert.deepEqual(seen.slice(0, 2), ['group', true], remote ? 'Remote' : 'Host');
    assert.equal(seen[2].length, 5); assert.ok(seen[2].every(([tag, name], index) => tag === 'button' && name.includes(String(index + 1))), JSON.stringify(seen[2]));
  }
});

test('the Remote queue keeps the keyboard on the same action when it is redrawn', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {remote: true});
  await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {};
    const song = id => ({id, item_incarnation_id: id, display_title: `Song ${id}`, requester_name: 'Singer', cache_status: 'pending'});
    window.queue = (...ids) => { state.data = {...state.data, current_item: null, playlist: ids.map(song)}; renderQueue(state.data.playlist); };
    window.focused = () => { const node = document.activeElement; return [node.closest('[data-id]')?.dataset.id, node.dataset.action]; };
    queue('a', 'b');
  });
  const toggle = page.locator('#queue-list [data-id="b"] [data-action="toggle-menu"]').first();
  await page.keyboard.press('Tab'); await toggle.focus();
  await page.evaluate(() => queue('c', 'a', 'b'));
  assert.deepEqual(await page.evaluate(() => focused()), ['b', 'toggle-menu']);
  await page.keyboard.press('Enter');
  const inside = await page.evaluate(() => focused());
  assert.equal(inside[0], 'b'); assert.notEqual(inside[1], 'toggle-menu');
  await page.evaluate(() => queue('a', 'b'));
  assert.deepEqual(await page.evaluate(() => focused()), inside);
});

test('Escape that cancels an input-method candidate leaves the open layer alone', {skip, timeout: 90000}, async t => {
  const composing = (_node, selector) => document.querySelector(selector).dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', keyCode: 229, isComposing: true, bubbles: true, cancelable: true}));
  const host = await open(t, chromium, 'desktop');
  await host.page.setViewportSize({width: 760, height: 640});
  await host.page.locator('[data-host-workspace="users"]').click();
  const user = host.page.locator('#session-user-input');
  await user.focus();
  await user.evaluate(composing, '#session-user-input');
  await settled(host.page);
  assert.equal(await user.isVisible(), true, 'the tool sheet stays open while composing');
  await host.page.keyboard.press('Escape');
  await user.waitFor({state: 'hidden'});
  const {page} = await open(t, chromium, 'remote', {remote: true});
  await page.locator('#remote-identity-rename').click();
  const name = page.locator('#remote-identity-input');
  await name.focus();
  await name.evaluate(composing, '#remote-identity-input');
  await settled(page);
  assert.equal(await name.isVisible(), true, 'the rename sheet stays open while composing');
  await page.keyboard.press('Escape');
  await name.waitFor({state: 'hidden'});
});

test('a question asked from a row menu keeps the keyboard and hands it back to the row', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  await page.evaluate(() => {
    state.eventSource?.close(); fetchState = pollHostState = async () => {}; validatedRequesterNameForAdd = () => 'A';
    submitAddRequest = async () => { throw Object.assign(Error('duplicate'), {code: 'duplicate_session_request', payload: {}}); };
  });
  const active = () => page.evaluate(() => [document.activeElement.id, document.activeElement.dataset.action].filter(Boolean).join());
  for (const [list, action] of [['queue', 'remove'], ['history', 'history-remove'], ['history', 'history-tail']]) {
    await page.locator(`#work-rail-${list}`).click();
    const row = page.locator(list === 'queue' ? '.song-item[data-id="A1"]' : '.history-item').first();
    await row.locator('[data-action="toggle-menu"]').focus(); await page.keyboard.press('Enter');
    await row.locator(`[data-action="${action}"]`).focus(); await page.keyboard.press('Enter');
    await page.locator('#confirm-popover').waitFor({state: 'visible'}); await settled(page);
    assert.equal(await active(), 'confirm-cancel', action);
    await page.keyboard.press('Enter');
    await page.locator('#confirm-popover').waitFor({state: 'hidden'});
    assert.equal(await active(), 'toggle-menu', action);
  }
});

test('an open Remote history menu keeps the keyboard through updates', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {remote: true});
  await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {};
    window.show = count => { state.data = {...state.data, history: [1, 2].map(n => ({display_title: `Song ${n}`, original_url: `https://www.bilibili.com/video/BV1xx411c7m${n}`, requested_at: 1, request_count: count}))}; renderHistory(state.data.history); };
    window.focused = () => { const node = document.activeElement; return [node.closest('.history-item')?.querySelector('.history-title').textContent, node.dataset.action]; };
    elements.historyViewButton.click(); show(1);
  });
  await page.keyboard.press('Tab');
  await page.locator('#history-list [data-action="toggle-menu"]').nth(1).focus();
  await page.keyboard.press('Enter'); await page.keyboard.press('Tab');
  assert.deepEqual(await page.evaluate(() => focused()), ['Song 2', 'history-next']);
  // An update that leaves the history alone keeps the very same button; one that redraws it, the same action.
  assert.equal(await page.evaluate(() => { const node = document.activeElement; show(1); return document.activeElement === node; }), true);
  await page.evaluate(() => show(2));
  assert.deepEqual(await page.evaluate(() => focused()), ['Song 2', 'history-next']);
});

test('arrow keys on a phone stay on the row of Request tabs that is shown', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android');
  await page.locator('[data-android-page="request"]').click();
  const seen = [];
  await page.locator('#android-request-tabs [data-request-view="quick"], [data-request-view="quick"]').first().focus();
  for (const key of ['ArrowRight', 'ArrowRight']) {
    await page.keyboard.press(key); await page.waitForTimeout(60);
    seen.push(await page.evaluate(() => { const node = document.activeElement; return [node !== document.body && node.getClientRects().length > 0, node.getAttribute('aria-selected'), node.closest('[role="tablist"]')?.getClientRects().length > 0]; }));
  }
  // The first press opens a section with a row of its own; the second moves within it.
  assert.deepEqual(seen, [[true, 'true', true], [true, 'true', true]]);
});

test('the settings search finds the account sync switch in either state', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  await page.locator('#work-rail-settings').click();
  for (const [enabled, key] of [[true, 'userSync.disable'], [false, 'userSync.enable']]) {
    const found = await page.evaluate(async ([enabled, key]) => {
      state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
      state.data = {...state.data, user_sync: {...state.data.user_sync, enabled, status: enabled ? 'synced' : 'disabled'}}; BilikaraUserSync.sync();
      const input = document.getElementById('settings-find-input');
      if (document.getElementById('settings-find-trigger').getAttribute('aria-expanded') !== 'true') document.getElementById('settings-find-trigger').click();
      input.value = t(key); input.dispatchEvent(new Event('input', {bubbles: true}));
      return [...document.querySelectorAll('.settings-find-result-title')].map(node => node.textContent === t(key));
    }, [enabled, key]);
    assert.deepEqual(found, [true], key);
  }
});

test('Escape leaves only the layer it belongs to', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  await page.locator('#work-rail-queue').click();
  // Declining a move returns to the menu button of the song that asked.
  assert.deepEqual(await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const id = state.data.playlist[0].id;
    openConfirm({type: 'reorder-item', itemId: id, targetIndex: 0, focusItemId: id, message: 'Move?', x: 10, y: 10});
    elements.confirmCancel.focus();
    document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true, cancelable: true}));
    return [state.confirmIntent, document.activeElement.closest('.song-item')?.dataset.id === id, document.activeElement.dataset.action || document.activeElement.id];
  }), [null, true, 'toggle-menu']);
  // A page number being typed takes its own Escape.
  assert.deepEqual(await page.evaluate(() => {
    let reached = 0; document.addEventListener('keydown', () => { reached += 1; });
    const list = document.createElement('div'); document.getElementById('host-workspace-queue').append(list);
    BilikaraResultPager.create(list, {translate: t, renderItems: () => {}, reportError: () => {}});
    const input = list.closest('.result-page-viewport').parentElement.querySelector('[data-page-input]'), editor = input.closest('.result-pager-editor');
    const escape = () => input.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true, cancelable: true}));
    editor.classList.add('is-editing'); escape(); const typing = [reached, editor.classList.contains('is-editing')];
    escape(); return [typing, reached];
  }), [[0, false], 1]);
});

test('a session user moved with Alt and an arrow keeps the keyboard and stays in view', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  await page.locator('#work-rail-users').click();
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    let entries = Array.from({length: 60}, (_, index) => ({id: `u${index}`, name: `Singer ${index}`})), version = 1;
    const editor = state.sessionUserEditor, show = () => editor.render({...state.data, session_user_entries: entries, session_users_version: String(version)});
    editor.post = async (url, {edit}) => {
      const moved = entries.filter(user => edit.user_ids.includes(user.id)), rest = entries.filter(user => !edit.user_ids.includes(user.id));
      rest.splice(edit.before_user_id ? rest.findIndex(user => user.id === edit.before_user_id) : rest.length, 0, ...moved);
      entries = rest; version += 1; show();
    };
    show();
    const name = () => editor.list.querySelector('[data-user-id="u40"] .session-user-name'), seen = [];
    name().focus();
    for (const key of ['ArrowUp', 'ArrowDown']) {
      for (let step = 0; step < 30; step += 1) {
        document.activeElement.dispatchEvent(new KeyboardEvent('keydown', {key, altKey: true, bubbles: true, cancelable: true}));
        await new Promise(resolve => setTimeout(resolve, 0));
      }
      const list = editor.list.getBoundingClientRect(), tag = name().closest('.session-user-badge').getBoundingClientRect();
      seen.push({index: entries.findIndex(user => user.id === 'u40'), focused: document.activeElement === name(), inside: tag.top >= list.top - 1 && tag.bottom <= list.bottom + 1});
    }
    return seen;
  });
  assert.deepEqual(seen, [{index: 10, focused: true, inside: true}, {index: 40, focused: true, inside: true}]);
});

test('the part in use is announced in the row and in the full list', {skip, timeout: 90000}, async t => {
  for (const remote of [true, false]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const seen = await page.evaluate(() => {
      state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
      const parts = [['p1', '原唱'], ['p2', '伴奏']].map(([id, label], i) => ({id, label, page: i + 1, bound: true, audio_url: `/${id}.m4a`}));
      const item = {id: 'a', item_incarnation_id: 'a-1', display_title: 'a', cache_status: 'ready', video_media_url: '/v.mp4', selected_audio_variant_id: 'p2', audio_variants: parts};
      partOptionsForItem = () => parts; state.data = {...state.data, playback_mode: 'local', current_item: item};
      renderAudioVariantBar(item, 'local');
      const pressed = root => [...root.querySelectorAll('.audio-variant-button')].map(button => button.getAttribute('aria-pressed'));
      return {bar: pressed(elements.audioVariantBar), popover: pressed(elements.audioVariantPopover)};
    });
    assert.deepEqual(seen, {bar: ['false', 'true'], popover: ['false', 'true']}, remote ? 'Remote' : 'Host');
  }
});
