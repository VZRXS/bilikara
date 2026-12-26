// The phone Apps around the page: Back, docks and menus that the shell and the
// page share, on the shipped Host page of a real native Host.
import assert from 'node:assert/strict';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {open, prepareHost, skip} from './browser/native_page.mjs';

before(prepareHost, {timeout: 300000});

test('Back from the fullscreen phone-access menu returns to the phone button that opened it', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android');
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    elements.playerPanel.classList.add('is-tauri-fullscreen');
    await new Promise(resolve => setTimeout(resolve, 100));
    const trigger = elements.androidFullscreenRemoteButton; trigger.focus(); trigger.click();
    await new Promise(resolve => setTimeout(resolve, 100));
    const opened = state.playerFullscreenRemotePinned; document.activeElement.blur();
    window.bilikaraHostBack ? window.bilikaraHostBack() : document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true, cancelable: true}));
    await new Promise(resolve => setTimeout(resolve, 100));
    return {opened, open: state.playerFullscreenRemotePinned, focus: document.activeElement.id};
  });
  assert.deepEqual(seen, {opened: true, open: false, focus: 'android-fullscreen-remote-button'});
});

test('a tap on the native iOS dock puts away what an outside tap closes', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'ios', {history: true});
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const wait = () => new Promise(resolve => setTimeout(resolve, 300));
    const dock = async index => { window.dispatchEvent(new CustomEvent('bilikara:ios-dock-select', {detail: {index}})); await wait(); };
    const out = {};
    setRemoteQrPinned(true); await wait(); await dock(3); out.access = state.remoteQrPinned;
    await dock(0);
    elements.audioVariantBar.classList.remove('is-inline'); setAudioVariantPopoverOpen(true); out.opened = state.audioVariantBarExpanded;
    await dock(3); out.tracks = state.audioVariantBarExpanded;
    await dock(1); elements.clearPlaylistButton.disabled = false; elements.clearPlaylistButton.click(); await wait(); out.asked = state.confirmIntent?.type;
    await dock(3); out.question = state.confirmIntent; out.page = document.documentElement.dataset.hostPage;
    return out;
  });
  assert.deepEqual(seen, {access: false, opened: true, tracks: false, asked: 'clear-playlist', question: null, page: 'users'});
});
