// Inventory of every Remote modal surface and every Tab/Escape key handler in
// the page and the scripts it loads. Each modal surface must be a layer of the
// shared modal key dispatcher in remote.js; each other key handler is listed
// with the reason it cannot take keys from an open modal layer. A new
// showModal(), <dialog>, role="dialog"/aria-modal surface or Tab/Escape handler
// changes these counts and must be added here together with its registration.
import assert from 'node:assert/strict';
import test from 'node:test';
import path from 'node:path';
import { readSourceText as readFileSync } from './frontend_contract_support.mjs';
import { root } from './desktop_construction_support.mjs';

const STATIC = path.join(root, 'static');
const read = file => readFileSync(path.join(STATIC, file), 'utf8');
const html = read('remote.html');
const scripts = [...html.matchAll(/<script[^>]*src="\/?([^"]+)"/g)].map(match => match[1]);
// Comments may mention dialogs; only code and markup count.
const code = text => text.replace(/\/\*[\s\S]*?\*\//g, '').split(/\r?\n/)
  .filter(line => !line.trim().startsWith('//')).join('\n');
// Creation of a modal surface; attribute selectors such as [role="dialog"] are lookups, not surfaces.
const CREATE = /showModal\(|createElement\("dialog"\)|<dialog\b|setAttribute\("role", "dialog"\)|setAttribute\("aria-modal"|(?<!\[)role="dialog"|(?<!\[)aria-modal="true"/g;
const KEY = /["'](?:Escape|Tab)["']/;
// The argument text of the first call starting with `marker` (which ends with
// its opening parenthesis), up to the matching closing parenthesis.
function callArguments(source, marker) {
  const start = source.indexOf(marker);
  assert.ok(start >= 0, `missing ${marker}`);
  let depth = 0;
  for (let index = start + marker.length - 1; index < source.length; index++) {
    if (source[index] === '(') depth++;
    else if (source[index] === ')' && --depth === 0) return source.slice(start + marker.length, index);
  }
  assert.fail(`unbalanced ${marker}`);
}

// file -> number of creation sites and the dispatcher layers covering them.
const SURFACES = {
  'remote.html': {sites: 17, layers: ['historyExport', 'binding', 'gatchaFavlist', 'poolConfig', 'reorderConfirm', 'playback',
    'identity', 'rescan', 'duplicate', 'ktv', 'castRecovery']},
  'remote.js': {sites: 7, layers: ['rating', 'historyExport', 'duplicate', 'rescan', 'castRecovery']},
  'volume-control.js': {sites: 2, layers: ['volume']},
  'play-stats.js': {sites: 3, layers: ['playStats']},
  'song-detail.js': {sites: 2, layers: ['songDetail']},
  'local-videos.js': {sites: 2, layers: ['localVideos']},
  'remote-transport-client.js': {sites: 2, layers: ['internetJoin']},
  'ktv-remote.js': {sites: 1, layers: ['ktv']},
};
// Static markup surfaces by element id -> layer.
const MARKUP = {
  'history-export-dialog': 'historyExport', 'binding-sheet': 'binding', 'gatcha-favlist-sheet': 'gatchaFavlist',
  'gatcha-pool-config-sheet': 'poolConfig', 'reorder-confirm-sheet': 'reorderConfirm', 'playback-sheet': 'playback',
  'remote-identity-modal': 'identity', 'remote-rescan-dialog': 'rescan', 'duplicate-request-dialog': 'duplicate',
  'ktv-remote-modal': 'ktv', 'cast-recovery-dialog': 'castRecovery',
};
// file -> lines that read Tab or Escape, and why each cannot pre-empt an open layer.
const KEY_HANDLERS = {
  // Dispatcher (2 lines) and its focus loop; the Android Back bridge dispatches
  // a synthetic Escape on the focused element, which passes the dispatcher's
  // document capture listener like a real key. The header-menu and row-menu
  // handlers are bubbling document listeners: the dispatcher captures first and
  // stops the event whenever a layer is open.
  'remote.js': 6,
  // Handles no key: it tells a real one from the keyboard on the screen.
  'export-guard.js': 1,
  // Element listeners on the surface itself, behind the dispatcher's document
  // capture listener; they act only on Host or when no dispatcher is passed.
  'song-detail.js': 2,
  'volume-control.js': 1,
  'play-stats.js': 1,
  // Remote passes handleEscape: false; its Tab branch only closes the menu
  // without consuming the key.
  'playback-restart.js': 2,
  // Page-level controls (result pager, contextual search) outside every layer
  // root; the inert page cannot hold focus while a layer is open, and the
  // dispatcher captures the key first.
  'result-pagination.js': 1,
  'browse-search.js': 1,
  // Keeps the Escape that an input method uses for its own candidates from
  // reaching any layer; it never closes one.
  'request-input.js': 1,
  // Listens only while the camera preview fills the screen, above every layer;
  // Escape then belongs to it and goes back to the dialog.
  'ktv-scanner.js': 1,
};

test('every Remote modal surface is created only at inventoried sites', () => {
  const found = {};
  for (const file of ['remote.html', ...scripts]) {
    const sites = (code(read(file)).match(CREATE) || []).length;
    if (sites) found[file] = sites;
  }
  assert.deepEqual(found, Object.fromEntries(Object.entries(SURFACES).map(([file, entry]) => [file, entry.sites])));
});

test('every inventoried modal surface is registered with the modal key dispatcher', () => {
  const sources = Object.fromEntries(['remote.js', 'ktv-remote.js', 'volume-control.js', 'play-stats.js', 'song-detail.js', 'local-videos.js']
    .map(file => [file, code(read(file))]));
  const registered = new Set([
    ...[...sources['remote.js'].matchAll(/registerRemoteModal\("([A-Za-z]+)"/g)].map(match => match[1]),
    ...[...sources['ktv-remote.js'].matchAll(/modalLayers\.register\("([A-Za-z]+)"/g)].map(match => match[1]),
    ...[...sources['volume-control.js'].matchAll(/modal\?\.register\("([A-Za-z]+)"/g)].map(match => match[1]),
    ...[...sources['local-videos.js'].matchAll(/modal\?\.register\("([A-Za-z]+)"/g)].map(match => match[1]),
    ...[...sources['play-stats.js'].matchAll(/modal\?\.register\("([A-Za-z]+)"/g)].map(match => match[1]),
  ]);
  // Remote hands the dispatcher hooks to each shared script in that call's own
  // argument list (bracket-matched, so a neighbouring call cannot satisfy it).
  const HOOKS = 'register: registerRemoteModal, opened: remoteModalOpened, closed: remoteModalClosed }';
  const volumeCall = callArguments(sources['remote.js'], 'globalThis.BilikaraVolumeControl?.bind(');
  const statsCall = callArguments(sources['remote.js'], 'window.BilikaraPlayStats?.install(');
  const detailCall = callArguments(sources['remote.js'], 'window.BilikaraSongDetail.createSongDetailController(');
  const localCall = callArguments(sources['remote.js'], 'window.BilikaraLocalVideos?.install(');
  assert.ok(localCall.includes(`modal: { ${HOOKS}`), localCall);
  assert.ok(volumeCall.includes(`modal: { ${HOOKS}`), volumeCall);
  assert.ok(statsCall.includes(`modal: { ${HOOKS}`), statsCall);
  const detailId = detailCall.match(new RegExp(`modal: \\{ id: "([A-Za-z]+)", ${HOOKS.replace(/[{}]/g, '\\$&')}`))?.[1];
  assert.equal(detailId, 'songDetail', detailCall);
  registered.add(detailId);
  // The song detail registers and reports under the id Remote passes in.
  for (const call of ['modal?.register(modal.id,', 'modal?.opened(modal.id)', 'modal?.closed(modal.id)']) {
    assert.ok(sources['song-detail.js'].includes(call), call);
  }
  // Every layer reports both its opening and its closing.
  const reports = {
    'remote.js': ['rescan', 'binding', 'gatchaFavlist', 'poolConfig', 'reorderConfirm', 'playback', 'rating', 'historyExport',
      'duplicate', 'identity', 'castRecovery'].map(id => [`remoteModalOpened("${id}")`, `remoteModalClosed("${id}")`]).flat(),
    'local-videos.js': ['modal?.opened("localVideos")', 'modal?.closed("localVideos")'],
    'volume-control.js': ['modal?.opened("volume")', 'modal?.closed("volume")'],
    'play-stats.js': ['modal?.opened("playStats")', 'modal?.closed("playStats")'],
    'ktv-remote.js': ['modalLayers.opened("ktv")', 'modalLayers.closed("ktv")'],
  };
  for (const [file, calls] of Object.entries(reports)) {
    for (const call of calls) assert.ok(sources[file].includes(call), `${file} lacks ${call}`);
  }
  const transport = code(read('remote-transport-client.js'));
  assert.ok(transport.includes('(hidden ? global.remoteModalClosed : global.remoteModalOpened)("internetJoin")'));
  assert.ok((transport.match(/reportJoinLayer\(\);/g) || []).length >= 4, 'every join gate show/hide reports to the dispatcher');
  for (const [file, entry] of Object.entries(SURFACES)) {
    for (const layer of entry.layers) assert.ok(registered.has(layer), `${file}: layer ${layer} is not registered`);
  }
  const ids = [...html.matchAll(/<(?:dialog|div|section)\b[^>]*?\bid="([^"]+)"[^>]*>/g)]
    .filter(match => /^<dialog|role="dialog"/.test(match[0]) || /role="dialog"/.test(html.slice(match.index, match.index + 400).split('>')[0]))
    .map(match => match[1]);
  assert.deepEqual(ids.sort(), Object.keys(MARKUP).sort());
  for (const [id, layer] of Object.entries(MARKUP)) assert.ok(registered.has(layer), `#${id}: layer ${layer} is not registered`);
});

test('every Tab or Escape handler in the Remote page is inventoried', () => {
  const found = {};
  for (const file of scripts) {
    const lines = code(read(file)).split('\n').filter(line => KEY.test(line)).length;
    if (lines) found[file] = lines;
  }
  assert.deepEqual(found, KEY_HANDLERS);
  // The replay menu leaves Escape to the dispatcher on Remote.
  assert.match(code(read('remote.js')), /handleEscape: false,/);
  // Exiting layers absorb keys instead of passing them to the layer below.
  assert.match(code(read('remote.js')), /if \(top\.closing\?\.\(\)\) \{\s*event\.preventDefault\(\);\s*event\.stopImmediatePropagation\(\);\s*return;/);
});
