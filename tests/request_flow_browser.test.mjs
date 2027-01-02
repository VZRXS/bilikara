// Requesting, queueing, rating and confirming while other replies are still on
// their way, on the shipped Host and Remote pages of a real native Host.
import assert from 'node:assert/strict';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {open, prepareHost, skip} from './browser/native_page.mjs';

before(prepareHost, {timeout: 300000});

test('queue actions rest while no song is waiting, on the Host and the Remote', {skip, timeout: 90000}, async t => {
  for (const [remote, ids] of [[false, ['resort-playlist-button', 'clear-playlist-button']], [true, ['resort-playlist-button']]]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const [empty, waiting, busy] = await page.evaluate(ids => {
      const disabled = songs => { renderListHeader(Array(songs).fill({}), []); return ids.map(id => document.getElementById(id).disabled); };
      const result = [disabled(0), disabled(2)], resort = elements.resortPlaylistButton;
      // A running reorder keeps its own guard through a new snapshot.
      resort.disabled = true; resort.setAttribute('aria-busy', 'true'); state.resortingPlaylist = true;
      renderListHeader(Array(3).fill({}), []);
      return [...result, resort.disabled];
    }, ids);
    assert.deepEqual([empty, waiting, busy], [ids.map(() => true), ids.map(() => false), true], remote ? 'Remote' : 'Host');
  }
});

for (const engine of [chromium, webkit]) test(`${engine.name()} Remote: a queue that someone else empties leaves the keyboard at its tab`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, 'desktop', {remote: true});
  await page.evaluate(() => renderListHeader(Array(2).fill({}), []));
  await page.locator('#resort-playlist-button').focus();
  await page.evaluate(() => renderListHeader([], []));
  await page.waitForTimeout(100);
  assert.deepEqual(await page.evaluate(() => [document.activeElement.id, elements.resortPlaylistButton.disabled]), ['queue-view-button', true]);
});

for (const engine of [chromium, webkit]) for (const platform of ['desktop', 'android']) {
  test(`${engine.name()} ${platform} clearing the queue leaves the keyboard at its heading`, {skip, timeout: 60000}, async t => {
    const {page} = await open(t, engine, platform);
    await page.evaluate(() => { activateHostWorkspace('queue'); renderListHeader(Array(2).fill({}), []); });
    await page.locator('#clear-playlist-button').focus(); await page.keyboard.press('Enter');
    await page.waitForFunction(() => state.confirmIntent?.type === 'clear-playlist');
    await page.locator('#confirm-ok').focus(); await page.keyboard.press('Enter');
    await page.waitForFunction(() => !state.confirmIntent && elements.clearPlaylistButton.disabled);
    await page.waitForTimeout(100); // a focus on a disabled button is dropped with the next frame
    assert.equal(await page.evaluate(() => document.activeElement.id), 'workspace-queue-heading');
  });
}

for (const engine of [chromium, webkit]) for (const remote of [false, true]) {
  test(`${engine.name()} ${remote ? 'Remote' : 'Host'} buttons hold their place while they wait`, {skip, timeout: 90000}, async t => {
    const {page} = await open(t, engine, 'desktop', {remote, history: !remote});
    let release;
    const held = new Promise(done => { release = done; });
    t.after(() => release());
    await page.route(/\/api\/(gatcha\/refresh|player\/next)/, async route => { await held; await route.abort().catch(() => {}); });
    // Same press, waiting state and settled state for every button: only the label and its fill may change.
    const press = (selector, prepare = '') => page.evaluate(async ([selector, prepare]) => {
      const button = document.querySelector(selector);
      if (prepare) button.disabled = false;
      const boxes = () => [button, ...button.parentElement.querySelectorAll('button')].map(node => { const box = node.getBoundingClientRect(); return [Math.round(box.left), Math.round(box.width)]; });
      const read = () => ({boxes: boxes(), disabled: button.disabled, busy: button.getAttribute('aria-busy'), label: button.textContent.trim()});
      const rest = read(); button.click();
      await new Promise(done => setTimeout(done, 80));
      return {rest, wait: read()};
    }, [selector, prepare]);
    const settled = selector => page.waitForFunction(selector => document.querySelector(selector).getAttribute('aria-busy') !== 'true', selector);
    if (remote) {
      await page.locator('button[data-remote-request-view="sources"]').click();
      await page.locator('[data-remote-sources-mode="uids"]').click();
    } else {
      await page.evaluate(() => { activateHostWorkspace('request'); activateRequestSubview('sources'); });
      await page.locator('[data-sources-mode="uids"]').click();
    }
    await page.locator('#refresh-gatcha-cache-button').waitFor();
    const refresh = await press('#refresh-gatcha-cache-button', 'enable');
    assert.equal(refresh.wait.busy, 'true');
    assert.notEqual(refresh.wait.label, refresh.rest.label);
    assert.deepEqual(refresh.wait.boxes, refresh.rest.boxes, 'a shorter waiting label leaves the row where it was');
    if (!remote) {
      await page.evaluate(() => activateHostWorkspace('queue'));
      const next = await press('#next-button');
      assert.deepEqual([next.rest.disabled, next.wait.disabled, next.wait.busy], [false, true, 'true'], 'Next answers the press at once');
      await page.evaluate(() => render());
      assert.equal(await page.locator('#next-button').isDisabled(), true, 'a snapshot during the wait keeps it busy');
    }
    release();
    await settled('#refresh-gatcha-cache-button');
    assert.equal(await page.locator('#refresh-gatcha-cache-button').evaluate(node => node.style.minWidth), '');
    if (!remote) { await settled('#next-button'); assert.equal(await page.locator('#next-button').isDisabled(), false); }
  });
}

test('every confirmation names its action and keeps both actions inside a 320px screen', {skip, timeout: 90000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  await page.setViewportSize({width: 320, height: 640});
  await page.evaluate(() => { fetchState = async () => {}; state.eventSource?.close(); });
  const generic = new Set();
  for (const language of ['zh', 'en', 'ja']) {
    generic.add(await page.evaluate(language => { setLanguage(language); return t('common.confirm'); }, language));
    for (const [type, message] of [['clear-playlist', 'list.clearConfirm'], ['clear-history', 'history.clearConfirm'], ['clear-cache', 'service.clearCacheConfirm'],
      ['reset-data', 'service.resetDataConfirm'], ['reset-player', 'service.resetPlayerConfirm'], ['remove-item', 'list.removeConfirm'], ['remove-history', 'history.removeConfirm'],
      ['duplicate-add', 'request.duplicateActive'], ['gatcha-uid-add', 'gatcha.confirmPullAll']]) {
      const shown = await page.evaluate(([type, message]) => {
        openConfirm({type, message: t(message), x: 160, y: 200});
        const popover = document.getElementById('confirm-popover'), edge = popover.getBoundingClientRect(), style = getComputedStyle(popover);
        const right = edge.right - parseFloat(style.paddingRight) - parseFloat(style.borderRightWidth);
        const buttons = [...popover.querySelectorAll('.confirm-actions button')].filter(node => node.getClientRects().length).map(node => ({box: node.getBoundingClientRect(), cut: node.scrollWidth > node.clientWidth}));
        const result = {text: document.getElementById('confirm-ok').textContent, message: document.getElementById('confirm-text').textContent, cut: buttons.some(button => button.cut),
          fills: Math.abs(buttons.at(-1).box.right - right) < 2, inside: edge.left >= 0 && edge.right <= innerWidth};
        closeConfirm(); return result;
      }, [type, message]);
      assert.ok(shown.text && !generic.has(shown.text) && !/\./.test(shown.text), `${language} ${type}: ${shown.text}`);
      assert.deepEqual({cut: shown.cut, fills: shown.fills, inside: shown.inside}, {cut: false, fills: true, inside: true}, `${language} ${type}`);
      if (language === 'zh') assert.doesNotMatch(shown.message, /\bdata\b/, 'a folder name is not a user-facing word');
    }
  }
  const {page: remote} = await open(t, chromium, 'phone', {remote: true});
  assert.ok(await remote.evaluate(() => document.querySelector('#duplicate-request-dialog .primary-button').textContent === t('request.duplicateAction')), 'Remote names the repeat request the same way');
});

for (const engine of [chromium, webkit]) {
  test(engine.name() + ' Remote asks in its own page when the web view has no browser dialog', {skip, timeout:120000}, async t => {
    const {page} = await open(t, engine, 'ios', {history:true, remote:true});
    const dialog = page.locator('#duplicate-request-dialog'), confirm = dialog.locator('[value="confirm"]');
    const retries = [], retried = async count => { for (let i = 0; i < 100 && retries.length < count; i++) await page.waitForTimeout(30); assert.equal(retries.length, count); };
    await page.route('**/api/cache/retry', route => { retries.push(route.request().postDataJSON().item_id); return route.fulfill({status:409, json:{ok:false, error:'fixture'}}); });
    const silent = async () => { await page.evaluate(() => { window.confirm = () => false; setLanguage('zh'); }); };
    const answer = async (value, title, action) => {
      await dialog.waitFor({state:'visible'});
      const shown = {title: await dialog.locator('h2').innerText(), action: await confirm.innerText(), danger: await confirm.evaluate(node => node.classList.contains('action-destructive'))};
      assert.deepEqual(shown, {title, action, danger: action === '移除'});
      const text = await dialog.locator('#duplicate-request-message').innerText();
      await dialog.locator('.history-export-actions [value="' + value + '"]').tap();
      await dialog.waitFor({state:'hidden'});
      return text;
    };
    await silent();
    const row = page.locator('#queue-list .queue-item').first(), menu = row.locator('[data-action="toggle-menu"]');
    const press = async action => { if (await menu.getAttribute('aria-expanded') !== 'true') await menu.tap(); await row.locator('[data-action="' + action + '"]').tap(); };
    const title = await page.evaluate(() => state.data.playlist[0].display_title), id = await page.evaluate(() => state.data.playlist[0].id);
    // The next snapshot takes the fixture's failed mark away again.
    const retry = async () => { for (;;) {
      await page.evaluate(() => syncQueueItemRetryButton(document.querySelector('#queue-list .queue-item'), {...state.data.playlist[0], cache_status:'failed'}));
      if (await row.locator('[data-action="retry-cache"]').tap({timeout:1000}).then(() => true, () => false)) return;
    } };
    await retry(); assert.ok((await answer('cancel', '重新缓存', '重新缓存')).includes(title)); assert.deepEqual(retries, []);
    await retry(); await answer('confirm', '重新缓存', '重新缓存');
    await retried(1); assert.deepEqual(retries, [id]);
    await page.evaluate(() => { const item = state.data.current_item, button = document.createElement('button');
      button.id = 'current-cache-retry'; button.dataset.id = item.id; button.dataset.itemIncarnationId = item.item_incarnation_id;
      elements.currentCacheState.append(button); button.click(); });
    await answer('confirm', '重新缓存', '重新缓存');
    await retried(2);
    await press('remove'); assert.ok((await answer('cancel', '移除歌曲', '移除')).includes(title)); assert.equal(await page.evaluate(() => state.data.playlist.length), 1);
    await press('remove'); await answer('confirm', '移除歌曲', '移除');
    await page.waitForFunction(() => state.data.playlist.length === 0);
    await page.evaluate(() => { previewGatchaUid = async uid => ({uid, name:'测试 UP'}); addGatchaUid = async uid => { window.added = uid; return {uid}; };
      addGatchaUidFromInput({value:'123'}); });
    assert.match(await answer('confirm', '添加 UID', '拉取稿件'), /测试 UP/);
    await page.waitForFunction(() => window.added === '123');
    // Another device takes the name that already exists in this session.
    await page.context().clearCookies(); await page.reload();
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data && !state.remoteIdentityChecking && t('list.removeTitle') !== 'list.removeTitle');
    await silent();
    await page.locator('#remote-identity-input').fill('A'); await page.locator('#remote-identity-form button[type="submit"]').tap();
    await answer('confirm', '用户名已存在', '认领身份');
    await page.waitForFunction(() => state.remoteIdentity.registered && state.remoteIdentity.name === 'A');
  });
}

test('a notice stays until it can be read, and a press on it closes it and reaches nothing below', {skip, timeout: 60000}, async t => {
  for (const remote of [false, true]) {
    const client = remote ? 'Remote' : 'Host', {page} = await open(t, chromium, 'phone', {remote});
    // Only the steps below pass time: an installed clock goes on by itself.
    await page.clock.install({time: new Date(100_000)}); await page.clock.pauseAt(new Date(101_000));
    const shown = () => page.evaluate(() => document.getElementById('app-toast').checkVisibility());
    const show = (key, isError) => page.evaluate(([key, isError]) => { setAppMessage(t(key), isError); }, [key, isError]);
    await show('cast.receiverError.qr_lebo', true);
    await page.clock.runFor(7000); assert.equal(await shown(), true, `${client}: a two-sentence error is still there after seven seconds`);
    await page.clock.runFor(5100); assert.equal(await shown(), false, client);
    await show('error.requestFailed', true); await page.clock.runFor(5000); assert.equal(await shown(), true, `${client}: a short error keeps five seconds`);
    await page.clock.runFor(400); assert.equal(await shown(), false, client);
    await show('remote.copySuccess', false); await page.clock.runFor(3500); assert.equal(await shown(), false, `${client}: a short confirmation leaves soon`);

    // A button right under the notice, a menu beside it and a field that is being typed into.
    await show('remote.copySuccess', false);
    const at = await page.evaluate(() => {
      const box = document.getElementById('app-toast').getBoundingClientRect(), make = (tag, css) => {
        const node = document.createElement(tag); node.style.cssText = `position:fixed;z-index:1;${css}`; document.body.append(node); return node;
      };
      const below = make('button', `left:${box.left}px;top:${box.top}px;width:${box.width}px;height:${box.height}px`), field = make('input', 'left:20px;top:60px');
      window.seen = [];
      for (const type of ['pointerdown', 'mousedown', 'mouseup', 'click']) below.addEventListener(type, () => seen.push(type));
      for (const type of ['pointerdown', 'click']) document.addEventListener(type, () => seen.push(`beside ${type}`));
      field.focus();
      return {x: box.left + box.width / 2, y: box.top + box.height / 2};
    });
    const seen = () => page.evaluate(() => { const list = seen.splice(0); return [list, document.activeElement.tagName]; });
    for (const press of [() => page.touchscreen.tap(at.x, at.y), () => page.mouse.click(at.x, at.y)]) {
      // One that has just come up under the finger was meant for something else.
      await show('remote.copySuccess', false); await press();
      assert.deepEqual([await shown(), ...await seen()], [true, [], 'INPUT'], client);
      await page.clock.runFor(600); await press();
      assert.deepEqual([await shown(), ...await seen()], [false, [], 'INPUT'], client);
    }
    await show('remote.copySuccess', false);
    // It leaves while the finger is still down.
    const finger = await page.context().newCDPSession(page), touch = (type, touchPoints) => finger.send('Input.dispatchTouchEvent', {type, touchPoints});
    await touch('touchStart', [at]); await page.clock.runFor(4000); assert.equal(await shown(), false, client); await touch('touchEnd', []);
    await page.waitForTimeout(100);
    const [late] = await seen();
    assert.ok(!late.includes('click'), `${client}: ${late}`);
    await page.touchscreen.tap(at.x, at.y);
    assert.ok((await seen())[0].includes('click'), `${client}: without the notice the button answers`);

    // A dialog on top of the page counts a press on the notice as its own backdrop.
    await show('remote.copySuccess', false);
    const covered = await page.evaluate(({x, y}) => {
      const dialog = document.createElement('dialog'); dialog.style.cssText = 'margin:0;left:10px;top:10px;width:120px;height:60px'; document.body.append(dialog);
      BilikaraExportGuard.bindBackdropDismiss(dialog, () => true); dialog.showModal(); window.tested = dialog;
      return document.elementFromPoint(x, y) === dialog;
    }, at);
    assert.equal(covered, true, client);
    await page.clock.runFor(600);
    await page.mouse.click(at.x, at.y); assert.equal(await page.evaluate(() => tested.open), true, client);
    await page.mouse.click(at.x, 300); assert.equal(await page.evaluate(() => tested.open), false, `${client}: a press beside both closes it`);
  }
});

test('Remote commands stay busy until their own reply', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {remote: true});
  const seen = await page.evaluate(async () => {
    const wait = ms => new Promise(done => setTimeout(done, ms)), busy = button => [button.disabled, button.getAttribute('aria-busy')];
    const held = () => { const calls = []; return [calls, (...args) => new Promise(done => calls.push({args, done}))]; };
    state.eventSource?.close();
    // A track switch stays locked past its debounce, whatever a refresh does meanwhile.
    const [switches, post] = held(), [reads, read] = held(), [adds, add] = held();
    apiPostExactStateCommand = post; fetchState = read; submitAddRequestWithDuplicateConfirm = add;
    const track = id => ({id, label: id, page: 1, audio_url: '/' + id});
    const item = {id: 'song', item_incarnation_id: 'song', display_title: 'Song', cache_status: 'ready', audio_variants: [track('a'), track('b'), track('c')], selected_audio_variant_id: 'a'};
    applyStateSnapshot({...state.data, state_revision: currentStateRevision() + 1, current_item: item});
    const press = id => { const button = document.createElement('button'); Object.assign(button.dataset, {variantId: id, itemId: 'song', bound: 'true'}); return handleAudioVariantSelection({target: button}); };
    const first = press('b');
    const refresh = elements.refreshButton;
    refresh.click(); refresh.click();
    const reading = [reads.length, ...busy(refresh)];
    reads[0].done(); await wait(400);
    void press('c');
    const track2 = [switches.length, audioVariantSwitchLocked()];
    switches[0].done({commandApplied: true}); await first; await wait(400);
    const released = audioVariantSwitchLocked();
    // Both request actions say they are working while they are.
    elements.urlInput.value = 'BV1xx411c7mD';
    const button = elements.addNextButton, text = button.textContent, sent = submitRequest('next');
    const adding = busy(button);
    await wait(0); adds[0].done({cancelled: true}); await sent;
    return {reading, idle: busy(refresh), track2, released, adding, after: [...busy(button), button.textContent === text]};
  });
  assert.deepEqual(seen, {reading: [1, true, 'true'], idle: [false, null], track2: [1, true], released: false,
    adding: [true, 'true'], after: [false, null, true]});
});

test('a track switch the Host never answers lets go again and says so', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {remote: true});
  const seen = await page.evaluate(async () => {
    const later = window.setTimeout, wait = ms => new Promise(done => later(done, ms)), said = [], track = id => ({id, label: id, page: 1, audio_url: '/' + id});
    state.eventSource?.close();
    applyStateSnapshot({...state.data, state_revision: currentStateRevision() + 1, current_item: {id: 'song', item_incarnation_id: 'song', display_title: 'Song', cache_status: 'ready',
      audio_variants: [track('a'), track('b')], selected_audio_variant_id: 'a'}});
    setFormMessage = (...message) => said.push(message);
    window.setTimeout = (run, ms) => later(run, ms >= 5000 ? 200 : ms);
    window.fetch = (url, {signal} = {}) => new Promise((_, fail) => signal?.addEventListener('abort', () => fail(new DOMException('', 'AbortError'))));
    const button = document.createElement('button'); Object.assign(button.dataset, {variantId: 'b', itemId: 'song', bound: 'true'});
    void handleAudioVariantSelection({target: button}); await wait(50);
    const held = audioVariantSwitchLocked(); await wait(900);
    return {held, after: audioVariantSwitchLocked(), said, wanted: t('error.requestTimeout')};
  });
  assert.deepEqual(seen, {held: true, after: false, said: [[seen.wanted, true]], wanted: seen.wanted});
});

test('an admin confirmation starts on Cancel and tints only its danger', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const seen = await page.evaluate(() => {
    state.developerMode = true;
    const sample = document.body.appendChild(document.createElement('button')); sample.className = 'next-button';
    const primary = getComputedStyle(sample).backgroundColor; sample.remove();
    return Object.fromEntries(['reset-tags', 'blacklist-release', 'delete-entry', 'reject-entry'].map(action => {
      openDeveloperTagResetModal({bvid: 'BV1xx411c7mD', title: 'Song', fields: {mid: '42'}}, action);
      elements.developerTagResetModal.getAnimations({subtree: true}).forEach(animation => animation.finish());
      const fill = node => getComputedStyle(node).backgroundColor, confirm = elements.developerTagResetConfirm;
      const view = [document.activeElement === confirm ? 'confirm' : document.activeElement === elements.developerTagResetCancel ? 'cancel' : '',
        fill(confirm) !== primary, Math.round(confirm.getBoundingClientRect().height)];
      closeDeveloperTagResetModal({restoreFocus: false});
      return [action, view];
    }));
  });
  // Reject is the reviewer's repeated step: Enter confirms it by design.
  assert.deepEqual(seen, {'reset-tags': ['cancel', true, 44], 'blacklist-release': ['cancel', false, 44], 'delete-entry': ['cancel', true, 44], 'reject-entry': ['confirm', true, 44]});
});

// Stars, tabs and Save were all grey for a YouTube song, a skipped song or a second
// rating, and nothing said which of the three it was.
test('a rating dialog that takes no rating says why', {skip, timeout: 90000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const seen = await page.evaluate(async () => {
      state.eventSource?.close(); fetchState = async () => {}; if (typeof pollHostState === 'function') pollHostState = async () => {}; setLanguage('en');
      const song = {id: 'now', item_id: 'now', bvid: 'BV17x411w7KC', title: 'Now', owner_name: 'Uploader', owner_mid: 42, requester_name: selectedRequesterName()};
      const tube = {...song, bvid: '', owner_mid: 0, media_source: {provider: 'youtube', video_id: 'YE7VzlLtp-4'}, url: 'https://www.youtube.com/watch?v=YE7VzlLtp-4'};
      const read = (current, played = [], ratings = []) => {
        Object.assign(state.data, {current_item: current, session_played: played, song_ratings: ratings});
        openRatingPrompt(current, {manual: true});
        const root = document.querySelector('.rating-modal:not(.closing)');
        if (played.length) root.querySelector('[data-rating-tab="previous"]').click();
        const shown = selector => root.querySelector(selector).getClientRects().length > 0;
        const result = {text: root.querySelector('[data-rating-message]').textContent, stars: shown('.rating-stars'), actions: shown('.rating-actions'), save: !root.querySelector('[data-rating-submit]').disabled};
        closeRatingPrompt(); return result;
      };
      return {wanted: ['rating.bilibiliOnly', 'rating.notHeard', 'rating.ratedTitle'].map(key => t(key)), ready: read(song), tube: read(tube),
        skipped: read(song, [{...song, id: 'before', item_id: 'before', threshold_reached: false}]),
        rated: read(song, [], [{play_id: 'now', status: 'accepted', score: 4, session_user_name: selectedRequesterName(), session_user_id: ratingSubmissionUserId(song)}]),
        // The other song is Bilibili's, so the dialog begins there; with neither the button says why it is off.
        doors: [[song, []], [tube, []], [tube, [{...song, id: 'before', item_id: 'before', threshold_reached: true}]], [tube, [{...tube, id: 'before', item_id: 'before', threshold_reached: true}]], [song, [{...tube, id: 'before', item_id: 'before'}]]].map(([current, played]) => {
          Object.assign(state.data, {current_item: current, session_played: played, song_ratings: []});
          renderCurrentRatingButton(current); openRatingPrompt(current, {manual: true});
          const root = document.querySelector('.rating-modal:not(.closing)'), tabs = [...root.querySelectorAll('[data-rating-tab]')];
          const result = [!elements.openRatingButton.disabled, elements.openRatingButton.title === t('rating.bilibiliOnly'), tabs.find(n => n.getAttribute('aria-selected') === 'true').dataset.ratingTab, tabs.filter(n => n.disabled).map(n => n.dataset.ratingTab).sort().join()];
          closeRatingPrompt(); return result;
        }),
        // A Host that takes no ratings at all: how much was heard is not the reason.
        closed: (state.data.capabilities = {...state.data.capabilities, song_rating: false}, read(song))};
    });
    assert.deepEqual(seen, {wanted: seen.wanted, ready: {text: '', stars: true, actions: true, save: true}, tube: {text: seen.wanted[0], stars: false, actions: false, save: false},
      skipped: {text: seen.wanted[1], stars: true, actions: true, save: false}, rated: {text: seen.wanted[2], stars: true, actions: true, save: false},
      doors: [[true, false, 'current', 'previous'], [false, true, 'current', 'current,previous'], [true, false, 'previous', 'current'], [false, true, 'current', 'current,previous'], [true, false, 'current', 'previous']],
      closed: {text: '', stars: true, actions: true, save: false}}, remote ? 'Remote' : 'Host');
    assert.ok(seen.wanted.every(text => text && !text.startsWith('rating.')));
  }
});

test('a new song loses its tint on time in a list that is hidden meanwhile', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const seen = await page.evaluate(async () => {
    const list = document.createElement('ol'), row = list.appendChild(document.createElement('li')), added = BilikaraMediaList.additions();
    document.body.append(list); added.sync([{id: 'a'}]); added.sync([{id: 'a'}, {id: 'b'}]); added.paint(row, 'b');
    list.hidden = true;
    const start = row.classList.contains('is-just-added');
    await new Promise(done => setTimeout(done, 3000));
    list.hidden = false;
    const end = row.classList.contains('is-just-added'); list.remove();
    return {start, end};
  });
  assert.deepEqual(seen, {start: true, end: false});
});

test('dragging a queued song toward the dock scrolls down even when little of the list shows', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'remote', {remote: true});
  await page.setViewportSize({width: 393, height: 640});
  await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {};
    applyStateSnapshot({...state.data, state_revision: currentStateRevision() + 1,
      playlist: Array.from({length: 20}, (_, i) => ({id: `song${i}`, item_incarnation_id: `song${i}`, display_title: `Song ${i}`, requester_name: 'A', cache_status: 'ready', audio_variants: []}))});
  });
  await page.locator('.queue-item[data-id="song19"]').waitFor({state: 'attached'});
  const start = await page.evaluate(() => {
    const list = document.getElementById('queue-list'), dock = document.getElementById('playback-dock').getBoundingClientRect().top;
    document.scrollingElement.scrollTop += list.getBoundingClientRect().top - (dock - 70);
    const handle = list.querySelector('[data-drag-handle]').getBoundingClientRect();
    return {dock, shown: dock - list.getBoundingClientRect().top, x: handle.left + handle.width / 2, y: handle.top + handle.height / 2, at: document.scrollingElement.scrollTop};
  });
  await page.mouse.move(start.x, start.y); await page.mouse.down();
  for (let i = 0; i < 6; i++) await page.mouse.move(start.x, start.dock - 20 - (i % 2));
  const down = await page.evaluate(() => [state.dragMoved, document.scrollingElement.scrollTop]);
  await page.evaluate(() => document.dispatchEvent(new PointerEvent('pointercancel', {pointerId: state.dragPointerId, bubbles: true})));
  await page.mouse.up();
  assert.ok(start.shown > 60 && start.shown < 80 && down[0] && down[1] > start.at, JSON.stringify({start, down}));
});

test('a request that lands late closes only the details it was sent from', {skip, timeout: 90000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const seen = await page.evaluate(async remote => {
      const wait = () => new Promise(done => setTimeout(done, 300));
      state.eventSource?.close(); initSearchDetailController(); let accept;
      const reply = () => new Promise(done => { accept = () => done(remote ? {data: state.data} : true); });
      if (remote) submitAddRequestWithDuplicateConfirm = reply; else { submitAddRequest = reply; validatedRequesterNameForAdd = () => 'Singer'; }
      const song = id => ({url: 'https://www.bilibili.com/video/' + id, bvid: id, title: id}), shown = () => searchDetailController.isOpen() && document.querySelector('.song-detail-title').textContent;
      const send = async later => {
        searchDetailController.open({...song('BV1xx411c7mD'), detailSource: 'shared', detailOwner: 'shared'});
        searchDetailController.root.querySelector('[data-song-detail-request]').click();
        if (later) { searchDetailController.close({immediate: true}); searchDetailController.open(song('BV17x411w7KC')); }
        while (!accept) await new Promise(done => setTimeout(done));
        accept(); accept = null; await wait(); const result = shown();
        searchDetailController.close({immediate: true}); return result;
      };
      return [await send(true), await send(false)];
    }, remote);
    assert.deepEqual(seen, ['BV17x411w7KC', false], remote ? 'Remote' : 'Host');
  }
});

test('an account without public folders is not asked to choose one', {skip, timeout: 90000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const said = await page.evaluate(async () => {
      state.eventSource?.close(); const words = [];
      previewGatchaFavlist = async () => ({uid: '42', folders: []}); gatchaSourceBusy = () => false; setAppMessage = message => { if (message) words.push(message); };
      await previewGatchaFavlistFromInput({value: '42'});
      return words.map(word => word === t('favlist.none') ? 'none' : word);
    });
    assert.deepEqual(said, ['none'], remote ? 'Remote' : 'Host');
  }
});

test('a blocklist that arrives late leaves the open catalog tool in place, and a language switch relabels it', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const seen = await page.evaluate(async () => {
    const wait = () => new Promise(done => setTimeout(done, 50)), view = () => Object.keys(elements.catalogAdvancedContent.firstElementChild?.dataset || {}).join();
    state.eventSource?.close(); setDeveloperMode(true); state.bilikaraSecret = 'fixture'; activateHostWorkspace('request'); activateRequestSubview('discover');
    let answer; fetchBlacklistItems = () => new Promise(done => { answer = done; });
    const press = tool => [...elements.catalogToolButtons].find(button => button.dataset.catalogTool === tool).click();
    press('blacklist'); const first = view();
    elements.catalogAdvancedBack.click(); press('maintenance');
    answer({items: [], total: 0}); await wait(); const kept = view();
    elements.catalogAdvancedBack.click(); press('blacklist'); setLanguage('en');
    return {first, kept, label: elements.catalogAdvancedContent.querySelector('[data-blacklist-previous]').textContent === t('search.blacklistPrevious')};
  });
  assert.deepEqual(seen, {first: 'blacklistView', kept: 'maintenanceView', label: true});
});

async function openRatingPair(page) {
  await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; if (typeof pollHostState === 'function') pollHostState = async () => {};
    const song = {id: 'now', item_id: 'now', bvid: 'BV17x411w7KC', title: 'Song', requester_name: selectedRequesterName()};
    Object.assign(state.data, {current_item: song, session_played: [{...song, id: 'before', item_id: 'before', threshold_reached: true}],
      song_ratings: [{play_id: 'before', session_user_name: selectedRequesterName(), status: 'failed', score: 4}]});
    openRatingPrompt(song, {manual: true});
    const root = state.ratingPromptElement;
    await Promise.allSettled(root.getAnimations({subtree: true}).filter(a => a.effect.getTiming().iterations !== Infinity).map(a => a.finished));
  });
}

for (const remote of [false, true]) test(`${remote ? 'Remote' : 'Host'} keeps the left edge of the rating text visible while sliding`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {remote});
  await page.setViewportSize({width: 360, height: 780});
  await openRatingPair(page);
  const samples = await page.evaluate(async () => {
    const root = state.ratingPromptElement;
    const title = root.querySelector('.rating-song-title'), box = title.getBoundingClientRect();
    // A clipped node still has its full bounding box. Hit-test just inside the left edge.
    const sample = () => {
      const visible = ['.rating-song-title', '.rating-owner', '.rating-link'].map(selector => {
        const node = root.querySelector(selector), r = node.getBoundingClientRect();
        return node.contains(document.elementFromPoint(r.left + 1, r.top + r.height / 2));
      });
      return {dx: root.querySelector('.rating-song-title').getBoundingClientRect().left - box.left, visible};
    };
    const touch = (type, dx) => {
      const points = [{identifier: 1, target: title, clientX: box.left + box.width / 2 + dx, clientY: box.top + box.height / 2}];
      title.dispatchEvent(Object.assign(new Event(type, {bubbles: true, cancelable: true}), {touches: points, changedTouches: points}));
    };
    const result = [];
    for (const dx of [-48, 48]) {
      touch('touchstart', 0); touch('touchmove', dx);
      result.push(sample());
      touch('touchcancel', dx);
    }
    root.querySelector('[data-rating-tab="previous"]').click();
    await new Promise(requestAnimationFrame);
    const moving = root.getAnimations({subtree: true}).filter(a => a.effect.target.closest('[data-rating-content]'));
    for (const ms of [30, 70]) {
      for (const a of moving) { a.pause(); a.currentTime = ms; }
      await new Promise(requestAnimationFrame);
      result.push(sample());
    }
    return result;
  });
  assert.deepEqual(samples.map(s => Math.sign(s.dx)), [-1, 1, -1, -1], 'the title slides with the song');
  for (const sample of samples) assert.deepEqual(sample.visible, [true, true, true], JSON.stringify(samples));
});

for (const remote of [false, true]) test(`${remote ? 'Remote' : 'Host'} leaves the first star clear of the landscape cover`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, webkit, 'android', {remote});
  await page.setViewportSize({width: 780, height: 360});
  await openRatingPair(page);
  const point = await page.evaluate(() => {
    const root = state.ratingPromptElement, title = root.querySelector('.rating-song-title');
    const cover = root.querySelector('.song-detail-cover'), star = root.querySelector('[data-rating-score="1"]');
    const edge = cover.getBoundingClientRect().right, left = star.getBoundingClientRect().left;
    const box = title.getBoundingClientRect();
    for (const [type, dx] of [['touchstart', 0], ['touchmove', 180]]) {
      const points = [{identifier: 1, target: title, clientX: box.left + 10 + dx, clientY: box.top + box.height / 2}];
      title.dispatchEvent(Object.assign(new Event(type, {bubbles: true, cancelable: true}), {touches: points, changedTouches: points}));
    }
    const r = star.getBoundingClientRect(), x = r.left + 1, y = r.top + r.height / 2;
    const right = cover.getBoundingClientRect().right;
    const clear = right > edge && right <= left && r.left === left && document.elementFromPoint(x, y) === star;
    title.dispatchEvent(new Event('touchcancel', {bubbles: true}));
    return {clear, x, y};
  });
  assert.ok(point.clear);
  await page.touchscreen.tap(point.x, point.y);
  assert.equal(await page.locator('.rating-modal [data-rating-score="1"]').getAttribute('aria-pressed'), 'true');
});

// Hold the real tab entrance in flight. A press used to cancel two nested
// translations and move the third star out from under a stationary pointer.
for (const [engine, platform, width] of [[chromium, 'desktop', 412], [webkit, 'android', 360]]) {
  for (const remote of [false, true]) test(`${engine.name()} ${remote ? 'Remote' : 'Host'} keeps the pressed star still while the previous song slides in`, {skip, timeout: 60000}, async t => {
    const {page} = await open(t, engine, platform, {remote});
    await page.setViewportSize({width, height: 900});
    const sent = [];
    await page.route('**/api/rating/submit', async route => {
      sent.push(route.request().postDataJSON());
      await route.fulfill({json: {ok: true, data: {success: true}}});
    });
    await openRatingPair(page);
    const point = await page.evaluate(async () => {
      const root = state.ratingPromptElement;
      root.querySelector('[data-rating-tab="previous"]').click();
      await new Promise(requestAnimationFrame);
      const moving = root.getAnimations({subtree: true}).filter(a => a.effect.target.closest('[data-rating-content]'));
      for (const animation of moving) { animation.pause(); animation.currentTime = 32; }
      await new Promise(requestAnimationFrame);
      const star = root.querySelector('[data-rating-score="3"]'), box = star.getBoundingClientRect();
      const x = box.x + box.width / 2, y = box.y + box.height / 2;
      const previous = root.querySelector('[data-rating-score][aria-pressed="true"]').dataset.ratingScore;
      return {x, y, left: box.x, previous, moving: moving.length, hit: document.elementFromPoint(x, y).closest('button') === star};
    });
    assert.equal(point.previous, '4');
    assert.ok(point.moving && point.hit);
    if (platform === 'android') await page.touchscreen.tap(point.x, point.y);
    else await page.mouse.click(point.x, point.y);
    const star = page.locator('.rating-modal [data-rating-score="3"]');
    assert.equal(await star.getAttribute('aria-pressed'), 'true');
    assert.equal((await star.boundingBox()).x, point.left);
    await page.locator('.rating-modal [data-rating-submit]').click();
    await page.waitForFunction(() => !state.ratingPendingKeys.size);
    assert.deepEqual(sent.map(({play_id, score}) => [play_id, score]), [['before', 3]]);
  });
}

test('pressing the open rating tab again keeps the stars already picked', {skip, timeout: 90000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    assert.equal(await page.evaluate(() => {
      state.eventSource?.close(); fetchState = async () => {}; if (typeof pollHostState === 'function') pollHostState = async () => {};
      state.data.current_item = {id: 'now', item_id: 'now', bvid: 'BV17x411w7KC', title: 'Now', owner_name: 'Uploader', owner_mid: 42, requester_name: selectedRequesterName()};
      openRatingPrompt(state.data.current_item, {manual: true});
      const root = document.querySelector('.rating-modal:not(.closing)');
      root.querySelector('[data-rating-score="3"]').click(); root.querySelector('[data-rating-tab="current"]').click();
      return root.querySelectorAll('.rating-stars .active').length;
    }), 3, remote ? 'Remote' : 'Host');
  }
});

test('adding an uploader from a rating says when it is only queued', {skip, timeout: 90000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const seen = await page.evaluate(async () => {
      state.eventSource?.close(); fetchState = async () => {}; if (typeof pollHostState === 'function') pollHostState = async () => {};
      state.data.current_item = {id: 'now', item_id: 'now', bvid: 'BV17x411w7KC', title: 'Now', owner_name: 'Uploader', owner_mid: 42, requester_name: selectedRequesterName()};
      openRatingPrompt(state.data.current_item, {manual: true});
      const add = document.querySelector('.rating-modal:not(.closing) [data-rating-add-up]'), said = [];
      for (const reply of [{queued: true}, {queued: true, duplicate: true}, {added: true}]) {
        addGatchaUid = async () => reply; add.click(); await new Promise(done => setTimeout(done, 60)); said.push((elements.toastMessage || elements.appToast).textContent);
      }
      return {said, wanted: ['gatcha.sourceQueued', 'gatcha.sourceAlreadyQueued', 'rating.addedUp'].map(key => t(key))};
    });
    assert.deepEqual(seen.said, seen.wanted, remote ? 'Remote' : 'Host');
  }
});

test('a source that fails to load never lists the songs of the one before it', {skip, timeout: 90000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const seen = await page.evaluate(async () => {
      state.eventSource?.close(); fetchState = async () => {}; setAppMessage = () => {};
      const song = {bvid: 'BV1xx411c7mD', title: 'Only in A', url: 'https://www.bilibili.com/video/BV1xx411c7mD'}, pending = {};
      const reply = (key, extra) => id => id === 'c' ? new Promise(done => { pending[key] = () => done({[key]: 'c', items: [song], ...extra}); })
        : id === 'b' ? Promise.reject(Error('offline')) : Promise.resolve({[key]: id, items: id ? [song] : [], ...extra});
      fetchGatchaBrowse = reply('selected_uid', {owners: [{uid: 'a', name: 'A'}, {uid: 'b', name: 'B'}, {uid: 'c', name: 'C'}]});
      fetchGatchaFavlistBrowse = reply('selected_folder_id', {folders: [{id: 'a', title: 'A'}, {id: 'b', title: 'B'}, {id: 'c', title: 'C'}]});
      const result = [];
      for (const [load, arg, list, back, chosen, key] of [
        [loadFollowBrowse, 'uid', elements.sourcesFollowResults || elements.followSongResults, elements.sourcesFollowBack || elements.followBrowseBack, 'followBrowseSelectedUid', 'selected_uid'],
        [loadFavlistBrowse, 'folderId', elements.favlistSongResults, elements.favlistBrowseBack, 'favlistBrowseSelectedFolderId', 'selected_folder_id']]) {
        await load({[arg]: 'a'}); const first = list.textContent.includes('Only in A');
        await load({[arg]: 'b'}); const failed = [list.textContent.includes('Only in A'), list.textContent.includes(t('search.loadFailed'))];
        // Leaving before the reply arrives stays on the list of sources.
        const slow = load({[arg]: 'c'}); back.click(); pending[key](); await slow;
        result.push([first, ...failed, state[chosen]]);
      }
      return result;
    });
    assert.deepEqual(seen, [[true, false, true, ''], [true, false, true, '']], remote ? 'Remote' : 'Host');
  }
});

test('a question asked while an export is still running keeps its own buttons', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; let done;
    const wait = () => new Promise(next => setTimeout(next, 250)), ok = elements.confirmOk;
    const look = () => [state.confirmIntent?.type, ok.disabled, ok.hasAttribute('aria-busy'), ok.textContent];
    downloadHistoryExport = () => new Promise(next => { done = () => next(true); });
    state.data.history = [{key: 'a', display_title: 'Song', requested_at: 1, request_count: 1}];
    openConfirm({type: 'export-history', sourceSelect: true, pageSizeSelect: true, secondaryLabel: 'CSV', source: 'history'});
    ok.click(); const exporting = look().slice(0, 3);
    closeConfirm(); openConfirm({type: 'remove-item', itemId: 'a', message: 'Sure?', x: 200, y: 200});
    const asked = look(); done(); await wait();
    return {exporting, asked, after: look()};
  });
  assert.deepEqual(seen.exporting, ['export-history', true, true]);
  assert.deepEqual(seen.asked.slice(0, 3), ['remove-item', false, false], 'the new question can be answered at once');
  assert.deepEqual(seen.after, seen.asked, 'the finished export neither closes nor relabels it');
});

test('a late answer leaves the question asked since alone', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {}; render = () => {}; teardownMountedPlayer = () => {};
    const wait = () => new Promise(next => setTimeout(next, 50)), ok = elements.confirmOk, replies = [], results = {};
    apiPostStateSnapshot = (path, body, options) => new Promise(next => replies.push(() => { options?.onAccepted?.({}); next({}); }));
    submitAddRequest = () => new Promise(next => replies.push(() => next(true)));
    downloadHistoryExport = () => new Promise(next => replies.push(() => next(true)));
    reorderPlaylist = () => new Promise(next => replies.push(() => next(true)));
    let focused = 0; focusPlaylistItemMenuTrigger = () => { focused += 1; };
    for (const intent of [{type: 'clear-playlist'}, {type: 'clear-history'}, {type: 'remove-item', itemId: 'a'}, {type: 'remove-history', key: 'a'}, {type: 'reorder-item', itemId: 'a', targetIndex: 1, focusItemId: 'a'}, {type: 'reset-player'}, {type: 'reset-data'}, {type: 'clear-cache'}]) {
      openConfirm({message: 'First?', x: 200, y: 200, ...intent}); ok.click(); await wait();
      closeConfirm(); openConfirm({type: 'open-release', message: 'Second?', x: 300, y: 300});
      replies.shift()(); await wait();
      results[intent.type] = state.confirmIntent?.message || null; closeConfirm();
    }
    // An export that ends does not free the button of a request still on its way.
    state.data.history = [{key: 'a', display_title: 'Song', requested_at: 1, request_count: 1}];
    openConfirm({type: 'export-history', sourceSelect: true, pageSizeSelect: true, secondaryLabel: 'CSV', source: 'history'});
    elements.confirmSecondary.click(); await wait(); closeConfirm();
    openConfirm({type: 'duplicate-add', url: 'https://www.bilibili.com/video/BV1xx411c7mD', requesterName: 'Alice', message: 'Again?', x: 200, y: 200});
    ok.click(); await wait(); replies.shift()(); await wait();
    const held = [state.confirmIntent?.message, ok.disabled, ok.getAttribute('aria-busy')];
    ok.disabled = false; ok.click(); await wait();
    return {results, focused, held, sent: replies.length};
  });
  assert.deepEqual(new Set(Object.values(seen.results)), new Set(['Second?']), JSON.stringify(seen.results));
  assert.equal(seen.focused, 0);
  assert.deepEqual(seen.held, ['Again?', true, 'true']);
  assert.equal(seen.sent, 1, 'one press sends one request');
});

// Request and Queue next are two buttons: both can wait at once, and both are told
// that the song is there already. The second question is worded like the first one.
for (const engine of [chromium, webkit]) for (const platform of ['desktop', 'android']) {
  test(`${engine.name()} ${platform} an equal question that replaces a confirmed one can be answered`, {skip, timeout: 60000}, async t => {
    const {page} = await open(t, engine, platform);
    for (const language of ['zh', 'en', 'ja']) {
      const seen = await page.evaluate(async language => {
        state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {}; render = () => {};
        setLanguage(language);
        const wait = () => new Promise(next => setTimeout(next, 50)), ok = elements.confirmOk, sent = [];
        submitAddRequest = (url, position, options) => new Promise((accept, refuse) => sent.push({position, repeat: Boolean(options.allowRepeat), accept, refuse}));
        validatedRequesterNameForAdd = () => 'Alice';
        const duplicate = () => Object.assign(new Error('duplicate'), {code: 'duplicate_session_request', payload: {active_item: {display_title: 'Song', requester_name: 'Alice'}}});
        const look = () => ({label: ok.textContent, disabled: ok.disabled, busy: ok.getAttribute('aria-busy'), position: state.confirmIntent?.position ?? null});
        elements.urlInput.value = 'https://www.bilibili.com/video/BV1xx411c7mD';
        handleAdd('tail'); handleAdd('next');
        sent[0].refuse(duplicate()); await wait(); const first = look();
        ok.click(); await wait(); const waiting = look();
        sent[1].refuse(duplicate()); await wait(); const second = look();
        sent[2].accept(true); await wait(); const answered = look();
        ok.click(); await wait();
        const requests = sent.map(({position, repeat}) => [position, repeat]);
        sent[3]?.accept(true); await wait();
        const closed = !state.confirmIntent; closeConfirm();
        return {action: t('request.duplicateAction'), first, waiting, second, answered, requests, closed};
      }, language);
      const ready = position => ({label: seen.action, disabled: false, busy: null, position});
      assert.deepEqual(seen.first, ready('tail'), language);
      assert.deepEqual([seen.waiting.disabled, seen.waiting.busy], [true, 'true'], language);
      assert.notEqual(seen.waiting.label, seen.action);
      assert.deepEqual(seen.second, ready('next'), `${language}: the new question starts with its own button`);
      assert.deepEqual(seen.answered, ready('next'), `${language}: the earlier reply leaves it alone`);
      assert.deepEqual(seen.requests, [['tail', false], ['next', false], ['tail', true], ['next', true]]);
      assert.equal(seen.closed, true);
    }
  });
}

test('a request that finishes late leaves a newly drawn song alone', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {}; render = () => {};
    const url = 'https://www.bilibili.com/video/BV1xx411c7mD', results = [];
    for (const redraw of [false, true]) {
      let reply; submitAddRequest = () => new Promise(resolve => { reply = resolve; });
      state.gatchaCandidate = {url, title: 'Old draw'}; state.gatchaView = 'candidate';
      openConfirm({type: 'duplicate-add', url, position: 'tail', requesterName: 'Alice', source: 'gatcha', message: 'Again?', x: 10, y: 10});
      elements.confirmOk.click(); await Promise.resolve();
      if (redraw) { state.gatchaDrawSequence += 1; state.gatchaCandidate = {url: `${url}2`, title: 'New draw'}; }
      reply(true); await new Promise(resolve => setTimeout(resolve, 50));
      results.push(state.gatchaCandidate?.title || null);
    }
    return results;
  });
  assert.deepEqual(seen, [null, 'New draw']);
});

test('a part choice belongs to the song it was drawn for', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {}; render = () => {};
    const url = 'https://www.bilibili.com/video/BV1xx411c7mD', wait = () => new Promise(next => setTimeout(next, 50));
    const binding = {pages: [{page: 1, part: 'A', duration: 60}, {page: 2, part: 'B', duration: 60}], preferred_page: 1};
    let fail, accept;
    submitAddRequest = () => new Promise((resolve, reject) => { accept = resolve; fail = code => reject(Object.assign(new Error(code), {code, payload: {binding}})); });
    const ask = async title => {
      openBindingModal({url, position: 'tail', requesterName: 'Alice', source: 'gatcha', title}, binding);
      elements.bindingAudioOptions.querySelector('input').checked = true;
      const pending = confirmBindingModal(); await wait(); return pending;
    };
    const redraw = () => { closeBindingModal(); state.gatchaDrawSequence += 1; state.gatchaCandidate = {url: `${url}2`, title: 'New draw'}; };
    // The question a late answer raises still belongs to the first song.
    state.gatchaCandidate = {url, title: 'Old draw'}; void ask('Old'); redraw(); fail('duplicate_session_request'); await wait();
    const question = state.confirmIntent?.url === url; elements.confirmOk.click(); await wait(); accept(true); await wait();
    const kept = state.gatchaCandidate?.title || null;
    // Another song's parts, opened meanwhile, are not replaced.
    void ask('Old'); redraw(); openBindingModal({url: `${url}2`, source: 'gatcha', title: 'New'}, binding);
    fail('duplicate_session_request'); await wait();
    const open = state.bindingIntent?.title || null, asked = state.confirmIntent?.type || null;
    // Neither is a question about something else.
    closeBindingModal(); void ask('Old'); closeBindingModal(); openConfirm({type: 'clear-queue', message: 'Clear?', x: 10, y: 10});
    fail('duplicate_session_request'); await wait(); const replaced = [state.confirmIntent?.type];
    void ask('Old'); closeBindingModal(); fail('manual_binding_required'); await wait(); replaced.push(state.bindingIntent);
    return {question, kept, open, asked, replaced};
  });
  assert.deepEqual(seen, {question: true, kept: 'New draw', open: 'New', asked: null, replaced: ['clear-queue', null]});
});

test('the Host history keeps an open menu and its keyboard when another song ends', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  await page.locator('#work-rail-history').click();
  await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    window.show = songs => { state.data = {...state.data, history: songs.map(([n, count]) => ({key: `k${n}`, display_title: `Song ${n}`, original_url: `https://www.bilibili.com/video/BV1xx411c7m${n}`, requested_at: 1700000000, request_count: count}))}; renderHistory(state.data.history); };
    show([[1, 1], [2, 1], [3, 1]]);
  });
  await page.locator('#history-list [data-action="toggle-menu"]').nth(1).focus();
  await page.keyboard.press('Enter'); await page.keyboard.press('ArrowRight');
  const look = () => page.evaluate(() => { const node = document.activeElement, row = node.closest('.history-item');
    const menu = row?.querySelector('.menu-content'), at = menu?.getBoundingClientRect(), box = row?.getBoundingClientRect();
    return {focus: [row?.querySelector('.history-title').textContent, node.dataset.action], open: Boolean(menu && !menu.classList.contains('hidden')),
      expanded: row?.querySelector('.menu-toggle').getAttribute('aria-expanded'), inside: Boolean(at && at.top >= box.top - 1 && at.bottom <= box.bottom + 1),
      rows: [...document.querySelectorAll('#history-list .history-item')].map(item => `${item.querySelector('.history-title').textContent} ${item.querySelector('.history-count').textContent.match(/\d+/)}`)}; });
  await page.waitForTimeout(250);
  await page.evaluate(() => Promise.allSettled(document.getAnimations().filter(a => a.effect?.getTiming().iterations !== Infinity).map(a => a.finished)));
  const before = await look();
  assert.deepEqual(before.focus, ['Song 2', 'history-next']);
  // A new song ends, then song 3 is played again and moves up.
  await page.evaluate(() => show([[4, 1], [1, 1], [2, 1], [3, 1]])); await page.waitForTimeout(60);
  assert.deepEqual(await look(), {...before, rows: ['Song 4 1', 'Song 1 1', 'Song 2 1', 'Song 3 1']});
  await page.evaluate(() => show([[3, 2], [4, 1], [1, 1], [2, 1]])); await page.waitForTimeout(60);
  assert.deepEqual(await look(), {...before, rows: ['Song 3 2', 'Song 4 1', 'Song 1 1', 'Song 2 1']});
  // The row whose menu is open moves up, keeps the keyboard, and leaves with its menu.
  await page.evaluate(() => show([[2, 2], [3, 2], [4, 1], [1, 1]])); await page.waitForTimeout(60);
  assert.deepEqual(await look(), {...before, rows: ['Song 2 2', 'Song 3 2', 'Song 4 1', 'Song 1 1']});
  await page.evaluate(() => show([[3, 2]]));
  assert.deepEqual(await page.evaluate(() => [state.openRowMenuTrigger, document.querySelectorAll('#history-list .history-item').length]), [null, 1]);
});

test('a late history request closes only the menu it came from', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  await page.locator('#work-rail-history').click();
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    state.data = {...state.data, history: [1, 2].map(n => ({key: `k${n}`, display_title: `Song ${n}`, original_url: `https://www.bilibili.com/video/BV1xx411c7m${n}`, requested_at: 1, request_count: 1}))};
    renderHistory(state.data.history);
    let reply; handleAddByUrl = () => new Promise(resolve => { reply = resolve; });
    const settle = () => new Promise(resolve => setTimeout(resolve, 200));
    const rows = [...document.querySelectorAll('#history-list .history-item')], toggle = n => rows[n].querySelector('.menu-toggle');
    toggle(0).click(); const add = rows[0].querySelector('[data-action="history-tail"]'), label = add.textContent; add.click();
    setLanguage('en');
    toggle(1).click(); await settle();
    const focus = document.activeElement; reply(true); await settle();
    const late = {open: state.openRowMenuTrigger === toggle(1), focus: document.activeElement === focus, label: [label !== add.textContent, add.textContent === t('request.submit'), add.disabled]};
    // The menu a request came from still closes, and gives the keyboard back.
    rows[1].querySelector('[data-action="history-tail"]').click(); reply(true); await settle();
    const own = [state.openRowMenuTrigger, document.activeElement === toggle(1)];
    // The same row's menu, opened again, is a new one.
    toggle(1).click(); rows[1].querySelector('[data-action="history-tail"]').click(); closeOpenMenus(); toggle(1).click();
    reply(true); await settle();
    return {late, own, again: state.openRowMenuTrigger === toggle(1)};
  });
  assert.deepEqual(seen, {late: {open: true, focus: true, label: [true, true, false]}, own: [null, true], again: true});
});

test('play statistics that could not be read keep their retry through a language change', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  await page.route('**/api/stats/summary*', route => route.abort());
  await page.locator('#work-rail-history').click();
  await page.locator('#history-stats-button').click();
  await page.locator('#play-stats [data-act="retry"]').waitFor();
  const text = await page.evaluate(async () => { setLanguage('en'); await new Promise(resolve => setTimeout(resolve, 200)); return document.querySelector('#play-stats .stats-body').textContent; });
  assert.equal(text, 'Request failedRetry');
  await page.unroute('**/api/stats/summary*');
  await page.locator('#play-stats [data-act="retry"]').click();
  await page.locator('#play-stats .sc').first().waitFor();
});

test('a downloader chosen while another setting saves is still applied', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const sent = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const calls = [], held = [];
    apiPost = async () => ({ready: true});
    apiPostStateSnapshot = (url, payload) => { calls.push(payload); return new Promise(resolve => held.push(resolve)); };
    state.data = {...state.data, cache_policy: {...state.data.cache_policy, download_source: 'native'}};
    const chosen = setDownloadSourcePreference('downkyi', 'DownKyi');
    void setCachePolicyPreference({hires: true}, 'saved');
    await new Promise(resolve => setTimeout(resolve, 50)); held.shift()();
    await new Promise(resolve => setTimeout(resolve, 50)); held.shift()?.();
    await chosen;
    return calls;
  });
  assert.deepEqual(sent, [{hires: true}, {download_source: 'downkyi'}]);
});

test('switching automatic checks off keeps the outcome of a check already asked for', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const shown = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const messages = []; setAppMessage = text => messages.push(text);
    apiPost = async () => ({});
    const status = (value, at) => { state.data = {...state.data, app_update: {...state.data.app_update, include_preview: state.updatePreviewEnabled, state: value, updated_at: at}}; renderUpdatePreviewControl(); };
    state.updateAutomaticEnabled = true; status('idle', 1);
    await requestAppUpdateCheck({automatic: false}); status('checking', 2);
    const box = elements.updateAutomaticCheckbox; box.checked = false; box.dispatchEvent(new Event('change', {bubbles: true}));
    await new Promise(resolve => setTimeout(resolve, 100));
    status('up_to_date', 3);
    // A new version found while the switch was being saved stays on offer.
    let saved; window.BilikaraHostUpdates = {environment: () => ({}), preferences: {save: () => new Promise(resolve => { saved = resolve; })}}; isEligibleCurrentChannelUpdate = update => update?.state === 'available';
    await requestAppUpdateCheck({automatic: false}); status('checking', 4);
    box.dispatchEvent(new Event('change', {bubbles: true})); await new Promise(resolve => setTimeout(resolve, 20));
    status('available', 5); saved(); await new Promise(resolve => setTimeout(resolve, 50));
    return [state.updateAutomaticEnabled, messages, t('service.upToDate'), shouldPresentCurrentChannelUpdate()];
  });
  assert.deepEqual(shown, [false, [shown[2]], shown[2], true]);
});

test('a phone reviews only the cards of the page on screen', {skip, timeout: 90000}, async t => {
  for (const platform of ['android', 'desktop']) {
    const {page} = await open(t, chromium, platform);
    await page.locator(platform === 'android' ? '[data-android-page="request"]' : '#work-rail-request').click();
    const seen = await page.evaluate(async () => {
      state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
      const items = Array.from({length: 20}, (_, i) => ({bvid: `BV1review${String(i).padStart(3, '0')}`, title: `待审核 ${i + 1}`, url: `https://www.bilibili.com/video/BV1review${i}`}));
      const sent = []; let asked = null;
      apiPost = async (url, body) => { sent.push(body.bvids ?? body.bvid); return {approved_bvids: body.bvids ?? [], updated: body.bvids?.length ?? 0, found: true}; };
      openDeveloperTagResetModal = snapshot => { asked = snapshot; };
      Object.assign(state, {developerMode: true, bilikaraSecret: 'x', pendingReviewLoaded: true, pendingReviewAttempted: true,
        pendingReviewItems: items, pendingReviewPages: [{items}], pendingReviewPage: 0, pendingReviewTotal: 20});
      activateRequestSubview('discover'); document.querySelector('[data-catalog-tool="review"]').click();
      const cards = () => [...document.querySelectorAll('[data-pending-review-results] .search-result-item')].map(card => card.dataset.bvid);
      for (let i = 0; i < 40 && !cards().length; i++) await new Promise(resolve => setTimeout(resolve, 50));
      const first = cards();
      document.querySelector('[data-pending-review-reject]').click();
      const rejects = asked.items.map(item => item.bvid);
      document.querySelector('[data-pending-review-approve]').click();
      for (let i = 0; i < 40 && state.pendingReviewApproving; i++) await new Promise(resolve => setTimeout(resolve, 50));
      return {shown: first.length, rejects: rejects.join() === first.join(), approves: sent[0].join() === first.join(), left: state.pendingReviewItems.length};
    });
    assert.ok(platform === 'android' ? seen.shown > 0 && seen.shown < 20 : seen.shown === 20, `${platform}: ${seen.shown} cards`);
    assert.deepEqual(seen, {shown: seen.shown, rejects: true, approves: true, left: 20 - seen.shown}, platform);
  }
});

for (const [engine, platform] of [[chromium, 'android'], [webkit, 'ios']]) test(`${engine.name()}: a swipe that springs back or turns the page reviews only the page it leaves on screen`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, platform);
  await page.setViewportSize({width: 360, height: 760});
  await page.locator('[data-android-page="request"]').click();
  // Divided beforehand: a phone this size shows six cards to a page.
  const batch = Array.from({length: 20}, (_, index) => `BV1batch${String(index).padStart(3, '0')}`);
  const first = batch.slice(0, 6), second = batch.slice(6, 12);
  await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    window.sent = []; window.asked = [];
    apiPost = async (url, body) => { sent.push(body.bvids); return {approved_bvids: body.bvids, updated: body.bvids.length}; };
    openDeveloperTagResetModal = snapshot => { asked.push(snapshot.items.map(item => item.bvid)); };
    // Long enough to press the buttons before the page comes to rest.
    const animate = Element.prototype.animate;
    Element.prototype.animate = function (frames, options) { return animate.call(this, frames, {...options, duration: 1500}); };
  });
  const seed = () => page.evaluate(batch => {
    const items = batch.map((bvid, index) => ({bvid, title: `待审核 ${index + 1}`, url: `https://www.bilibili.com/video/${bvid}`}));
    Object.assign(state, {developerMode: true, bilikaraSecret: 'x', pendingReviewLoaded: true, pendingReviewAttempted: true, pendingReviewMessage: '',
      pendingReviewSeq: state.pendingReviewSeq + 1, pendingReviewItems: items, pendingReviewPages: [{items}], pendingReviewPage: 0, pendingReviewTotal: 20});
    if (state.catalogAdvancedTool !== 'review') { activateRequestSubview('discover'); document.querySelector('[data-catalog-tool="review"]').click(); }
    else renderPendingReviewView();
  }, batch);
  const press = () => page.evaluate(() => {
    const buttons = ['reject', 'approve'].map(name => document.querySelector(`[data-pending-review-${name}]`)), disabled = buttons.map(button => button.disabled);
    for (const button of buttons) button.click();
    return {disabled, asked: asked.splice(0), sent: sent.splice(0)};
  });
  const rests = number => page.waitForFunction(number => document.querySelector('.catalog-tool-frame:has([data-pending-review-results]) .result-pager')?.dataset.page === number
    && !document.querySelector('[data-pending-review-approve]').disabled && !state.pendingReviewApproving, number);
  const touch = engine === chromium && await page.context().newCDPSession(page);
  const finger = (type, x, y) => touch.send('Input.dispatchTouchEvent', {type, touchPoints: type === 'touchEnd' ? [] : [{x, y}]});
  const idle = {disabled: [true, true], asked: [], sent: []};
  for (const [distance, number, shown] of [[-22, '1', first], [-200, '2', second]]) {
    await seed(); await rests('1');
    const box = await page.locator('[data-pending-review-results]').first().boundingBox(), x = 300, y = box.y + 60;
    if (touch) { await finger('touchStart', x, y); for (let step = 1; step <= 4; step += 1) await finger('touchMove', x + distance * step / 4, y); }
    else { await page.mouse.move(x, y); await page.mouse.down(); await page.mouse.move(x + distance, y, {steps: 4}); }
    assert.deepEqual(await press(), idle, `${distance}: held`);
    if (touch) await finger('touchEnd'); else await page.mouse.up();
    assert.equal(await page.locator('.result-page-preview').count(), 1, `${distance}: the neighbour is still on screen`);
    assert.deepEqual(await press(), idle, `${distance}: settling`);
    await rests(number);
    assert.deepEqual(await press(), {disabled: [false, false], asked: [shown], sent: [shown]}, `${distance}: at rest`);
    await rests(number);
  }
});
