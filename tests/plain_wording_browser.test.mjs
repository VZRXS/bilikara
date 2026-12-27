// Plain wording: refusals, failures, login, updates and lists speak the language
// now shown and name the next step, on a real native Host.
import assert from 'node:assert/strict';
import test, {before} from 'node:test';
import {chromium} from 'playwright';
import {launch, open, prepareHost, skip} from './browser/native_page.mjs';

before(prepareHost, {timeout: 300000});

test('an action the Host refuses is explained in the interface language', {skip, timeout: 90000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const attempts = remote ? [['/api/remote-identity/register', null, 'error.userExists']]
      : [['/api/session-users/add', null, 'error.userExists'], ['/api/session-users/add', {name: ' '}, 'hostError.userNameEmpty'],
        ['/api/playlist/add', {url: '没有编号', requester_name: await page.evaluate(() => state.data.session_user_entries[0].name)}, 'error.videoLink']];
    for (const language of ['zh', 'en', 'ja']) for (const [path, body, key] of attempts) {
      const [shown, expected] = await page.evaluate(async ([language, path, body, key]) => {
        setLanguage(language);
        try { await apiPost(path, body || {name: state.data.session_user_entries[0].name}); return ['accepted']; } catch (error) { setAppMessage(error.message, true); }
        return [(elements.toastMessage || elements.appToast).textContent, t(key)];
      }, [language, path, body, key]);
      assert.equal(shown.replace(/。$/, ''), String(expected).replace(/。$/, ''), `${path} ${language} ${key}`);
    }
    // One refusal has its own sentence, whatever language the general one is in.
    if (!remote) for (const language of ['zh', 'en', 'ja']) {
      const [shown, expected] = await page.evaluate(async language => {
        setLanguage(language); await continuePreviousSession();
        return [(elements.toastMessage || elements.appToast).textContent, t('backup.previousSessionUnavailable')];
      }, language);
      assert.equal(shown, expected, language);
    }
  }
});

test('a song over an hour and a request from another year are written in full', {skip, timeout: 60000}, async t => {
  const {host, browser} = await launch(t, chromium);
  const context = await browser.newContext({viewport: {width: 1280, height: 720}});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  for (const route of ['/', '/remote']) {
    const page = await context.newPage();
    await page.goto(host.base + route);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data && t('error.requestTimeout') !== 'error.requestTimeout');
    const written = await page.evaluate(() => {
      const year = new Date().getFullYear(), at = value => new Date(value, 0, 5, 21, 30).getTime() / 1000;
      return ['zh', 'en', 'ja'].map(language => {
        setLanguage(language);
        return {now: formatHistoryTime(at(year)), then: formatHistoryTime(at(year - 1)), year,
          long: typeof formatDurationSeconds === 'function' ? [0, 59, 261, 3599, 3600, 3725].map(formatDurationSeconds) : null};
      });
    });
    for (const {now, then, year, long} of written) {
      assert.ok(!now.includes(String(year)) && then.includes(String(year - 1)) && then.includes('30'), `${route}: ${now} / ${then}`);
      if (long) assert.deepEqual(long, ['—', '0:59', '4:21', '59:59', '1:00:00', '1:02:05']);
    }
  }
});

// An Android install that stops for a permission or a failed check goes back to
// "available"; what the user has to do next used to be on a passing toast only.
test('the update card keeps what is left to do and gives its text the whole width', {skip, timeout: 90000}, async t => {
  const {page} = await open(t, chromium, 'android');
  await page.setViewportSize({width: 360, height: 780});
  await page.locator('[data-android-page="my"]').click(); await page.locator('#android-open-settings').click();
  for (const [language, message, key] of [['zh', '请允许安装此来源的应用，再返回点击更新', 'service.updateAllowSource'], ['en', 'APK 下载、校验或安装未完成，可重试；已安装的测试版不能直接升级为正式版', 'service.updateApkFailed'],
    ['ja', '系统安装器已打开；取消后可重新点击更新', 'service.updateInstallerOpened'], ['en', '发现新版本', ''], ['en', '正在下载并校验 APK；完成后由系统确认安装', 'service.updateApkDownloading']]) {
    const running = key.endsWith('Downloading');
    const card = await page.evaluate(async ([language, message, key, running]) => {
      state.eventSource?.close(); fetchState = async () => {}; setLanguage(language);
      state.updateAutomaticEnabled = true; state.updatePreviewEnabled = false; state.updateCheckRequestInFlight = false;
      state.data.app_update = {state: running ? 'downloading' : 'available', total_bytes: 100, downloaded_bytes: 46, cancellable: running, message, update_action: 'normal_upgrade', eligible_update: true, latest_version: '0.9.1', auto_update_supported: true, include_preview: false};
      renderUpdatePreviewControl(); await new Promise(requestAnimationFrame); document.getAnimations().forEach(a => a.finish());
      const box = id => document.getElementById(id).getBoundingClientRect(), row = box('app-update-row'), status = box('app-update-status'), check = box('update-check-button'), cancel = box('update-cancel-button'), badge = box('update-version-badge');
      return {version: document.getElementById('update-version-badge').textContent.includes('0.9.1') && badge.width > 0, clear: !status.height || status.top - badge.bottom >= 4, solid: Number(getComputedStyle(document.getElementById('update-check-button')).opacity),
        text: document.getElementById('app-update-status').textContent, wanted: key ? t(key) : '', full: !status.width || Math.abs(status.width - row.width) < 1,
        below: !status.height || status.top >= document.querySelector('.cache-app-update-heading').getBoundingClientRect().bottom, together: !cancel.width || Math.abs(cancel.top - check.top) < 1, inside: check.left >= row.left && (cancel.right || check.right) <= row.right + 1};
    }, [language, message, key, running]);
    assert.deepEqual(card, {version: true, clear: true, solid: 1, text: card.wanted, wanted: card.wanted, full: true, below: true, together: true, inside: true}, `${language} ${message}`);
  }
});

test('phone notices, small actions and dialog titles break Japanese between words, and the scan title stays on one line', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android');
  await page.setViewportSize({width: 360, height: 740});
  for (const language of ['ja', 'en', 'zh']) {
    const view = await page.evaluate(language => {
      setLanguage(language);
      const modal = document.getElementById('cast-modal'), show = [];
      for (let node = document.getElementById('cast-dialog-title'); node && node !== document.body; node = node.parentElement) if (node.classList.contains('hidden')) { node.classList.remove('hidden'); show.push(node); }
      modal.getAnimations({subtree: true}).forEach(motion => motion.cancel());
      const title = document.getElementById('cast-dialog-title'), text = document.createRange(), width = node => node.getBoundingClientRect().width;
      const lines = Math.round(title.getBoundingClientRect().height / parseFloat(getComputedStyle(title).lineHeight));
      title.style.whiteSpace = 'nowrap'; text.selectNodeContents(title); const natural = width(text); title.style.whiteSpace = '';
      const head = modal.querySelector('.selection-modal-head'), help = document.getElementById('cast-dialog-help');
      const spare = width(head) - natural - width(help) - width(document.getElementById('cast-discover')) - width(document.getElementById('cast-close'));
      const phrase = node => getComputedStyle(node).wordBreak;
      const result = {lines, spare, target: width(help), breaks: [title, modal.querySelector('summary'), document.getElementById('cast-error'), document.getElementById('host-network-refresh'),
        document.getElementById('remote-popover-url-hint')].map(phrase), song: phrase(document.getElementById('current-title'))};
      show.forEach(node => node.classList.add('hidden'));
      return result;
    }, language);
    assert.equal(view.target, 44, 'the help mark keeps its full target');
    assert.ok(view.lines === 1 || view.spare < 8, `${language}: the title only wraps when it cannot fit: ${JSON.stringify(view)}`);
    assert.deepEqual(view.breaks, Array(5).fill(language === 'ja' ? 'auto-phrase' : 'normal'), language);
    assert.equal(view.song, 'normal', 'song titles keep the ordinary breaks');
    // The draw's description at every width a panel gives it.
    const draw = await page.evaluate(() => {
      const node = document.querySelector('.gatcha-desc').cloneNode(true), range = document.createRange();
      node.style.cssText = 'position:fixed;left:0;top:0;text-align:center'; document.body.append(node); range.selectNodeContents(node);
      const worst = Math.min(...Array.from({length: 13}, (_, i) => {
        node.style.width = `${240 + i * 10}px`;
        const rows = [...range.getClientRects()].map(rect => rect.width);
        return rows.at(-1) / Math.max(...rows);
      }));
      node.remove(); return worst;
    });
    assert.ok(draw > 0.4, `${language}: draw description ${draw.toFixed(2)}`);
  }
});

test('both Japanese pool titles leave their tools on the same line', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  await page.setViewportSize({width: 1280, height: 820});
  const heads = await page.evaluate(async () => {
    await setLanguage('ja'); await document.fonts.ready;
    const card = document.querySelector('.gatcha-pool-config-card');
    for (let node = card; node && node !== document.body; node = node.parentElement) { node.hidden = false; node.classList.remove('hidden'); }
    const dialog = card.closest('dialog'); if (dialog && !dialog.open) dialog.showModal();
    for (const [name, value] of [['uid', '選択 10 / 12'], ['favlist', '選択 10 / 11']]) {
      const node = document.querySelector(`[data-pool-count="${name}"]`); node.hidden = false; node.textContent = value;
    }
    await new Promise(requestAnimationFrame);
    return [...card.querySelectorAll('.pool-config-list-head')].map(head => {
      const title = head.querySelector('h3').getBoundingClientRect(), tools = head.querySelector('.pool-config-bulk-actions').getBoundingClientRect();
      return {title: title.top + title.height / 2, tools: tools.top + tools.height / 2};
    });
  });
  assert.equal(heads.length, 2);
  for (const head of heads) assert.ok(Math.abs(head.title - head.tools) <= 2, JSON.stringify(heads));
});

test('a request button speaks the language chosen while it was working', {skip, timeout: 90000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, chromium, 'desktop', {remote});
    const seen = await page.evaluate(async remote => {
      state.eventSource?.close(); let accept;
      const reply = () => new Promise(done => { accept = () => done(remote ? {data: state.data} : true); });
      if (remote) submitAddRequestWithDuplicateConfirm = reply; else { submitAddRequest = reply; validatedRequesterNameForAdd = () => 'Singer'; }
      const button = (remote ? elements.requestForm : elements.addForm).querySelector('button[type="submit"]');
      setLanguage('zh'); elements.urlInput.value = 'BV1xx411c7mD';
      const sent = remote ? submitRequest('tail') : handleAdd('tail');
      setLanguage('en'); const working = button.textContent === t('search.adding');
      while (!accept) await new Promise(requestAnimationFrame);
      accept(); await sent; return [working, button.textContent === t('request.submit'), button.textContent];
    }, remote);
    assert.deepEqual(seen.slice(0, 2), [true, true], `${remote ? 'Remote' : 'Host'} ${seen[2]}`);
  }
});

test('a Remote names a finished action in the language chosen while it was working', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android', {history: true, remote: true});
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; render = () => {};
    const said = []; setFormMessage = text => { said.push(text); };
    let answer; const wait = async () => new Promise(resolve => { answer = resolve; });
    apiPost = wait; apiPostExactStateCommand = wait; applyStateSnapshot = () => true; canRemoteControlPlayer = () => true;
    setLanguage('zh');
    elements.queueList.querySelector('[data-action="move-next"]').click(); await Promise.resolve();
    setLanguage('en'); answer({}); await new Promise(resolve => setTimeout(resolve, 20));
    const sent = sendPlayerControl('seek-relative', 15);
    setLanguage('ja'); answer({commandApplied: true}); await sent;
    const text = (language, key) => { setLanguage(language); return t(key); };
    return {said, wanted: [text('en', 'remote.movedNext'), text('ja', 'remote.controlSentForward')]};
  });
  assert.deepEqual(seen.said, seen.wanted);
});
