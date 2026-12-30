// A card, menu or dialog has as much room above its rows as below them
// (AGENTS.md §5.3): from the text or the control to the edge or divider, never
// from the boxes. A row that is 44px high for a touch target already brings
// room of its own, so a card that adds its padding looks larger on that side.
// This measures every group on the page in the states that hide or show rows,
// so that a new one is named here.
import assert from 'node:assert/strict';
import {mkdirSync, mkdtempSync, rmSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {chromium} from 'playwright';
import {root, runNative} from './desktop_construction_support.mjs';
import {readAudience} from './hidden_states_support.mjs';
import {buildNativeAlpha} from './native_runtime_artifacts.mjs';
import {RunningHost, isolatedEnvironment} from './native_host_support.mjs';

const alphaBinary = process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY;
const skip = process.platform !== 'linux' && !alphaBinary && 'Set BILIKARA_TEST_NATIVE_ALPHA_BINARY outside Linux';

const show = (...selectors) => selectors.map(selector => `document.querySelector('${selector}').hidden = false;`).join(' ');
const press = selector => `document.querySelector('${selector}').click();`;
const settings = `document.querySelector('#work-rail-settings')?.getClientRects().length ? document.querySelector('#work-rail-settings').click()
  : (document.querySelector('[data-android-page="my"]').click(), document.querySelector('#android-open-settings').click());`;
// The page keeps what the test shows: no snapshot paints over it.
const freeze = `fetchState = async () => {}; state.eventSource?.close();`;
const casting = `state.data = {...state.data, cast: {...state.data.cast, phase: 'active', connected: true, busy: false}, cast_connection: {...state.data.cast_connection, connected: true, room_name: 'TV', connection_type: 'dlna', busy: false},
    media_output: {...state.data.media_output, available: true, can_manage: true, authorized: true, busy: false, target: 'cast', requested_target: 'cast', status: 'streaming'}};
  BilikaraCast.sync(state.data.cast_connection); syncMediaOutputComponents();`;
const automaticStatus = `(dialog => { dialog.querySelector('.automatic-volume-toggle').hidden = false; const line = dialog.querySelector('[data-auto-status]'); line.hidden = false; line.textContent = 'Status'; })(document.querySelector('.volume-adjust-popover[open]'));`;
// Rows that need another platform, a receiver or a result of the check.
const castRows = `${show('#cast-wifi-settings', '#cast-download-pacing-settings', '#cast-dim-settings', '#cast-pipeline-row', '#ear-monitor-host-settings')} syncCastPreferences();
  (check => { check.hidden = false; check.textContent = t('mediaOutput.pipelineTest'); })(document.querySelector('.media-output-pipeline-test'));
  document.getElementById('cast-wifi-label').textContent = t('cast.autoSwitch.label');`;
const checkResult = `(row => { let line = row.querySelector('.media-output-pipeline-check');
  if (!line) { line = document.createElement('p'); line.className = 'media-output-pipeline-check'; row.append(line); }
  line.hidden = false; line.textContent = 'Result'; row.parentElement.append(row); })(document.getElementById('cast-pipeline-row'));`;
const syncActions = `${show('#user-sync-actions', '#user-sync-toggle')} document.querySelector('#user-sync-toggle > span').textContent = t('userSync.enable');`;

const CARDS = 'html[data-host-layout="portrait"] .settings-section, html:not([data-host-layout="portrait"]) .settings-section-card';
const PHONE_ACCESS = '#remote-mini-popover .remote-access-card';
// `ui_control_roles_browser` reads the inset of the pictures in its title rows.
const ACCESS = {
  'phone access': ['setRemoteQrPinned(true);', PHONE_ACCESS],
  'phone access, public room': ['setRemoteQrPinned(true);' + press('#internet-remote-disclosure'), PHONE_ACCESS],
};
// [what opens it, the cards, options]. `inner` reads only what stands between
// two dividers: a dialog has its 20px inset (§5.3) and less around its lines.
// `insets` compares the room at the top, the bottom and the side of the panel;
// `title` adds the distance under that title and the largest blank below it,
// and on a phone the distance of the dialog from both sides of the screen.
const HOST = {
  settings: [settings, CARDS],
  'settings, all casting rows': [settings + castRows, CARDS],
  'settings, result of the check': [settings + castRows + checkResult, CARDS],
  'settings, account sync off': [settings + syncActions, CARDS],
  'settings, account sync on': [settings + syncActions + show('#remote-names-setting'), CARDS],
  'settings, account shared': [settings + syncActions + show('#remote-names-setting', '#user-sync-everyone', '#account-share-setting'), CARDS],
  'settings, deletion refused': [settings + syncActions + show('#remote-names-setting', '#user-sync-everyone', '#account-share-setting', '#user-sync-rejected') + `document.querySelector('#user-sync-rejected').textContent = t('userSync.eraseRejected');`, CARDS],
  'cast menu': [press('#presentation-settings-toggle'), '#presentation-settings-panel'],
  'cast menu, connected': [casting + press('#presentation-settings-toggle'), '#presentation-settings-panel'],
  'volume editor': [press('#volume-value'), '.volume-adjust-popover[open]', {inner: true}],
  'volume editor, status': [press('#volume-value') + automaticStatus, '.volume-adjust-popover[open]', {inner: true}],
  ...ACCESS,
  'device dialog': [`BilikaraCast.show('devices');`, '#cast-modal .selection-modal-card'],
  'prompt for earlier names': [`document.getElementById('remote-names-prompt').showModal();`, '#remote-names-prompt'],
  'open-source licenses': [press('#licenses-button'), '#licenses-dialog'],
};
const PHONE = {
  playback: ['0;', '.stage-extended-controls'],
  'My page': [press('[data-android-page="my"]'), '.android-my-card'],
};
const WIDE = {
  playback: [`document.querySelector('#stage-controls-toggle').getClientRects().length && document.querySelector('#stage-controls-toggle').click();`, '.stage-extended-controls'],
};
const DESKTOP = {
  ...WIDE,
  'runtime settings': [press('#cache-settings-toggle'), '#cache-panel'],
  // These rows belong to the desktop shell.
  'settings, performance': [settings + show('#network-diagnostics-row', '#performance-diagnostics-row'), CARDS],
  'cast menu, place of the Host': [press('#presentation-settings-toggle') + `document.getElementById('presentation-output-choices').hidden = false;
    document.getElementById('presentation-host-target-section').classList.remove('hidden');
    for (const id of ['presentation-display-list', 'presentation-host-display-list']) {
      const list = document.getElementById(id); list.classList.remove('is-empty'); list.innerHTML = '<p class="presentation-display-empty">Screen</p>'; }`, '#presentation-settings-panel'],
  'random pool': [`document.getElementById('gatcha-pool-config-modal').classList.remove('hidden');
    for (const part of document.querySelectorAll('#gatcha-pool-config-modal [data-gatcha-personal-pool]')) part.hidden = false;
    for (const id of ['gatcha-pool-uid-options', 'gatcha-pool-favlist-options']) document.getElementById(id).innerHTML = '<p class="pool-config-empty">Empty</p>';`, '#gatcha-pool-config-modal .pool-config-column'],
};
const IOS = {'settings, playing on when locked': [settings + show('#background-playback-settings'), CARDS]};
const REMOTE = {
  'playback sheet': [press('#playback-dock'), '.playback-sheet-settings-card'],
  'playback sheet, ear monitor': [press('#playback-dock') + show('#remote-ear-monitor'), '.playback-sheet-settings-card'],
  'playback sheet, ear monitor error': [press('#playback-dock') + show('#remote-ear-monitor', '#ear-monitor-error'), '.playback-sheet-settings-card'],
  menu: [press('#remote-menu-toggle'), '#remote-menu-panel'],
  'menu, phone access': [press('#remote-menu-toggle') + press('#remote-qr-toggle'), '#remote-menu-panel'],
  'menu, casting': [press('#remote-menu-toggle') + press('#ktv-menu-toggle'), '#remote-menu-panel'],
  // An open section keeps the ordinary 16px of the menu below it (§5.6).
  'menu, appearance': [press('#remote-menu-toggle') + press('#remote-settings-toggle'), '#remote-menu-panel', {end: 16}],
  'volume editor': [press('#remote-volume-value'), '.volume-adjust-popover[open]', {inner: true}],
  // This dialog paints whenever the assistance or the connection changes, so
  // its state is set in the moment of measuring.
  'casting dialog, status': [`document.getElementById('ktv-remote-modal').showModal();`, '#ktv-remote-modal', {now: `document.querySelector('#ktv-remote-modal > .ktv-actions').hidden = true;
    document.getElementById('ktv-session-status').textContent = 'Status';`}],
  'casting dialog, scan again': [`document.getElementById('ktv-remote-modal').showModal();`, '#ktv-remote-modal', {now: `document.querySelector('#ktv-remote-modal > .ktv-actions').hidden = false;
    document.getElementById('ktv-session-status').textContent = '';
    for (const button of document.querySelectorAll('#ktv-remote-modal > .ktv-actions > button')) button.hidden = button.id !== 'ktv-rescan';`}],
  // The text ends the section; the line below it stays away from it.
  'menu, casting can resume': [press('#remote-menu-toggle') + press('#ktv-menu-toggle'), '#remote-menu-panel', {now: `document.getElementById('ktv-menu-recovery').hidden = false; document.getElementById('ktv-menu-resume').hidden = true;`}],
};

const CLIENTS = [
  {name: 'desktop', platform: 'desktop', viewport: {width: 1280, height: 900}, places: {...HOST, ...DESKTOP,
    // What the pointer over the button shows.
    'phone access, preview': [`document.getElementById('remote-mini-popover').style.cssText = 'visibility: visible; opacity: 1; transform: none';`, PHONE_ACCESS]}},
  {name: 'narrow desktop', platform: 'desktop', viewport: {width: 720, height: 1050}, places: WIDE},
  {name: 'touch desktop', platform: 'desktop', touch: true, viewport: {width: 1280, height: 900}, places: {...HOST, ...DESKTOP}},
  {name: 'iPad', platform: 'ios', touch: true, viewport: {width: 820, height: 1180}, places: {...WIDE, ...IOS}},
  {name: 'iPhone', platform: 'ios', touch: true, viewport: {width: 390, height: 844}, places: {...HOST, ...PHONE, ...IOS}},
  {name: 'Android', platform: 'android', touch: true, viewport: {width: 390, height: 844}, places: {...HOST, ...PHONE}},
  // Long names wrap their row on a small phone.
  {name: 'small Android', platform: 'android', touch: true, language: 'en', viewport: {width: 360, height: 740}, places: {settings: HOST.settings, ...ACCESS, ...PHONE}},
];
const REMOTES = [
  {name: 'phone', touch: true, viewport: {width: 390, height: 844}, places: REMOTE},
  {name: 'small phone', touch: true, language: 'en', viewport: {width: 360, height: 740}, places: REMOTE},
  {name: 'computer', viewport: {width: 1100, height: 800}, places: REMOTE},
];

// Dialogs have no dividers to measure from. Their text and controls stand 20px
// from every edge, 12px below the 32px row of the title, and nowhere further
// apart than 24px. `apart` names what must not touch the part above it, `level`
// what stands in the middle of its row.
const modal = id => `document.getElementById('${id}').showModal();`;
const words = (id, text = 'Text') => `document.getElementById('${id}').textContent = '${text}';`;
const parts = '{preferred_page: 1, pages: [{page: 1, part: "First", duration: 30}, {page: 2, part: "Second", duration: 40}]}';
const folders = "{folders: [{media_id: 1, title: 'Folder', media_count: 1}]}";
const song = '{id: "s", play_id: "s", bvid: "BV1xx411c7mD", title: "Song", display_title: "Song", requester_name: "Singer", owner_name: "Uploader", cache_status: "ready", cache_message: ""}';
const recovery = `state.data.media_output = {...state.data.media_output, recovery: {id: 1, phase: 'recovering', remaining_ms: 9000}};
  BilikaraCastRecovery.open(state.data.media_output.recovery);`;
const rating = [`openRatingPrompt(${song}, {manual: true}); document.querySelector('.rating-message').textContent = 'Text';`, '.rating-body', {title: '.rating-title', apart: '.rating-message'}];
const detail = [`initSearchDetailController(); searchDetailController.open({url: 'https://www.bilibili.com/video/BV1xx411c7mD', title: 'Song', owner_name: 'Uploader'});`, '.song-detail-card', {title: '.song-detail-title'}];
const confirm = intent => `openConfirm({message: 'Text', primaryLabel: 'OK', x: 100, y: 100, ${intent}});`;
// The early song change is a row of its own, with or without its line, before the
// compatibility row or at the end of the card (a Host without that test).
const earlySwitch = (line, last) => [`BilikaraCast.show('devices');`, '#cast-modal .cast-device-options', {...last ? {} : {level: '.cast-compatibility > button'}, now: `${casting}
    state.data.cast = {...state.data.cast, selected: 'one', renderers: [{device_key: 'one', label: 'TV'}], self_test: ${last ? 'null' : '{}'}, devices: {one: {early_switch_enabled: true,
      early_switch_applicable: true, early_switch_reason: null, early_switch_last: {path: 'fallback_natural', reason: 'position_untrusted'}, early_switch_fallbacks: ${line ? 2 : 0}}}};
    BilikaraCast.sync(state.data.cast_connection);
    for (const [selector, shown] of [['.cast-early .cache-preview-switch', true], ['.cast-early-note', ${line}], ['.cast-compatibility', ${!last}], ['.cast-notice', false], ['.cast-this-run', false]])
      if (Boolean(document.querySelector('#cast-modal .cast-device-options ' + selector).getClientRects().length) !== shown) throw Error(selector + ' should be ' + (shown ? 'shown' : 'hidden'));`}];
const HOST_DIALOGS = {
  confirmation: [confirm(`type: 'clear-playlist'`), '#confirm-popover', {insets: true}],
  update: [confirm(`type: 'install-app-update'`), '#confirm-popover', {title: '#confirm-title', ends: false}],
  export: [confirm(`type: 'export-history', source: 'played', pageSize: 200, sourceSelect: true, pageSizeSelect: true, hideMessage: true, secondaryLabel: 'CSV'`), '#confirm-popover', {title: '#confirm-title'}],
  parts: [`openBindingModal({}, ${parts});`, '#binding-modal .selection-modal-card', {title: 'h2'}],
  folders: [`openGatchaFavlistModal('1', ${folders});`, '#gatcha-favlist-modal .selection-modal-card', {title: 'h2'}],
  'song detail': detail,
  rating,
  // Its article stands 12px below the line (§5.12) and 20px above the edge.
  announcements: [`document.getElementById('announcements-modal').classList.remove('hidden');
    document.getElementById('announcements-content').innerHTML = '<article class="announcement-item"><div class="announcement-heading"><h3>Title</h3></div><div class="announcement-markdown"><p>Text</p></div></article>';`,
  '#announcements-modal .selection-modal-card', {title: 'h2', within: 8}],
  'reset of a tag': [`document.getElementById('developer-tag-reset-modal').classList.remove('hidden');` + words('developer-tag-reset-text') + words('developer-tag-reset-fields'),
    '#developer-tag-reset-modal .selection-modal-card', {title: 'h2', apart: '#developer-tag-reset-fields'}],
  'receiver reconnects': [recovery, '#cast-recovery-dialog', {title: 'h2'}],
  // The scanner itself needs the App.
  'switch to Remote': [`document.getElementById('android-remote-scanner').className = 'ktv-scan-view';` + words('android-remote-status') + modal('android-remote-dialog'),
    '#android-remote-dialog', {title: 'h2', apart: '#android-remote-status'}],
  // The list between the category and the answer is empty here.
  'account records': [show('#user-sync-member-label') + words('user-sync-feedback') + modal('user-sync-dialog'), '#user-sync-dialog', {title: 'h2', apart: '#user-sync-clear', blank: 28}],
  'prompt for earlier names': [modal('remote-names-prompt'), '#remote-names-prompt', {title: 'h2'}],
  // Painted and measured in one step: the dialog reads the Host again.
  'options of a device': [`BilikaraCast.show('devices');`, '#cast-modal .cast-device-options', {level: '.cast-compatibility > button, .cast-notice > button', now: `${casting}
    state.data.cast = {...state.data.cast, selected: 'one', renderers: [{device_key: 'one', label: 'TV'}], devices: {one: {}}, self_test: {}};
    BilikaraCast.sync(state.data.cast_connection);
    for (const node of document.querySelectorAll('.cast-notice, [data-cast-notice], .cast-compatibility, [data-cast-compatibility-test]')) node.hidden = false;
    document.querySelector('.cast-notice > p').textContent = 'Text'; document.querySelector('[data-cast-notice]').textContent = 'Retry';`}],
  'options of a device, early song change': earlySwitch(false, false),
  'options of a device, early song change with its line': earlySwitch(true, false),
  'options of a device, ending with the early song change': earlySwitch(false, true),
  'options of a device, ending with its line': earlySwitch(true, true),
  'full screen, phone access': [`document.querySelector('.player-panel').classList.add('is-tauri-fullscreen'); document.querySelector('.fullscreen-action-control').classList.add('is-qr-pinned');`,
    '#player-fullscreen-remote-popover .remote-access-card', {insets: true}],
};
const REMOTE_DIALOGS = {
  export: [modal('history-export-dialog') + `positionVisibleDialog(document.getElementById('history-export-dialog'));`, '#history-export-dialog', {title: 'h2'}],
  parts: [`openBindingSheet({}, ${parts});`, '#binding-sheet .binding-sheet-panel', {title: 'h2'}],
  folders: [`openGatchaFavlistSheet('1', ${folders});`, '#gatcha-favlist-sheet .binding-sheet-panel', {title: 'h2'}],
  'new order': [`openReorderConfirmSheet({itemId: 'a', targetIndex: 0, title: 'Song'});`, '#reorder-confirm-sheet .binding-sheet-panel', {title: 'h2'}],
  'song detail': detail,
  rating,
  'request made twice': [words('duplicate-request-message') + modal('duplicate-request-dialog') + `positionVisibleDialog(document.getElementById('duplicate-request-dialog'));`, '#duplicate-request-dialog', {title: 'h2'}],
  'receiver reconnects': [recovery, '#cast-recovery-dialog', {title: 'h2'}],
  // The target of the help button is taller than the title's row on touch.
  'casting dialog': [modal('ktv-remote-modal'), '#ktv-remote-modal', {title: 'h2', now: `document.querySelector('#ktv-remote-modal > .ktv-actions').hidden = true; ${words('ktv-session-status')}`}],
  'scan the Host again': [`document.getElementById('remote-rescan-view').className = 'ktv-scan-view';` + show('#remote-rescan-info-wrap') + words('remote-rescan-status') + modal('remote-rescan-dialog'),
    '#remote-rescan-dialog', {title: 'h2'}],
};
const DIALOG_CLIENTS = [...CLIENTS.filter(({name}) => ['desktop', 'touch desktop', 'Android'].includes(name)).map(client => ({...client, url: '/', places: HOST_DIALOGS})),
  ...REMOTES.filter(({name}) => ['phone', 'computer'].includes(name)).map(client => ({...client, url: '/remote', places: REMOTE_DIALOGS}))];

// Per card, the distance from every edge or divider to the nearest text and the
// nearest control, above and below. Text in a control belongs to the control.
const measure = ([selector, {inner = false, title, insets = Boolean(title), apart, level}]) => [...document.querySelectorAll(selector)].filter(card => card.getClientRects().length).flatMap(card => {
  card.scrollTop = 0;
  const box = card.getBoundingClientRect(), top = box.top + card.clientTop, wide = box.width / 2;
  const lines = [], marks = [];
  const solid = color => color !== 'transparent' && !/^rgba\(.*, 0\)$|\/ 0\)$/.test(color);
  const line = (from, height) => lines.push({top: from, bottom: from + height});
  const walk = node => {
    for (const child of node.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) {
        if (!child.textContent.trim()) continue;
        const range = document.createRange(), height = parseFloat(getComputedStyle(node).lineHeight);
        range.selectNodeContents(child);
        // The line of the text table, not the font's own height.
        for (const rect of range.getClientRects()) if (rect.width > 1) {
          const middle = rect.top + rect.height / 2, half = (height || rect.height) / 2;
          marks.push({top: middle - half, bottom: middle + half, left: rect.left, text: true, of: node});
        }
        continue;
      }
      if (child.nodeType !== Node.ELEMENT_NODE || child.matches('svg, option, script, style, template, [role="tooltip"], .contextual-info-glyph')) continue;
      const style = getComputedStyle(child), rect = child.getBoundingClientRect();
      if (style.display === 'none' || style.visibility === 'hidden' || style.opacity === '0' || style.clipPath === 'inset(50%)') continue;
      if (style.display === 'contents') { walk(child); continue; }
      const painted = solid(style.backgroundColor);
      if (rect.height <= 1.5 || rect.width <= 1.5) {
        if (painted && rect.width >= wide) line(rect.top, rect.height);
        continue;
      }
      for (const pseudo of ['::before', '::after']) {
        const own = getComputedStyle(child, pseudo);
        if (!['none', 'normal'].includes(own.content) && own.position === 'absolute' && parseFloat(own.borderBottomWidth) && parseFloat(own.width) >= wide)
          line(rect.top + child.clientTop + parseFloat(own.top), parseFloat(own.borderBottomWidth));
      }
      const framed = parseFloat(style.borderLeftWidth) > 0 && solid(style.borderLeftColor);
      // A closed disclosure ends its panel on the title's axis (§5.3).
      if (!framed && rect.width >= wide && !child.matches('.disclosure-row')) {
        const above = parseFloat(style.borderTopWidth), below = parseFloat(style.borderBottomWidth);
        if (above && solid(style.borderTopColor)) line(rect.top, above);
        if (below && solid(style.borderBottomColor)) line(rect.bottom - below, below);
      }
      if (child.matches('input[type="range"]')) marks.push({top: rect.top + rect.height / 2 - 9, bottom: rect.top + rect.height / 2 + 9, left: rect.left, of: child});
      else if (painted || framed || child.matches('img')) marks.push({top: rect.top, bottom: rect.bottom, left: rect.left, of: child});
      else walk(child);
    }
  };
  walk(card);
  lines.sort((a, b) => a.top - b.top);
  const bounds = [{bottom: top}, ...lines, {top: top + Math.max(card.clientHeight, card.scrollHeight)}];
  const name = card.id || card.getAttribute('aria-labelledby') || card.closest('[id]')?.id || card.className;
  // Text counts beside the control that is nearest, not from a row further in.
  const side = distances => {
    const control = Math.min(...distances.map(([distance]) => distance)), text = Math.min(...distances.filter(([distance, words]) => words && distance <= control + 20).map(([distance]) => distance));
    return {nearest: Math.round(control * 10) / 10, text: Number.isFinite(text) ? Math.round(text * 10) / 10 : null};
  };
  const panel = {card: name, panel: true}, least = Math.min, most = Math.max;
  if (insets) Object.assign(panel, {top: least(...marks.filter(mark => mark.text).map(mark => mark.top)) - top, side: least(...marks.map(mark => mark.left)) - box.left - card.clientLeft,
    bottom: bounds[bounds.length - 1].top - most(...marks.map(mark => mark.bottom))});
  if (title) {
    panel.ends = [box.left, innerWidth - box.right];
    const heading = card.querySelector(title), own = marks.filter(mark => heading.contains(mark.of)), all = [...marks, ...lines].sort((a, b) => a.top - b.top);
    const from = least(...own.map(mark => mark.top)), to = most(...own.map(mark => mark.bottom));
    // Below the 32px row of a title of one line, or the last line of a longer one.
    panel.title = least(...all.map(mark => mark.top).filter(value => value >= to - 1)) - most(to, from + 32);
    let reach = all[0].bottom;
    panel.blank = 0;
    for (const mark of all) { panel.blank = most(panel.blank, mark.top - reach); reach = most(reach, mark.bottom); }
  }
  if (apart) {
    const node = card.querySelector(apart), from = node.getBoundingClientRect().top;
    panel.apart = from - most(...marks.filter(mark => !node.contains(mark.of) && mark.top < from).map(mark => mark.bottom));
  }
  if (level) panel.level = most(...[...card.querySelectorAll(level)].map(node => {
    const own = node.getBoundingClientRect(), row = node.parentElement.getBoundingClientRect(), style = getComputedStyle(node.parentElement);
    return Math.abs(own.top + own.bottom - row.top - row.bottom - parseFloat(style.borderTopWidth) - parseFloat(style.paddingTop) + parseFloat(style.paddingBottom)) / 2;
  }));
  return [...insets || apart || level ? [panel] : [], ...bounds.slice(1).map((end, index) => {
    const start = bounds[index].bottom, row = marks.filter(mark => (mark.top + mark.bottom) / 2 > start && (mark.top + mark.bottom) / 2 < end.top);
    if (inner && (index === 0 || index === bounds.length - 2)) return null;
    // Two dividers, or one with nothing beside it.
    if (!row.length) return {card: name, row: index, empty: end.top - start};
    return {card: name, row: index, last: index === bounds.length - 2, above: side(row.map(mark => [mark.top - start, mark.text])), below: side(row.map(mark => [end.top - mark.bottom, mark.text]))};
  }).filter(Boolean)];
});
const stands = ({top, bottom, side, title = 12, blank = 0, apart = 8, level = 0}, widest = 24) => (top === undefined || [top, bottom].every(room => Math.abs(room - side) <= 4.5))
  && Math.abs(title - 12) <= 4.5 && blank <= widest + 0.5 && apart >= 8 && level <= 1;

// Text is compared with text and control with control. Where only one side has
// text, that side may answer with either.
const even = ({above, below, empty}, within) => empty === undefined && [[above.nearest, below.nearest],
  above.text !== null && below.text !== null ? [above.text, below.text] : [above.text ?? above.nearest, below.text ?? below.nearest]]
  .some(([a, b]) => Math.abs(a - b) <= within + 0.5);

async function start(t, songs = 0) {
  mkdirSync(path.join(root, '.tmp'), {recursive: true});
  const home = mkdtempSync(path.join(root, '.tmp/Card room '));
  let host, browser;
  t.after(async () => {
    try { await browser?.close(); } finally {
      try { await host?.close(); } finally { rmSync(home, {recursive: true, force: true, maxRetries: 5}); }
    }
  });
  const media = [];
  if (songs) {
    // The page of the Host really plays them. They last longer than the test may take,
    // so that no song ends and leaves the waiting list while it is measured.
    for (const [file, args] of [['video.mp4', ['-f', 'lavfi', '-i', 'color=c=0x224466:s=640x360:r=10:d=150', '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p']],
      ['audio.m4a', ['-f', 'lavfi', '-i', 'sine=frequency=220:sample_rate=48000:duration=150', '-af', 'volume=0.01', '-c:a', 'aac']]]) {
      media.push(path.join(home, file));
      const made = await runNative('ffmpeg', ['-hide_banner', '-loglevel', 'error', '-y', ...args, media.at(-1)], process.env, 30000);
      assert.equal(made.status, 0, made.stderr);
    }
    media.push(String(songs));
  }
  host = await RunningHost.start(alphaBinary || await buildNativeAlpha(), home, [home, path.join(root, 'static'), ...media], isolatedEnvironment(home), true);
  await host.api('/api/session-users/add', {name: 'Singer'});
  browser = await chromium.launch({headless: true});
  return {host, browser};
}

async function measureClient({host, browser}, url, {name, platform, touch = false, language = 'zh', viewport, places}) {
  const context = await browser.newContext({viewport, hasTouch: touch, isMobile: touch, reducedMotion: 'reduce'}), odd = [];
  await context.addCookies([...host.cookies].map(([key, value]) => ({name: key, value, url: host.base})));
  if (platform) await context.route(target => target.pathname === '/', async route => {
    const response = await route.fetch();
    await route.fulfill({response, body: (await response.text()).replace(/data-host-platform="[^"]*"/, `data-host-platform="${platform}"`)});
  });
  const page = await context.newPage();
  const settled = () => page.waitForFunction(() => document.getAnimations().every(animation => animation.playState !== 'running' || animation.effect.getTiming().iterations === Infinity));
  const open = async code => {
    await page.goto(host.base + url);
    await page.waitForFunction(() => typeof state !== 'undefined' && state.data);
    if (!platform) {
      if (!await page.evaluate(async () => { await fetchRemoteIdentity(); return Boolean(state.remoteIdentity?.registered); })) {
        await page.locator('#remote-identity-input').fill('Phone ' + name);
        await page.locator('#remote-identity-submit').click();
      }
      await page.locator('#remote-identity-modal').waitFor({state: 'hidden'});
    }
    await page.evaluate(([code, language]) => { setLanguage(language); (0, eval)(code); document.activeElement?.blur(); }, [freeze + code, language]);
    await settled();
  };
  for (const [place, [code, selector, options = {}]] of Object.entries(places)) {
    await open(code);
    const rows = await page.evaluate(([now, measure, input]) => { (0, eval)(now); return (0, eval)(`(${measure})`)(input); }, [options.now ?? '', String(measure), [selector, options]]);
    assert.ok(rows.length, `${name}, ${place}: nothing to measure at ${selector}`);
    for (const row of rows) {
      const ends = viewport.width > 480 || options.ends === false || (row.ends || []).every(room => Math.abs(room - 14) <= 1);
      const fits = row.panel ? ends && stands(row, options.blank) : row.last && options.end ? Math.abs(row.below.nearest - options.end) <= 1 : even(row, options.within ?? 4);
      if (!fits) odd.push({where: `${name}, ${place}`, ...row});
    }
  }
  return {odd, page, open, close: () => context.close()};
}

test('Host cards have as much room above their rows as below', {skip, timeout: 360000}, async t => {
  const running = await start(t);
  const odd = (await Promise.all(CLIENTS.map(async client => {
    const measured = await measureClient(running, '/', client);
    if (client.name === 'desktop') {
      // A room whose output has nothing to say ends with its own line.
      await measured.open(casting + `BilikaraCast.show('devices');`);
      // Painted and measured in one step: the dialog reads the Host again.
      const {shown, gap} = await measured.page.evaluate(code => {
        (0, eval)(code);
        const step = document.getElementById('cast-authorization-step'), line = step.querySelector('.cast-room-line').getBoundingClientRect();
        return {shown: line.height > 0, gap: step.getBoundingClientRect().bottom - line.bottom};
      }, casting);
      assert.ok(shown && Math.abs(gap) <= 1, `an empty output group leaves ${gap}px, room shown: ${shown}`);
    }
    await measured.close();
    return measured.odd;
  }))).flat();
  assert.deepEqual(odd, [], 'take the room of a 44px row out of the padding of its card, or name the reason in this test');
});

test('Remote cards have as much room above their rows as below', {skip, timeout: 240000}, async t => {
  const running = await start(t);
  const odd = (await Promise.all(REMOTES.map(async client => {
    const measured = await measureClient(running, '/remote', client);
    await measured.close();
    return measured.odd;
  }))).flat();
  assert.deepEqual(odd, [], 'take the room of a 44px row out of the padding of its card, or name the reason in this test');
});

test('dialogs keep one inset on every side and one distance under their title', {skip, timeout: 360000}, async t => {
  const running = await start(t);
  const odd = (await Promise.all(DIALOG_CLIENTS.map(async client => {
    const measured = await measureClient(running, client.url, client);
    await measured.close();
    return measured.odd;
  }))).flat();
  assert.deepEqual(odd, [], 'a removed line, a hidden row or a touch target left its room in this dialog');
  // The Audience shows the same card for phone access.
  for (const [where, rows] of await readAudience(running.browser, running.host, ([measure, input]) => {
    document.getElementById('controller-output-control').classList.add('is-qr-pinned');
    return (0, eval)(`(${measure})`)(input);
  }, [String(measure), ['#controller-remote-popover .remote-access-card', {insets: true}]])) {
    assert.ok(rows.length && rows.every(row => row.panel ? stands(row) : even(row, 4)), `${where}: ${JSON.stringify(rows)}`);
  }
});

// The rows of a song list meet at their divider. Above it stands the last line
// of one song, below it the title of the next.
const rows = () => {
  const visible = node => node.getClientRects().length && getComputedStyle(node).visibility !== 'hidden';
  const songs = [...document.querySelectorAll('.song-item, .queue-item, .history-item')].filter(visible);
  const edges = song => {
    const title = song.querySelector('.song-title, .queue-title, .history-title'), style = getComputedStyle(title);
    // The letters, not the line around them.
    const air = (parseFloat(style.lineHeight) - parseFloat(style.fontSize)) / 2;
    const last = [...song.querySelectorAll('.requester-badge, .menu-toggle, .history-meta')].filter(visible).map(node => node.getBoundingClientRect().bottom);
    return {top: song.getBoundingClientRect().top, title: title.getBoundingClientRect().top + air, bottom: Math.max(...last)};
  };
  const list = songs.map(edges);
  return list.slice(1).map((song, index) => ({above: song.top - list[index].bottom, below: song.title - song.top}));
};
test('song lists have as much room above their dividers as below, and their columns stand under the current song', {skip, timeout: 120000}, async t => {
  const {host, browser} = await start(t, 3);
  for (const [name, url, platform, viewport] of [['phone Host', '/', 'android', {width: 390, height: 844}], ['Remote', '/remote', null, {width: 390, height: 844}]]) {
    const {page, open, close} = await measureClient({host, browser}, url, {name, platform, touch: true, viewport, places: {}});
    await open(platform ? press('[data-android-page="queue"]') : '0;');
    await page.waitForFunction(() => document.querySelectorAll('.song-item, .queue-item').length === 2);
    const found = await page.evaluate(rows);
    assert.ok(found.length === 1 && found.every(({above, below}) => above >= 10 && Math.abs(above - below) <= 3), `${name} ${JSON.stringify(found)}`);
    // The first title has that distance from the current song or the tabs.
    const first = await page.evaluate(() => {
      const visible = selector => [...document.querySelectorAll(selector)].find(node => node.getClientRects().length);
      const title = visible('.song-title, .queue-title'), {lineHeight, fontSize} = getComputedStyle(title);
      return title.getBoundingClientRect().top + (parseFloat(lineHeight) - parseFloat(fontSize)) / 2 - (visible('.queue-current') || visible('.view-toggle')).getBoundingClientRect().bottom;
    });
    assert.ok(Math.abs(first - found[0].below) <= 2, `${name} first ${first} others ${found[0].below}`);
    // Inside the tabs or the card of the current song: badge, title and the circle of the menu.
    const insets = await page.evaluate(() => {
      const box = selector => [...document.querySelectorAll(selector)].find(node => node.getClientRects().length)?.getBoundingClientRect();
      const frame = box('.queue-current') || box('.view-toggle');
      const from = (badge, title, menu) => badge && [badge.left + badge.width / 2 - frame.left, frame.right - title.right, frame.right - menu.right].map(Math.round);
      return {current: from(box('.queue-current-progress-badge'), box('.queue-current-title'), box('.queue-current-actions') || box('.queue-current-title')),
        row: from(box('.song-item .song-progress-badge, .queue-item .queue-order'), box('.song-title, .queue-main'), box('.song-item .menu-toggle, .queue-item .menu-toggle'))};
    });
    if (platform) assert.deepEqual(insets.row, insets.current, name);
    else {
      const badge = await page.evaluate(() => document.querySelector('.queue-item .queue-badge-column').getBoundingClientRect().left - document.querySelector('.view-toggle').getBoundingClientRect().left);
      assert.deepEqual([Math.round(badge), ...insets.row.slice(1)], [11, 13, 13], 'the edges of the phone Host');
      // The document scrolls, so no result list keeps a gap for a scrollbar of its own.
      const uneven = await page.evaluate(() => [...document.querySelectorAll('.request-panel :is(.search-results, .tag-browser-tags, .category-browser-grid, .follow-up-grid)')]
        .filter(node => getComputedStyle(node).paddingLeft !== getComputedStyle(node).paddingRight).map(node => node.id || node.className));
      assert.deepEqual(uneven, []);
      assert.ok(await page.evaluate(() => document.querySelectorAll('.request-panel .search-results').length) >= 3);
    }
    // Both clients show the same row: a title whose second line is whole, and a
    // singer's tag that is lower than the buttons beside it.
    const row = await page.evaluate(() => {
      const song = document.querySelector('.song-item, .queue-item'), title = song.querySelector('.song-title, .queue-title');
      const pill = song.querySelector('.song-requester, .queue-requester'), style = getComputedStyle(title);
      title.innerHTML = '一<br>二'; pill.textContent = 'Singer'; pill.classList.remove('hidden');
      return {text: [style.fontSize, style.lineHeight, style.fontWeight], title: title.getBoundingClientRect().height,
        pill: pill.getBoundingClientRect().height, menu: song.querySelector('.menu-toggle').getBoundingClientRect().height};
    });
    assert.deepEqual(row, {text: ['16px', '20px', '700'], title: 40, pill: 26, menu: 28}, name);
    // The selected track is filled in every theme.
    await page.locator('.audio-variant-button.active').first().waitFor({state: 'attached'});
    for (const theme of ['light', 'dark', 'blue']) assert.equal(await page.evaluate(async theme => {
      applyTheme(theme);
      const track = document.querySelector('.audio-variant-button.active'), probe = document.createElement('i');
      await Promise.all(track.getAnimations().map(animation => animation.finished.catch(() => {})));
      probe.style.background = 'var(--primary-action-bg)';
      document.body.append(probe);
      const same = getComputedStyle(track).backgroundColor === getComputedStyle(probe).backgroundColor;
      probe.remove();
      return same;
    }, theme), true, `${name}, ${theme}: the selected track`);
    await page.evaluate(() => applyTheme('light'));
    // Title, divider and field end where the tabs end, and the tabs stand as far
    // from the field on both clients.
    await open(platform ? press('[data-android-page="request"]') : '0;');
    const lines = await page.evaluate(phone => {
      const box = selector => [...document.querySelectorAll(selector)].find(node => node.getClientRects().length).getBoundingClientRect();
      const tabs = box('.request-subview-tabs, #remote-request-primary-tabs'), field = box('#url-input'), title = box('#workspace-request-heading, .remote-request-head h2');
      const head = document.querySelector('.topbar, .remote-request-head'), own = head.getBoundingClientRect(), line = getComputedStyle(head, '::after');
      const divider = phone ? {left: own.left + parseFloat(line.left), right: own.right - parseFloat(line.right)} : own;
      return {left: [title, divider, field].map(part => Math.round(part.left - tabs.left)), right: [divider, field].map(part => Math.round(part.right - tabs.right)),
        gap: Math.round(box('#add-form, #request-form').top - tabs.bottom)};
    }, Boolean(platform));
    assert.deepEqual(lines, {left: [0, 0, 0], right: [0, 0], gap: 12}, name);
    // On a phone the small line stands below the title (§5.7), also on the page without the common heading.
    if (platform) await open(press('[data-android-page="request"]') + press('#android-request-random'));
    else {
      await open(press('#remote-identity-rename'));
      const [cancel, save] = await page.evaluate(() => ['remote-identity-cancel', 'remote-identity-submit'].map(id => document.getElementById(id).getBoundingClientRect()));
      assert.ok(cancel.width && cancel.top === save.top && cancel.right < save.left, `the buttons of the new name share one row ${JSON.stringify([cancel, save])}`);
      await open('0;');
    }
    const [title, small] = await page.evaluate(() => ['gatcha-title', 'gatcha-tag'].map(id => document.getElementById(id).getBoundingClientRect()));
    assert.ok(title.height && title.bottom <= small.top, `${name} ${JSON.stringify([title, small])}`);
    await close();
  }
});

test('switches, tabs, tracks, messages and the random song look the same on the phone Host and on the Remote', {skip, timeout: 90000}, async t => {
  const running = await start(t), samples = [], signedOut = [];
  for (const [name, url, platform] of [['phone Host', '/', 'android'], ['Remote', '/remote', null]]) {
    const {page, open, close} = await measureClient(running, url, {name, platform, touch: true, viewport: {width: 390, height: 844}, places: {}});
    const look = {};
    await open(platform ? press('[data-android-page="queue"]') : '0;');
    look.tabs = await page.evaluate(() => [...document.querySelectorAll('#android-queue-tabs button, #queue-view-button, #history-view-button')]
      .filter(node => node.getClientRects().length).map(node => node.innerText.trim()));
    await page.evaluate(() => setAppMessage('A message'));
    await page.locator('#app-toast').waitFor();
    look.message = await page.evaluate(() => Math.round(document.querySelector('#android-host-dock:not([hidden]), #playback-dock').getBoundingClientRect().top
      - document.getElementById('app-toast').getBoundingClientRect().bottom));
    if (platform) await open(press('[data-android-page="request"]') + press('#android-request-random'));
    // Nobody is signed in to Bilibili here. That differs on purpose: only the
    // Host can sign in, so its button leads there, while the Remote says where
    // to do it and keeps the draw off.
    signedOut.push(await page.evaluate(() => {
      const button = document.getElementById('gatcha-button'), notice = document.getElementById('gatcha-login-notice');
      button.getAnimations().forEach(animation => animation.finish());
      const style = getComputedStyle(button), probe = document.createElement('i');
      probe.style.cssText = 'background: var(--primary-action-bg); color: var(--primary-action-color)';
      document.body.append(probe);
      const primary = getComputedStyle(probe), colors = [[style.backgroundColor, style.color], [primary.backgroundColor, primary.color]].map(String);
      probe.remove();
      return {label: button.textContent.trim(), disabled: button.disabled, primary: colors[0] === colors[1], opacity: style.opacity, notice: notice.checkVisibility() && notice.textContent.trim()};
    }));
    // The button itself is one component, and it looks the same while it is off.
    look.random = await page.evaluate(() => {
      const button = document.getElementById('gatcha-button'), row = button.parentElement, text = getComputedStyle(document.querySelector('.gatcha-panel .gatcha-desc'));
      button.disabled = true;
      button.getAnimations().forEach(animation => animation.finish());
      const off = getComputedStyle(button), box = button.getBoundingClientRect();
      return {text: [text.fontSize, text.lineHeight], fills: Math.round(row.getBoundingClientRect().width - box.width), height: box.height,
        shape: [off.borderTopLeftRadius, off.fontSize, off.fontWeight], off: [off.backgroundColor, off.color, off.opacity]};
    });
    for (const theme of ['light', 'dark', 'blue']) look[theme] = await page.evaluate(async theme => {
      applyTheme(theme);
      const probe = document.createElement('i'), color = value => { probe.style.color = value; return getComputedStyle(probe).color; };
      const box = document.createElement('div');
      box.innerHTML = '<label class="cache-preview-field"><input type="checkbox" checked><span class="cache-preview-switch"></span></label><button class="audio-variant-button"></button>';
      document.body.append(probe, box);
      const fill = getComputedStyle(box.querySelector('.cache-preview-switch')).backgroundColor, track = getComputedStyle(box.querySelector('button')).color;
      const same = {on: fill === color('var(--accent)'), track: track === color('var(--ink)')};
      probe.remove(); box.remove();
      return same;
    }, theme);
    samples.push(look);
    await close();
  }
  assert.deepEqual(samples[0], samples[1]);
  assert.deepEqual([samples[0].message, samples[0].random.fills, samples[0].random.height], [12, 0, 44]);
  assert.deepEqual(signedOut, [
    {label: '去登录', disabled: false, primary: true, opacity: '1', notice: '请登录 Bilibili 账号'},
    {label: '试试运气', disabled: true, primary: false, opacity: '0.48', notice: '请先在 Host 登录 Bilibili'},
  ]);
  for (const theme of ['light', 'dark', 'blue']) assert.deepEqual(samples[0][theme], {on: true, track: true}, theme);
});

test('an empty list shows one card on the phone Host and on the Remote', {skip, timeout: 60000}, async t => {
  const running = await start(t), cards = [];
  for (const [name, url, platform] of [['phone Host', '/', 'android'], ['Remote', '/remote', null]]) {
    const {page, open, close} = await measureClient(running, url, {name, platform, touch: true, viewport: {width: 390, height: 844}, places: {}});
    await open(platform ? press('[data-android-page="queue"]') : '0;');
    await page.locator('.queue-empty').first().waitFor();
    cards.push(await page.evaluate(() => {
      const card = [...document.querySelectorAll('.queue-empty')].find(node => node.getClientRects().length), style = getComputedStyle(card);
      return [card.getBoundingClientRect().height, style.borderTopLeftRadius, style.fontSize, style.lineHeight, style.textAlign];
    }));
    await close();
  }
  assert.deepEqual(cards[0], cards[1]);
});

// A phone draws the scroll indicator over the content, 8px wide with its margin.
const MANY_PARTS = '{preferred_page: 1, pages: Array.from({length: 24}, (_, i) => ({page: i + 1, part: `Part ${i + 1}`, duration: 30}))}';
const MANY_FOLDERS = '{folders: Array.from({length: 24}, (_, i) => ({media_id: i + 1, title: `Folder ${i + 1}`, media_count: 3}))}';
const MANY_RECEIVERS = `state.data = {...state.data, cast: {...state.data.cast, available: true, phase: 'idle', busy: false, connected: false,
  renderers: Array.from({length: 24}, (_, i) => ({device_key: 'tv' + i, label: 'Room ' + i}))}}; BilikaraCast.sync(state.data.cast_connection); BilikaraCast.show('devices');`;
const LONG = {
  host: {parts: [`openBindingModal({}, ${MANY_PARTS});`, '#binding-modal'], folders: [`openGatchaFavlistModal('1', ${MANY_FOLDERS});`, '#gatcha-favlist-modal'], receivers: [MANY_RECEIVERS, '#cast-modal'],
    pool: ['openPoolConfigModal();', '#gatcha-pool-config-modal']},
  remote: {parts: [`openBindingSheet({}, ${MANY_PARTS});`, '#binding-sheet'], folders: [`openGatchaFavlistSheet('1', ${MANY_FOLDERS});`, '#gatcha-favlist-sheet'], pool: ['openPoolConfigSheet();', '#gatcha-pool-config-sheet']},
};
test('the scroll indicator of a phone has a lane of its own beside the rows of every dialog', {skip, timeout: 120000}, async t => {
  const running = await start(t);
  const clients = ['ios', 'android', ''].flatMap(platform => [[390, 844], [360, 540], [820, 640]].map(([width, height]) => ({name: `${platform || 'remote'} ${width}x${height}`, platform, touch: true, viewport: {width, height}, places: {}})));
  const measured = (await Promise.all(clients.map(async client => {
    const {page, open, close} = await measureClient(running, client.platform ? '/' : '/remote', client), found = [];
    for (const [place, [code, dialog]] of Object.entries(LONG[client.platform ? 'host' : 'remote'])) {
      await open(code);
      // A new Host has no sources of its own: the lists of the pool get rows.
      if (place === 'pool') await page.evaluate(() => { for (const list of document.querySelectorAll('#gatcha-pool-uid-options, #gatcha-pool-favlist-options'))
        list.replaceChildren(...Array.from({length: 24}, (_, i) => Object.assign(document.createElement('label'), {className: 'selection-option binding-option pool-config-option', textContent: `Source ${i}`}))); });
      found.push(...await page.evaluate(dialog => {
        const shown = node => node.getClientRects().length > 0 && getComputedStyle(node).visibility !== 'hidden';
        const areas = [...document.querySelectorAll(`${dialog} *`)].filter(node => shown(node) && /auto|scroll/.test(getComputedStyle(node).overflowY) && node.scrollHeight > node.clientHeight + 1);
        return areas.map(area => {
          const box = area.getBoundingClientRect(), edge = box.left + area.clientLeft + area.clientWidth;
          const rows = [...area.querySelectorAll('button, label, select, input')].filter(shown).map(node => node.getBoundingClientRect().right);
          return {area: area.id || area.className, lane: edge - Math.max(...rows), sideways: area.scrollWidth - area.clientWidth};
        });
      }, dialog).then(areas => areas.length ? areas.map(area => ({place, ...area})) : [{place, area: 'nothing scrolls'}]));
    }
    await close();
    return found.map(area => ({where: client.name, ...area}));
  }))).flat();
  assert.deepEqual(measured.filter(area => !(area.lane >= 8 && area.lane <= 24 && area.sideways <= 0)), []);
});

test('phones held sideways keep clear of the camera and of the line under the title', {skip, timeout: 60000}, async t => {
  const running = await start(t), sideways = {width: 852, height: 393};
  const remote = await measureClient(running, '/remote', {name: 'remote sideways', touch: true, viewport: sideways, places: {}});
  await remote.open(`document.documentElement.style.setProperty('--remote-safe-area-left', '59px'); document.documentElement.style.setProperty('--remote-safe-area-right', '59px');`);
  assert.deepEqual(await remote.page.evaluate(() => { const at = selector => document.querySelector(selector).getBoundingClientRect();
    return [at('.request-panel').left, innerWidth - at('.queue-panel').right]; }), [75, 75]);
  // One question after the other: the second one is not taken for a No.
  const answers = await remote.page.evaluate(async () => {
    const dialog = document.getElementById('duplicate-request-dialog') || elements.duplicateDialog, asked = [];
    const ask = message => confirmRemoteAction({title: 'request.duplicateTitle', message, action: 'request.duplicateAction'});
    const first = ask('first'), second = ask('second');
    for (const [answer, value] of [[first, 'cancel'], [second, 'confirm']]) {
      await new Promise(resolve => setTimeout(resolve, 50));
      asked.push(dialog.open && dialog.querySelector('#duplicate-request-message').textContent);
      dialog.close(value); asked.push(await answer);
    }
    return asked;
  });
  assert.deepEqual(answers, ['first', false, 'second', true]);
  await remote.close();
  const host = await measureClient(running, '/', {name: 'host sideways', platform: 'android', touch: true, viewport: sideways, places: {}});
  await host.open(`document.querySelector('[data-android-page="queue"]').click();`);
  const room = await host.page.evaluate(() => {
    const bar = document.querySelector('.topbar').getBoundingClientRect(), title = document.querySelector('.android-page-heading h1, .android-page-heading h2'), tag = document.querySelector('.android-page-heading .section-tag');
    const range = document.createRange(), ends = node => { range.selectNodeContents(node); const style = getComputedStyle(node), box = range.getBoundingClientRect(), air = (parseFloat(style.lineHeight) - parseFloat(style.fontSize)) / 2; return [box.top + Math.max(0, air), box.bottom - Math.max(0, air)]; };
    return {above: ends(title)[0] - bar.top, below: bar.bottom - ends(tag)[1]};
  });
  assert.ok(Math.abs(room.above - room.below) <= 4.5, JSON.stringify(room));
  await host.close();
});
