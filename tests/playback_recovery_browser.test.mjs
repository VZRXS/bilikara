// Playback and pairing that must survive a late reply, a lost connection or the
// next song, on the shipped Host and Remote pages of a real native Host.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test, {before} from 'node:test';
import {chromium, webkit} from 'playwright';
import {open, prepareHost, skip} from './browser/native_page.mjs';

before(prepareHost, {timeout: 300000});

test('every control of a single-screen native engine works', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop', {history: true});
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    let toggled = 0; toggleMountedLocalPlayback = () => { toggled++; }; publishPresentationPlaybackState = async () => {};
    const current = isCurrentHostPlaybackSession; isCurrentHostPlaybackSession = () => true;
    const rows = [];
    for (const engine of ['windows', 'macos', 'gstreamer']) {
      toggled = 0;
      state.hostPlaybackSession = {...state.hostPlaybackSession, engine, readyCommitted: true, native: true};
      renderPresentationHostSurface();
      await handlePresentationHostControl('toggle', elements.presentationHostPlay);
      rows.push([engine, elements.presentationHostControls.hidden, elements.presentationHostNext.disabled, hostRestartContext().enabled, toggled]);
    }
    isCurrentHostPlaybackSession = current;
    return rows;
  });
  assert.deepEqual(seen, [['windows', false, false, true, 1], ['macos', false, false, true, 1], ['gstreamer', false, false, true, 1]]);
});

for (const engine of [chromium, webkit]) test(`${engine.name()}: a volume confirmed without a change follows later changes and is not sent on closing`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, 'desktop', {history: true});
  const seen = await page.evaluate(() => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const sent = []; setLocalPlayerVolumeAndMuted = async value => { sent.push(value); };
    state.localPlayerVolume = .5;
    elements.volumeValue.click();
    const dialog = document.querySelector('.volume-adjust-popover[open]'), input = dialog.querySelector('input[type="number"]');
    input.value = '50';
    for (const type of ['input', 'change']) input.dispatchEvent(new Event(type, {bubbles: true}));
    // Somebody else turns it down while the dialog stays open.
    state.localPlayerVolume = .3;
    globalThis.BilikaraVolumeControl.refreshAutomatic(elements.volumeSlider);
    const shown = input.value;
    dialog.querySelector('[data-volume-close]').click();
    return {shown, sent};
  });
  assert.deepEqual(seen, {shown: '30', sent: []});
});

test('typed pitch and delay are sent as whole steps inside the allowed range', {skip, timeout: 90000}, async t => {
  for (const remote of [true, false]) {
    const {page} = await open(t, chromium, remote ? 'android' : 'desktop', {history: true, remote});
    const seen = await page.evaluate(async remote => {
      state.eventSource?.close(); fetchState = async () => {}; if (!remote) pollHostState = async () => {};
      setFormMessage = setAppMessage = () => {};
      const sent = []; let refuse = false;
      const answer = async (url, body) => {
        sent.push(body.key_shift ?? body.effective_delay_ms);
        if (refuse) throw new Error('refused');
        return body.type ? {effective_delay_ms: body.effective_delay_ms} : {...state.data, state_revision: currentRevision() + 1,
          player_settings: {...state.data.player_settings, key_shift: body.key_shift}};
      };
      const currentRevision = () => Number(state.data.state_revision || 0);
      if (remote) apiPost = answer; else queueLocalPlayerSettingsWrite = answer;
      const pitch = remote ? elements.remoteKeyShiftInput : elements.keyShiftInput;
      const setPitch = remote ? setRemoteKeyShift : setLocalPlayerKeyShift, setDelay = remote ? setRemoteAvOffset : setAvOffset;
      // The field keeps the focus, so it must show the value in use by itself.
      Object.defineProperty(document, 'activeElement', {configurable: true, get: () => pitch});
      const shown = [];
      for (const typed of ['1.5', '9']) { pitch.value = typed; await setPitch(typed); shown.push(pitch.value); }
      refuse = true; pitch.value = '3'; await setPitch('3'); shown.push(pitch.value); refuse = false;
      await setDelay('6000'); await setDelay('-9999.6');
      return {sent, shown};
    }, remote);
    assert.deepEqual(seen, {sent: [2, 6, 3, 5000, -5000], shown: ['2', '6', '6']}, remote ? 'Remote' : 'Host');
  }
});

for (const engine of [chromium, webkit]) test(`${engine.name()}: a new song on the Remote starts at its own pitch, not at the one just pressed`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, 'android', {history: true, remote: true});
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {};
    let answer; const sent = [];
    apiPost = async (url, body) => { sent.push(body.key_shift, body.expected_item_incarnation_id === state.data.current_item.item_incarnation_id); return new Promise(resolve => { answer = resolve; }); };
    const old = state.data = {...state.data, current_item: {...state.data.current_item, item_incarnation_id: 'first'}}, pressed = setRemoteKeyShift(1), before = currentRemoteKeyShift();
    applyStateSnapshot({...state.data, state_revision: currentStateRevision() + 1, playlist: [], playback_generation: old.playback_generation + 1,
      current_item: {...old.playlist[0], item_incarnation_id: 'second'}, player_settings: {...old.player_settings, key_shift: 0}}, {forceRender: true});
    render();
    const shown = elements.remoteKeyShiftInput.value;
    answer({...old, player_settings: {...old.player_settings, key_shift: 1}}); await pressed;
    const after = currentRemoteKeyShift(); void setRemoteKeyShift(after + 1);
    return {before, shown, after, sent};
  });
  // Every request names the song it was pressed for, so the Host can refuse a late one.
  assert.deepEqual(seen, {before: 1, shown: '0', after: 0, sent: [1, true, 1, true]});
});

for (const engine of [chromium, webkit]) test(`${engine.name()}: a pitch entered twice on the Remote still reports a refusal`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, 'android', {history: true, remote: true});
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {};
    const shown = []; setFormMessage = (message, error) => { if (error) shown.push(message); };
    let refuse, sent = 0; apiPost = () => { sent += 1; return new Promise((_, reject) => { refuse = () => reject(new Error('refused')); }); };
    elements.remoteKeyShiftInput.value = '2'; const first = setRemoteKeyShift('2'); await setRemoteKeyShift('2');
    refuse(); await first;
    return {sent, shown, value: elements.remoteKeyShiftInput.value};
  });
  assert.deepEqual(seen, {sent: 1, shown: ['refused'], value: '0'});
});

test('a pairing code that failed says so in fullscreen too, and is drawn again on reopening', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'android');
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const settle = () => new Promise(resolve => setTimeout(resolve, 200));
    const placeholder = elements.playerFullscreenPublicQrPlaceholder, texts = [];
    for (const detail of [{}, {qr_error: true}]) {
      document.dispatchEvent(new CustomEvent('bilikara:internet-remote-display', {detail: {mode: 'internet', active: true, url: 'https://rtc.example.test/remote.html#x', ...detail}}));
      texts.push(placeholder.textContent);
    }
    const source = state.data.remote_access, attempts = () => [...document.querySelectorAll('[data-qr-failures]')].reduce((sum, image) => sum + Number(image.dataset.qrFailures), 0);
    state.data.remote_access = {...source, qr_image: 'data:image/svg+xml;base64,YmFk'}; renderRemoteAccess(state.data.remote_access); await settle();
    const failed = [attempts(), Boolean(state.remoteAccessQrFailure)];
    elements.remoteMiniTrigger.click(); await settle();
    return {texts, failed, again: attempts()};
  });
  const {languages} = JSON.parse(readFileSync(new URL('../static/i18n.json', import.meta.url), 'utf8'));
  assert.deepEqual(seen.texts, [languages.zh['remote.qrLoading'], languages.zh['remote.qrFailed']]);
  assert.deepEqual([seen.failed, seen.again], [[1, true], 2]);
});

for (const engine of [chromium, webkit]) test(`${engine.name()}: leaving fullscreen while the countdown fades out still starts the song`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, 'desktop');
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const overlay = ensurePlayerDelayOverlay(), settle = () => new Promise(resolve => setTimeout(resolve, localAdvanceOverlayFadeMs + 200));
    let started = 0;
    const count = seconds => { state.localAdvanceDelayStartAt = Date.now() - 1000; state.localAdvanceDelayDeadline = Date.now() + seconds * 1000; };
    count(0); setPlayerDelayOverlayVisible(overlay); await settle();
    hidePlayerDelayOverlay({onHidden: () => started++}); handleFullscreenChange(); await settle();
    const finished = [started, overlay.classList.contains('hidden')];
    // The next song's own countdown takes a fading one's place.
    count(0); setPlayerDelayOverlayVisible(overlay); await settle(); hidePlayerDelayOverlay({onHidden: () => started++});
    count(5); handleFullscreenChange(); await settle();
    return {finished, next: [started, overlay.classList.contains('hidden')]};
  });
  assert.deepEqual(seen, {finished: [1, true], next: [1, false]});
});

for (const engine of [chromium, webkit]) test(`${engine.name()}: letting go of the seek bar after the next song has started seeks nothing`, {skip, timeout: 90000}, async t => {
  for (const remote of [false, true]) {
    const {page} = await open(t, engine, 'desktop', {remote});
    const seen = await page.evaluate(remote => {
      state.eventSource?.close(); fetchState = async () => {};
      const range = document.getElementById(remote ? 'playback-sheet-seek' : 'presentation-host-progress'), sent = [];
      if (remote) { renderPlayerControls = () => {}; sendPlayerControl = async (action, seconds) => { sent.push([state.data.current_item.id, seconds]); }; }
      else handlePresentationHostControl = async (action, control) => { sent.push([state.data.current_item.id, Number(control.value)]); state.presentationHostProgressScrubbing = false; };
      const play = (id, generation) => { state.data = {...state.data, playback_generation: generation, current_item: {...state.data.current_item, id, item_incarnation_id: `${id}-1`, display_title: id}}; };
      const fire = (type, value) => { if (value !== undefined) range.value = String(value); range.dispatchEvent(type.startsWith('pointer') ? new PointerEvent(type, {bubbles: true, isPrimary: true, button: 0}) : new Event(type, {bubbles: true})); };
      const scrubbing = () => remote ? state.playbackSheetSeekScrubbing : state.presentationHostProgressScrubbing;
      range.disabled = false; range.max = '200'; range.classList.add('is-engaged');
      play('a', 1); fire('pointerdown'); fire('input', 40); play('b', 2); fire('input', 60);
      const dragged = scrubbing(); range.disabled = false; range.max = '200'; fire('change', 60);
      const crossed = [dragged, scrubbing(), sent.length];
      range.disabled = false; range.max = '200'; fire('pointerdown'); fire('input', 30); fire('change', 30);
      if (remote) return {crossed, own: sent};
      // Neither a cancelled drag nor a song that starts under the thumb holds the slider.
      const ended = [];
      fire('pointerdown'); fire('input', 50); fire('pointercancel'); ended.push(scrubbing()); fire('change', 50);
      fire('pointerdown'); fire('input', 50); play('c', 3); renderPresentationHostSurface(); ended.push(scrubbing());
      return {crossed, own: sent, ended};
    }, remote);
    assert.deepEqual(seen, {crossed: [false, false, 0], own: [['b', 30]], ...(remote ? {} : {ended: [false, false]})}, remote ? 'Remote' : 'Host');
  }
});

for (const engine of [chromium, webkit]) for (const remote of [false, true]) test(`${engine.name()} ${remote ? 'Remote' : 'Host'}: no key pressed during a drag hands it to the next song`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, 'desktop', {remote});
  // The shipped slider and its listeners, laid out where the pointer can reach it.
  const range = page.locator(remote ? '#playback-sheet-seek' : '#presentation-host-progress');
  await range.evaluate((range, remote) => {
    state.eventSource?.close(); fetchState = async () => {}; window.sent = [];
    if (remote) { renderPlayerControls = () => {}; sendPlayerControl = async () => { sent.push(state.data.current_item.id); }; }
    else { renderPresentationHostSurface = () => {}; handlePresentationHostControl = async () => { sent.push(state.data.current_item.id); state.presentationHostProgressScrubbing = false; }; }
    window.play = (id, generation) => { state.data = {...state.data, playback_generation: generation, current_item: {...state.data.current_item, id, item_incarnation_id: `${id}-1`, display_title: id}}; };
    for (let node = range.parentElement; node !== document.body; node = node.parentElement) { node.classList.remove('hidden'); node.hidden = node.inert = false; node.style.cssText += ';display:block!important;visibility:visible!important;opacity:1!important;transform:none!important;pointer-events:auto!important'; }
    range.style.cssText = 'position:fixed;left:100px;top:300px;width:400px;height:44px;z-index:2147483647;pointer-events:auto;opacity:1;visibility:visible';
    range.min = 0; range.max = 200; range.step = 1;
    // No fixture medium plays, so repainting would take the slider away.
    range.disabled = false;
    for (const [name, value] of [['disabled', false], ['max', '200']]) Object.defineProperty(range, name, {get: () => value, set() {}});
  }, remote);
  const box = await range.boundingBox(), at = share => [box.x + box.width * share, box.y + box.height / 2];
  const sent = () => page.evaluate(() => sent.splice(0));
  let generation = 0;
  const play = id => page.evaluate(([id, generation]) => play(id, generation), [id, generation += 1]);
  const grab = async () => {
    await range.evaluate(node => { node.classList.add('is-engaged'); node.value = 40; node.focus(); });
    await page.mouse.move(...at(.2)); await page.mouse.down(); await page.mouse.move(...at(.4), {steps: 3});
  };
  for (const key of ['Shift', 'Tab', 'ArrowRight']) {
    await play('a'); await grab(); await play('b');
    await page.keyboard.press(key); await page.mouse.move(...at(.7), {steps: 3}); await page.mouse.up();
    assert.deepEqual(await sent(), [], `${key} during the drag`);
  }
  await play('c'); await grab(); await page.keyboard.press('Shift'); await page.mouse.move(...at(.7), {steps: 3}); await page.mouse.up();
  assert.deepEqual(await sent(), ['c'], 'a drag within one song still seeks');
  // Released while the slider cannot take the pointer: the keyboard is not left waiting.
  await grab(); await play('d'); await range.evaluate(node => node.setAttribute('disabled', ''));
  await page.mouse.move(...at(.5)); await page.mouse.up(); await page.mouse.move(...at(.6));
  await range.evaluate(node => { node.removeAttribute('disabled'); node.focus(); }); await sent();
  for (const key of ['ArrowRight', 'ArrowLeft', 'End', 'Home', 'PageUp']) { await range.evaluate(node => { node.value = 100; }); await page.keyboard.press(key); }
  assert.deepEqual(await sent(), Array(5).fill('d'), 'keys alone seek the song that plays');
  await page.keyboard.down('ArrowRight'); await play('e'); await page.keyboard.down('ArrowRight'); await page.keyboard.up('ArrowRight');
  assert.deepEqual(await sent(), ['d'], 'a key held into the next song stops');
  await page.keyboard.press('ArrowRight');
  assert.deepEqual(await sent(), ['e']);
});

test('announcements wait until the picture leaves the window\'s own fullscreen', {skip, timeout: 60000}, async t => {
  const {page} = await open(t, chromium, 'desktop');
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const settle = () => new Promise(resolve => setTimeout(resolve, 150)), modal = document.getElementById('announcements-modal');
    state.data = {...state.data, capabilities: {...state.data.capabilities, announcements: true}};
    const item = {id: 'n', kind: 'notice', title: {zh: 'n'}, body_markdown: {zh: 'n'}, published_at: '2026-12-01T00:00:00Z'};
    let reply; apiPost = url => url.endsWith('/check') ? new Promise(resolve => { reply = () => resolve({available: true, items: [item], automatic_ids: ['n']}); }) : Promise.resolve({});
    // A new view, as at a start-up that finds the picture in fullscreen already.
    elements.playerPanel.classList.add('is-tauri-fullscreen');
    await new Promise(resolve => document.head.append(Object.assign(document.createElement('script'), {src: '/announcements.js?again', onload: resolve})));
    await settle(); reply?.(); await settle();
    const during = modal.classList.contains('hidden');
    elements.playerPanel.classList.remove('is-tauri-fullscreen'); handleFullscreenChange(); await settle(); reply?.(); await settle();
    const after = modal.classList.contains('hidden'); BilikaraAnnouncements.close();
    const button = document.getElementById('announcements-button'), manual = BilikaraAnnouncements.manual();
    await settle(); setLanguage('en'); reply(); await manual;
    return {during, after, label: [button.textContent, button.disabled]};
  });
  assert.deepEqual(seen, {during: true, after: false, label: ['Announcements', false]});
});

for (const engine of [chromium, webkit]) test(`${engine.name()}: playback survives a slow engine, a lost claim, a failed advance and a late reply`, {skip, timeout: 90000}, async t => {
  const {page} = await open(t, engine, 'desktop');
  const seen = await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const out = {};
    isCurrentHostPlaybackSession = session => Boolean(session) && state.hostPlaybackSession === session; shouldHoldCurrentItemForTransition = () => false; networkOutputOwnsPlayback = () => false;
    renderPresentationHostSurface = () => {}; publishPresentationPlaybackState = async () => {}; reportPlayerStatus = () => {}; renderPreparingHostPlaybackState = () => {};
    const media = () => ({dataset: {playerItemId: 'a'}, currentTime: 12, paused: true, ended: false});
    const program = {item_id: 'a', item_incarnation_id: 'a-1', artifact_set_id: 'set-1', selected_audio_variant_id: 'original'};
    const base = extra => ({video: media(), audio: media(), phase: 'binding', playbackGeneration: 1, playbackProgram: program, logicalPlayIntent: true, ...extra});

    // The countdown ended first: the engine was loaded paused and has to be told.
    const ready = intent => { let played = 0; const session = base({readyCommitCount: 0, native: {intentPlaying: () => intent, play: async () => { played++; }, pause: async () => {}}});
      state.hostPlaybackSession = session; commitNativeHostPlaybackReady(session); return played; };
    out.ready = [ready(false), ready(true)];

    // A connection that drops twice is asked again; a refusal is not. A song that an output holds is not given up.
    const later = window.setTimeout; window.setTimeout = (run, wait) => later(run, wait > 500 ? 1 : wait);
    const claim = async replies => { let asked = 0, loaded = 0, failed = 0;
      apiPost = async () => { const reply = replies[Math.min(asked++, replies.length - 1)]; if (reply instanceof Error) throw reply; return reply; };
      const retire = retireHostPlaybackSession; retireHostPlaybackSession = () => { failed++; };
      const session = base({mediaBackend: {program, load: () => { loaded++; return true; }, observe() {}}});
      state.hostPlaybackSession = session; beginHostPlaybackSessionOwnershipClaim(session);
      await new Promise(resolve => later(resolve, 80)); retireHostPlaybackSession = retire; return [asked, loaded, failed]; };
    out.claim = {lost: await claim([new TypeError('x'), new TypeError('x'), {claimed: true}]), gone: await claim([new TypeError('x')]),
      refused: await claim([Object.assign(new Error('x'), {status: 409})]), taken: await claim([{claimed: false}]),
      output: await claim([{claimed: false, output: true}])};
    window.setTimeout = later;

    // The song stayed because Next failed: its next end advances again.
    const end = async advanced => { const session = base({readyCommitted: true, native: {}}); handleLocalPlaybackEnded = async () => advanced;
      Object.assign(state, {hostPlaybackSession: session, localShouldBePlaying: true, localPlaybackEndHandled: false});
      await handleNativePlaybackEnded(session); return state.localPlaybackEndHandled; };
    out.end = [await end(false), await end(true)];

    // Paused and moved while the track switch waited for its reply.
    const switched = extra => { const session = base({readyCommitted: true, phase: 'playing', logicalPlayIntent: false}); state.hostPlaybackSession = session;
      state.pendingPlaybackRestore = {itemId: 'a', itemIncarnationId: 'a-1', variantId: 'backing', currentTime: 60, wasPlaying: true, ...extra};
      captureLocalPlayerPreferences = () => {}; captureHostPlaybackRestoreForReplacement(session, {...program, artifact_set_id: 'set-2', selected_audio_variant_id: 'backing'}, {id: 'a'});
      const {currentTime, wasPlaying} = state.pendingPlaybackRestore; state.pendingPlaybackRestore = null; return [currentTime, wasPlaying]; };
    out.switched = [switched({untilReplaced: true}), switched({})];

    // A readiness that came after its deadline runs the periodic sync again.
    const late = base({readyCommitCount: 0, mediaBackend: {program, observe() {}}, startSyncTimer: () => { out.late = true; }}); state.hostPlaybackSession = late;
    splitPlaybackPairCanStartAutomatically = isActiveSplitPlayer = () => true; commitHostPlaybackSessionReadyPaused(late, late.video, late.audio, {applyIntent: false});
    return out;
  });
  assert.deepEqual(seen, {ready: [1, 0], claim: {lost: [3, 1, 0], gone: [3, 0, 1], refused: [1, 0, 1], taken: [1, 0, 1], output: [1, 0, 0]}, end: [false, true],
    switched: [[12, false], [60, true]], late: true});
});

for (const engine of [chromium, webkit]) test(`${engine.name()}: a key step counts from the key on screen while the last one is being saved`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, 'desktop');
  assert.deepEqual(await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    const keys = []; queueLocalPlayerSettingsWrite = (url, body) => { keys.push(body.key_shift); return new Promise(() => {}); };
    for (const button of [elements.keyShiftIncButton, elements.keyShiftDecButton]) {
      button.disabled = false; button.dispatchEvent(new MouseEvent('click')); await new Promise(resolve => setTimeout(resolve, 20));
    }
    return keys;
  }), [1, 0]);
});

for (const engine of [chromium, webkit]) test(`${engine.name()}: a Remote mute carries the volume step before it`, {skip, timeout: 60000}, async t => {
  const {page} = await open(t, engine, 'desktop', {remote: true});
  assert.deepEqual(await page.evaluate(async () => {
    state.eventSource?.close(); fetchState = async () => {}; pollHostState = async () => {};
    state.data = {...state.data, playback_mode: 'local', current_item: {id: 'a', item_incarnation_id: 'a-1'}};
    const sent = []; apiPost = async (url, body) => { sent.push(body); throw new Error('x'); };
    setRemoteVolumeSettings({volumePercent: 55}, {debounce: true}); await setRemoteVolumeSettings({isMuted: true});
    await new Promise(resolve => setTimeout(resolve, 250));
    return sent;
  }), [{is_muted: true, volume_percent: 55, expected_item_incarnation_id: 'a-1'}]);
});
