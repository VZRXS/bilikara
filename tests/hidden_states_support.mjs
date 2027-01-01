// States in which the pages show controls that are away otherwise: a network
// check, a receiver, an error, the first start, an open dialog. The tests that
// read every button or text of a page read it once in each of these states.
// Add a new state here, set the way the page itself gets it.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const localReply = name => JSON.parse(readFileSync(new URL('./fixtures/local_videos/' + name + '.json', import.meta.url), 'utf8')).data;
const enableVideos = `state.data.capabilities = {...state.data.capabilities, local_videos:1, local_video_transfers:1};
  BilikaraLocalVideos.sync(state.data);`;

const press = selector => `document.querySelector('${selector}').click();`;
const modal = id => `document.getElementById('${id}').showModal();`;
// No snapshot paints over what a state shows.
const freeze = 'fetchState = async () => {}; state.eventSource?.close();';
const song = '{id: "s", play_id: "s", bvid: "BV1xx411c7mD", title: "Song", display_title: "Song", requester_name: "Singer", owner_name: "Uploader", cache_status: "ready", cache_message: ""}';
const parts = '{preferred_page: 1, pages: [{page: 1, part: "First", duration: 30}, {page: 2, part: "Second", duration: 40}]}';
const folders = "{folders: [{media_id: 1, title: 'Folder', media_count: 1}]}";
const recovery = `state.data.media_output = {...state.data.media_output, recovery: {id: 1, phase: 'recovering', remaining_ms: 9000}};
  BilikaraCastRecovery.open(state.data.media_output.recovery);`;

// Each state is a list of steps: what happens, and what is there afterwards.
function localVideos(remote) {
  const quick = remote ? 'activateRemoteRequestView("quick");' :
    `if (window.BilikaraHostLayout?.isPortrait()) { ${press('[data-android-page="request"]')} }
     else activateHostWorkspace("request"); activateRequestSubview("quick");`;
  const search = remote ? 'activateRemoteRequestView("search"); activateRemoteSearchMode("local");'
    : 'activateRequestSubview("search"); activateSearchMode("local");';
  return {
    'choose video': [[enableVideos + quick, '#local-video-choose']],
    'manage videos': [[enableVideos + quick + search, '.local-video-card'],
      [press('.local-video-card'), '.local-video-path:not([hidden]) .settings-tool-button:not([hidden])'],
      [press('.local-video-path .settings-tool-button'), '#local-video-dialog[open] [role="switch"]']],
  };
}
const HOST = {
  ...localVideos(false),
  'network check': [[`if (window.BilikaraHostLayout?.isPortrait()) ${press('[data-android-page="playback"]')}`, '#network-status:not([hidden]) #network-status-summary:not(:empty)']],
  'phone access': [['setRemoteQrPinned(true);', '#remote-mini-popover .is-management-layout #internet-remote-current-password']],
  casting: [[`state.data = {...state.data, cast: {...state.data.cast, phase: 'active', connected: true, busy: false},
      cast_connection: {...state.data.cast_connection, connected: true, room_name: 'Receiver', connection_type: 'dlna', busy: false},
      media_output: {...state.data.media_output, available: true, can_manage: true, authorized: true, busy: false, target: 'cast', requested_target: 'cast', status: 'streaming'}};
    BilikaraCast.sync(state.data.cast_connection); syncMediaOutputComponents(); ${press('#presentation-settings-toggle')}`, '#presentation-settings-panel:not(.hidden)']],
  'receiver options': [[`state.data = {...state.data, cast: {phase: 'idle', connected: false, renderers: [{device_key: 'one', label: 'Receiver', preferences_persisted: true}],
      devices: {one: {early_switch_enabled: true, early_switch_applicable: true, early_switch_reason: null, early_switch_last: {path: 'fallback_natural', reason: 'position_untrusted'}, early_switch_fallbacks: 2}}}};
    BilikaraCast.sync(state.data.cast_connection); BilikaraCast.show('devices'); document.querySelector('.cast-device-toggle').click();`, '#cast-modal .cast-early-note:not([hidden])']],
  'casting recovers': [[recovery, '#cast-recovery-dialog[open]']],
  'open-source licenses': [[press('#licenses-button'), '#licenses-dialog[open]']],
  displays: [[`state.presentationDisplayInfo = {displays: [{id: 'a', name: 'Screen', width: 1920, height: 1080, identityStable: true, identityQuality: 'stable', selectable: true}]};
    state.presentationSelectedDisplayId = 'a'; renderPresentationDisplayList();`, '.presentation-display-option .presentation-display-state:not(:empty)']],
  'restored session': [[`renderBackupBanner({available: true, playlist_count: 2}, null, false, 0, true);`, '#backup-banner:not(.hidden)']],
  'first start fails': [["document.getElementById('native-session-choice-error').textContent = t('error.requestFailed');", '#native-session-choice-error:not(:empty)']],
  'playback needs a press': [[`state.hostPlaybackSession = {phase: 'needs-user-gesture'};
    createSplitPlaybackStartOverlay(document.createElement('video'), document.createElement('audio'));`, '.split-playback-start-overlay:not(.hidden) .split-playback-start-button:not(:empty)']],
  fullscreen: [["document.querySelector('.player-panel').classList.add('is-tauri-fullscreen');", '.player-panel.is-tauri-fullscreen']],
  'account records': [
    [`state.data.user_sync = {enabled: true, generation: 1, status: 'ready', allow_remote_names: true, qr_prompt: false};
      BilikaraUserSync.sync(); ${press('#user-sync-manage')}`, '#user-sync-dialog[open] .user-sync-row button'],
    [press('.user-sync-row button'), '.user-sync-row input'],
  ],
  'login without a code': [
    [`state.data.bbdown = {...state.data.bbdown, logged_in: true, login: {state: 'logged_in', logged_in: true, message: ''}};
      document.querySelector(window.BilikaraHostLayout?.isPortrait() ? '[data-android-page="my"]' : '#cache-settings-toggle').click();`, 'body'],
    [`state.data.bbdown = {...state.data.bbdown, logged_in: false, login: {state: 'failed', logged_in: false, message: '登录已过期，请重新扫码'}};
      renderBBDownLogin(state.data.bbdown.login);`, '#bbdown-login-panel:not(.hidden) #bbdown-login-refresh.toolbar-button'],
  ],
  'switch to Remote': [["document.getElementById('android-remote-status').textContent = t('remoteMode.failed');" + modal('android-remote-dialog'), '#android-remote-dialog[open]']],
  parts: [[`openBindingModal({}, ${parts});`, '#binding-modal:not(.hidden) .selection-option-meta']],
  folders: [[`openGatchaFavlistModal('1', ${folders});`, '#gatcha-favlist-modal:not(.hidden) .selection-option-meta']],
  rating: [[`openRatingPrompt(${song}, {manual: true});`, '.rating-modal .rating-actions button']],
  blacklist: [["state.catalogAdvancedTool = 'blacklist'; renderBlacklistView();", '.blacklist-search-form input']],
  announcements: [[press('#announcements-button'), '.announcement-markdown p']],
};
const REMOTE = {
  ...localVideos(true),
  start: [['0;', 'body']],
  offline: [["setRemoteConnectionPhase('offline'); setRemoteMenuOpen(true);", '.remote-reconnect-button:not([hidden])']],
  'casting recovers': [[recovery, '#cast-recovery-dialog[open]']],
  assistance: [[modal('ktv-remote-modal'), '#ktv-remote-modal[open]']],
  'earlier names': [["syncPastNames({state_epoch: 'state', capabilities: {past_names: 1}});", '#remote-past-names']],
  parts: [[`openBindingSheet({}, ${parts});`, '#binding-sheet .binding-option-meta']],
  folders: [[`openGatchaFavlistSheet('1', ${folders});`, '#gatcha-favlist-sheet .binding-option-meta']],
  rating: [[`openRatingPrompt(${song}, {manual: true});`, '.rating-modal .rating-actions button']],
};
const STATES = {desktop: HOST, android: HOST, remote: REMOTE};
export const CLIENTS = [['/', 'desktop', {width: 1280, height: 844}], ['/', 'android', {width: 390, height: 844}], ['/remote', 'remote', {width: 390, height: 844}]];

// What the Host would get from an account, the announcements or an earlier session.
const REPLIES = {
  '/api/local-videos/devices': localReply('devices'),
  '/api/local-videos/folders': localReply('folders'),
  '/api/local-videos/search': localReply('search'),
  '/api/user-sync': {enabled: true, generation: 1, bindings: {}, view: {singers: [{singer_id: 'a', display_name: 'Earlier'}], songs: [], favlists: [], sources: []}},
  '/api/remote/past-names': [{name: 'Earlier', requester: 'Earlier'}],
  '/api/announcements/check': {available: true, automatic_ids: [], items: [{id: 'a', kind: 'notice', published_at: '2026-01-01T00:00:00Z', ends_at: '2027-01-01T00:00:00Z',
    title: {en: 'Title'}, body_markdown: {en: 'A paragraph of the article.\n\n- One item'}}]},
  '/api/announcements/shown': {},
};

/** Opens a page of one client; `enter(name)` loads it again in one of the states. */
export async function openClient(browser, host, [url, platform, viewport]) {
  if (platform !== 'remote') await host.api('/api/diagnostics/network', {enabled: true});
  const phone = platform !== 'desktop';
  const context = await browser.newContext({viewport, hasTouch: phone, isMobile: phone, reducedMotion: 'reduce'});
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.route(target => Object.hasOwn(REPLIES, target.pathname), route => {
    const path = new URL(route.request().url()).pathname;
    const data = platform === 'remote' && path === '/api/local-videos/devices'
      ? {revision:1, devices:[{id:'self', own:true, host:false, kind:'phone', name:'Phone', count:0}]}
      : REPLIES[path];
    return route.fulfill({json: {ok:true, data}});
  });
  if (platform !== 'remote') await context.route(target => target.pathname === '/', async route => {
    const response = await route.fetch();
    await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, `data-host-platform="${platform}"`)});
  });
  const page = await context.newPage();
  const enter = async name => {
    await page.goto(host.base + url);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    const identity = page.locator('#remote-identity-input');
    if (platform === 'remote' && await identity.isVisible()) {
      await identity.fill('Phone'); await page.keyboard.press('Enter');
      await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    }
    await page.evaluate(code => { (0, eval)(code); setLanguage('zh'); }, freeze);
    for (const [code, selector] of STATES[platform][name]) {
      await page.evaluate(code => (0, eval)(code), code);
      await page.locator(selector).first().waitFor({state: 'attached', timeout: 10000})
        .catch(error => { throw new Error(`${platform}: no ${selector} in the state "${name}"`, {cause: error}); });
    }
  };
  return {page, enter, states: Object.keys(STATES[platform]), close: () => context.close()};
}

/** Opens one client in every state and returns [state, what `measure` reads]. */
export async function readEveryState(browser, host, client, measure, argument) {
  const {page, enter, states, close} = await openClient(browser, host, client), results = [];
  for (const name of states) {
    await enter(name);
    results.push([name, await page.evaluate(measure, argument)]);
  }
  await close();
  return results;
}

/** The Audience page as the shell opens it, connected and with its exit enabled. */
export async function readAudience(browser, host, measure, argument) {
  const context = await browser.newContext({viewport: {width: 1280, height: 720}, locale: 'zh-CN', reducedMotion: 'reduce'}), results = [];
  await context.addCookies([...host.cookies].map(([name, value]) => ({name, value, url: host.base})));
  await context.addInitScript(() => {
    const session = {generation: 42, mode: 'localDualScreen', phase: 'active', controllerReady: true, playbackAuthority: 'host', mediaRendererOwner: 'host'};
    window.__TAURI__ = {core: {invoke: async () => session}, event: {listen: async () => () => {}}};
  });
  const page = await context.newPage();
  // A low window has a rule of its own for the exit button.
  for (const height of [900, 720]) {
    await page.setViewportSize({width: 1280, height});
    await page.goto(host.base + '/controller.html?presentationGeneration=42');
    await page.waitForFunction(() => document.querySelector('#controller-exit')?.disabled === false);
    results.push([`${height}px high`, await page.evaluate(measure, argument)]);
  }
  await context.close();
  assert.equal(results.length, 2);
  return results;
}
