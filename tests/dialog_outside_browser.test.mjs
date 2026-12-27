// Every dialog and menu closes when the user presses beside it (AGENTS.md
// §5.5). Each one is opened as the pages do, or shown directly when its real
// opening needs a device, and a new one has to be added here.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';
import {historySettled} from './remote_history_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';
const parts = '{preferred_page: 1, pages: [{page: 1, part: "A", duration: 30}, {page: 2, part: "B", duration: 40}]}';
const song = '{id: "s", play_id: "s", bvid: "BV1xx411c7mD", title: "Song", display_title: "Song", requester_name: "Singer", owner_name: "UP", cache_status: "ready", cache_message: ""}';
const press = selector => `document.querySelector('${selector}').click()`;
const modal = id => `document.getElementById('${id}').showModal()`;
const reveal = id => `document.getElementById('${id}').classList.remove('hidden')`;

// [what opens it, what is visible while it is open]
const HOST = {
  'phone access': [press('#remote-mini-trigger'), '#remote-mini-popover .remote-mini-popover-card'],
  'cast menu': [press('#presentation-settings-toggle'), '#presentation-settings-panel'],
  'cast-modal': [`BilikaraCast.show('devices')`, '#cast-modal .selection-modal-card'],
  'announcements-modal': [press('#announcements-button'), '#announcements-modal .selection-modal-card'],
  'binding-modal': [`openBindingModal({}, ${parts})`, '#binding-modal .selection-modal-card'],
  'gatcha-favlist-modal': [`openGatchaFavlistModal('1', {folders: [{media_id: 1, title: 'Folder', media_count: 1}]})`, '#gatcha-favlist-modal .selection-modal-card'],
  'gatcha-pool-config-modal': [press('#gatcha-pool-config-toggle'), '#gatcha-pool-config-modal .selection-modal-card'],
  'request-workspace-modal': [reveal('request-workspace-modal'), null],
  'bilikara-secret-modal': [reveal('bilikara-secret-modal'), '#bilikara-secret-modal .selection-modal-card'],
  'developer-tag-reset-modal': [reveal('developer-tag-reset-modal'), '#developer-tag-reset-modal .selection-modal-card'],
  'user-sync-dialog': [modal('user-sync-dialog'), '#user-sync-dialog'],
  'remote-names-prompt': [modal('remote-names-prompt'), '#remote-names-prompt'],
  'licenses-dialog': [press('#licenses-button'), '#licenses-dialog'],
  // The bridge-owned script of the App binds this one; see android_remote_mode and ios_remote_mode.
  'android-remote-dialog': [modal('android-remote-dialog'), null],
  'cast-recovery-dialog': [`state.data.media_output = {...state.data.media_output, recovery: {id: 1, phase: 'recovering', remaining_ms: 9000}}; fetchState = async () => {}; state.eventSource?.close(); BilikaraCastRecovery.open(state.data.media_output.recovery)`, '#cast-recovery-dialog'],
  'cast-self-test': [modal('cast-self-test'), '#cast-self-test'],
  rating: [`openRatingPrompt(${song}, {manual: true})`, '.rating-modal > :not(.rating-modal-backdrop)'],
};
const REMOTE = {
  'top menu': [press('#remote-menu-toggle'), '#remote-menu-panel'],
  // The page's own opening draws the range check at once. A bare showModal() leaves it to the next
  // snapshot, which makes the dialog higher after the place beside it was measured.
  'history-export-dialog': ['openHistoryExportDialog()', '#history-export-dialog'],
  'binding-sheet': [`openBindingSheet({}, ${parts})`, '#binding-sheet .binding-sheet-panel'],
  'gatcha-favlist-sheet': [`openGatchaFavlistSheet('1', {folders: [{media_id: 1, title: 'Folder', media_count: 1}]})`, '#gatcha-favlist-sheet .binding-sheet-panel'],
  'gatcha-pool-config-sheet': [press('#gatcha-pool-config-toggle'), '#gatcha-pool-config-sheet .binding-sheet-panel'],
  'reorder-confirm-sheet': [reveal('reorder-confirm-sheet'), null],
  'playback sheet': [press('#playback-dock-summary, .playback-dock-summary, #playback-dock'), '#playback-sheet-panel'],
  'remote-rescan-dialog': [modal('remote-rescan-dialog'), '#remote-rescan-dialog'],
  'duplicate-request-dialog': [modal('duplicate-request-dialog'), '#duplicate-request-dialog'],
  'cast-recovery-dialog': [`state.data.media_output = {...state.data.media_output, recovery: {id: 1, phase: 'recovering', remaining_ms: 9000}}; fetchState = async () => {}; state.eventSource?.close(); BilikaraCastRecovery.open(state.data.media_output.recovery)`, '#cast-recovery-dialog'],
  // Opened with the focus on Close, as the page does; on the help button it would show its bubble.
  'ktv-remote-modal': [`${modal('ktv-remote-modal')}; document.getElementById('ktv-remote-close').focus()`, '#ktv-remote-modal'],
  rating: [`openRatingPrompt(${song}, {manual: true})`, '.rating-modal > :not(.rating-modal-backdrop)'],
};

async function check(t, host, browser, url, platform, viewport, list) {
  const context = await browser.newContext({viewport, hasTouch: platform !== 'desktop', isMobile: platform !== 'desktop', reducedMotion: 'reduce'});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  if (platform !== 'remote') await context.route(target => target.pathname === '/', async route => {
    const response = await route.fetch();
    await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, `data-host-platform="${platform}"`)});
  });
  const page = await context.newPage(), open = [];
  const load = async () => {
    if (platform === 'remote' && page.url() !== 'about:blank') await historySettled(page);
    await page.goto(host.base + url);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    const name = page.locator('#remote-identity-input');
    if (platform === 'remote' && await name.isVisible()) {
      await name.fill('Phone'); await page.keyboard.press('Enter');
      await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    }
  };
  await load();
  const known = await page.evaluate(() => [...document.querySelectorAll('dialog[id], .selection-modal[id], .binding-sheet[id]')].map(node => node.id));
  assert.deepEqual(known.filter(id => !(id in list)), [], `${platform}: add the new dialog to this test`);
  for (const [name, [opening, selector]] of Object.entries(list)) {
    if (!selector) continue;
    await load();
    await page.evaluate(code => (0, eval)(code), opening);
    const panel = page.locator(selector).filter({visible: true}).first();
    await panel.waitFor({state: 'visible', timeout: 5000}).catch(error => { throw new Error(`${platform} ${name} did not open`, {cause: error}); });
    await page.waitForFunction(() => document.getAnimations().every(animation => animation.playState !== 'running' || animation.effect.getTiming().iterations === Infinity));
    const box = await panel.boundingBox(), {width, height} = viewport;
    const beside = [[width / 2, box.y - 12], [width / 2, box.y + box.height + 12], [box.x - 8, height / 2], [box.x + box.width + 6, height / 2]]
      .find(([x, y]) => x > 1 && y > 1 && x < width - 1 && y < height - 1);
    assert.ok(beside, `${platform} ${name} leaves no room beside it`);
    await page.mouse.click(...beside);
    await panel.waitFor({state: 'hidden', timeout: 3000}).catch(() => open.push(name));
  }
  assert.deepEqual(open, [], `${platform}: stays open after a press beside it`);
  await context.close();
}

test('a press beside a dialog or menu closes it on every client', {skip, timeout: 120000}, async t => {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Dialogs '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static')], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await chromium.launch({headless: true});
  await Promise.all([
    check(t, host, browser, '/', 'desktop', {width: 1280, height: 800}, HOST),
    check(t, host, browser, '/', 'android', {width: 390, height: 844}, HOST),
    check(t, host, browser, '/remote', 'remote', {width: 390, height: 844}, REMOTE),
  ]);
});
