import assert from 'node:assert/strict';
import test from 'node:test';
import {createRequire} from 'node:module';
const {available, classify, stopAndEnter} = createRequire(import.meta.url)('../static/android-remote-mode.js');

test('only native Android standard mode with a callable bridge offers the switch', () => {
  const android = {nativeHost:'true', hostPlatform:'android'}, bridge = {postMessage(){}};
  assert.ok(available(android, bridge, 'Chrome/111.0'));
  for (const change of [{hostPlatform:'desktop'}, {hostPlatform:'ios'}, {nativeHost:'false'}, {webviewMode:'legacy'}, {legacyEngine:'83'}]) {
    assert.equal(available({...android,...change}, bridge, ''), false);
  }
  assert.equal(available(android, undefined, ''), false);
  assert.equal(available(android, bridge, 'Chrome/83.0'), false);
});

test('QR admission uses the literal IPv4, port and path before URL normalization', () => {
  for (const ip of ['10.0.0.1','172.16.0.1','172.31.255.1','192.168.0.1','169.254.1.1','100.64.0.1','100.127.1.1']) {
    for (const path of ['/remote','/remote/','/remote.html']) {
      assert.deepEqual(classify('http://'+ip+':80'+path), {kind:'lan',target:'http://'+ip+':80/remote'});
    }
  }
  const target = 'http://10.2.3.4:8000/remote';
  assert.equal(classify(target, ['http://10.2.3.4:1234/remote']).kind, 'self');
  assert.equal(classify('http://127.0.0.1:9/remote').kind, 'self');
  for (const raw of ['https://wx.chunk.cn/projection/login', 'http://10.2.3.4/remote',
    target+'?',target+'#',target+'\n',target+'/../remote',target.replace('8000','65536'),
    target.replace('8000','0'),target.replace('http:','https:'),target.replace('10.2','010.2'),
    ...['8.8.8.8','100.128.0.1','172.32.1.1','10.256.3.1','host','[::1]','user@10.2.3.4','0x0a020304'].map(ip=>target.replace('10.2.3.4',ip))]) {
    assert.equal(classify(raw).kind,'invalid',raw);
  }
  const room = 'https://rtc.kevinx96.icu/remote.html#room='+'a'.repeat(27)+'&join='+'b'.repeat(43)+'&expires=100';
  const canonical = room.replace('/remote.html#','/remote#');
  for (const invitation of [room, canonical]) {
    assert.deepEqual(classify(invitation, [], 99), {kind:'public',target:canonical});
    assert.equal(classify(invitation, [], 100).kind,'expired');
    for (const path of ['/remote/', '/remote.html/', '/remote?', '/remote.html?x=1', '/other', '/%72emote', '/x/../remote']) {
      assert.equal(classify(canonical.replace('/remote#',path+'#'), [], 99).kind,'invalid',path);
    }
  }
  assert.deepEqual(classify(room, [], 100), {kind:'expired'});
  assert.equal(classify(room.replace('.icu/', '.icu.other/')).kind,'invalid');
  for (const raw of [room.replace('https:', 'http:'), room.replace('rtc.', 'user@rtc.'),
    room.replace('.icu/', '.icu:443/'), room.replace('html#','html?#'),room.replace('#room=', '#other='),
    room.replace('&join=', '&join=x'), room.replace('=100','=0100'),room.replace('=100','=9007199254740992'),
    room+'\u0000', room+'\n',room+'&room=x',room+'x'.repeat(512)]) assert.equal(classify(raw).kind,'invalid');
});

function fixture(fail) {
  const calls = [];
  const cast = {owns_playback:true,is_paused:false,phase:'active',busy:false,connected:true,operation_id:3};
  const snapshot = {cast, state_epoch:'epoch', current_item:{id:'song'}, playback_generation:3};
  let disconnecting = false;
  const ports = {
    read:async path=>{
      if (path !== '/api/cast/report') return structuredClone(snapshot);
      const stages = disconnecting && fail !== 'missing revoke' ? [
        {sequence:7,stage:'Stop',outcome:fail==='receiver stop'?'failed':'ok'},
        {sequence:8,stage:'purek_revoke',outcome:fail==='revoke'?'failed':'ok'},
      ] : [];
      return {diagnostics:{cast:{stages,dropped_stages:0},cast_self_test:{metadata:{started_at:'session',target_kind:'purek'}}}};
    },
    post:async(path, body)=>{
      calls.push(path);
      if (fail === path) throw Error('HTTP');
      if (path === '/api/player/control') {
        assert.deepEqual(body, {action:'pause',item_id:'song',playback_generation:3});
        cast.is_paused = true;
      } else {
        disconnecting = true;
        Object.assign(cast,{phase:'recovering',busy:true,operation_id:cast.operation_id+1});
        return {accepted:true,operation_id:cast.operation_id};
      }
    },
    wait:async()=>{
      assert.ok(disconnecting);
      calls.push('terminal');
      Object.assign(cast,{phase:'idle',busy:false,owns_playback:false,connected:false,error_code:fail==='terminal'?'cast_failed':null});
    },
    localPlaying:()=>false,
    stopRoom:async()=>{calls.push('DELETE');if(fail==='DELETE')throw Error('HTTP 503');},
    enter:async(target,id)=>{calls.push('enter');assert.equal(id,'song');},
  };
  return {ports,calls,snapshot,reconnect() {
    fail = null;
    disconnecting = false;
    Object.assign(cast,{phase:'active',connected:true,operation_id:cast.operation_id+1});
  }};
}

test('Host waits for explicit pause and exact cast completion before closing the room and entering Remote', async () => {
  const {ports,calls} = fixture();
  await stopAndEnter('target',ports);
  assert.deepEqual(calls,['/api/player/control','/api/cast/disconnect','terminal','DELETE','enter']);
});

for (const fail of ['/api/player/control','/api/cast/disconnect','terminal','DELETE']) test('cleanup aborts at '+fail, async()=>{
  const {ports,calls} = fixture(fail);
  await assert.rejects(stopAndEnter('target',ports));
  assert.equal(calls.at(-1),fail);
});

for (const fail of ['receiver stop','revoke','missing revoke']) test('idle with '+fail+' does not authorize shutdown',async()=>{
  const {ports,calls} = fixture(fail);
  ports.release = {};
  await assert.rejects(stopAndEnter('target',ports));
  assert.equal(calls.at(-1),'terminal');
  await assert.rejects(stopAndEnter('target',ports));
  assert.ok(!calls.includes('DELETE') && !calls.includes('enter'));
});

test('a receiver receipt override is bound to one idle operation and still requires room deletion',async()=>{
  for (const change of ['none','different operation','room failure','local cast failure','new receiver']) {
    const {ports,calls,snapshot} = fixture('revoke');
    ports.release = {};
    await assert.rejects(stopAndEnter('target',ports), error => {
      assert.equal(error.message,'revoke');
      ports.approvedReceipt = error.receipt;
      return true;
    });
    if (change === 'different operation') snapshot.cast.operation_id++;
    if (change === 'room failure') ports.stopRoom = async()=>{throw Error('offline');};
    if (change === 'local cast failure') {
      snapshot.cast.error_code = 'worker_failed';
      ports.post = async()=>{throw Error('failed');};
    }
    if (change === 'new receiver') Object.assign(snapshot.cast,{phase:'active',connected:true});
    if (change === 'none') {
      await stopAndEnter('target',ports);
      assert.deepEqual(calls.slice(-2),['DELETE','enter']);
    } else {
      await assert.rejects(stopAndEnter('target',ports));
      assert.ok(!calls.includes('enter'));
    }
  }
});

test('a normal retry after reconnect accepts fresh release evidence even if the trace fills', async()=>{
  const {ports,calls,reconnect} = fixture('revoke');
  ports.release = {};
  await assert.rejects(stopAndEnter('target',ports), /revoke/);
  reconnect();
  const read = ports.read;
  ports.read = async path => {
    const response = await read(path);
    if (path === '/api/cast/report' && response.diagnostics.cast.stages.length) {
      const cast = response.diagnostics.cast;
      cast.dropped_stages++;
    }
    return response;
  };
  await stopAndEnter('target',ports);
  assert.equal(calls.at(-1),'enter');
});

test('cast timeout aborts before closing the public room',async()=>{
  const {ports,calls} = fixture();
  let elapsed = 0;
  ports.now = ()=>elapsed;
  ports.wait = async()=>{elapsed += 20000;};
  await assert.rejects(stopAndEnter('target',ports),/cast/);
  assert.equal(calls.at(-1),'/api/cast/disconnect');
});

test('a replacement program during cleanup keeps the Host running',async()=>{
  const {ports,calls,snapshot} = fixture();
  ports.stopRoom = async()=>{snapshot.playback_generation++;};
  await assert.rejects(stopAndEnter('target',ports));
  assert.ok(!calls.includes('enter'));
});

test('handoff carries the final confirmed position of the paused song', async () => {
  const run = async change => {
    const {ports,snapshot} = fixture();
    Object.assign(snapshot, {
      current_item:{id:'song', item_incarnation_id:'i-song-1'},
      playback_program:{selected_audio_variant_id:'p1_original'},
      player_status:{item_id:'song', playback_generation:3, current_time:83.25},
    }, change);
    let handoff;
    ports.enter = async (...args) => { handoff = args; };
    await stopAndEnter('target', ports);
    return handoff;
  };
  // The incarnation is process-local: a restarted checkpoint renames it, so the
  // hint carries the stable queue item and its audio variant instead.
  assert.deepEqual(await run({}), ['target','song',
    {itemId:'song', variantId:'p1_original', currentTime:83.25}]);
  // A status from another song or program is not this song's position.
  for (const status of [{item_id:'other', playback_generation:3, current_time:9}, {item_id:'song', playback_generation:2, current_time:9},
    {item_id:'song', playback_generation:3, current_time:-1}, null]) {
    assert.equal((await run({player_status:status}))[2].currentTime, null);
  }
  // Before Rust observes the program, this page's position of the same item,
  // generation and variant is carried; a Rust status still takes precedence.
  const local = {itemId:'song', playbackGeneration:3, variantId:'p1_original', currentTime:0.5};
  const withLocal = async (change, position) => {
    const {ports,snapshot} = fixture();
    Object.assign(snapshot, {current_item:{id:'song'}, playback_program:{selected_audio_variant_id:'p1_original'},
      player_status:null}, change);
    let handoff;
    ports.enter = async (...args) => { handoff = args; };
    ports.localPosition = () => position;
    await stopAndEnter('target', ports);
    return handoff[2];
  };
  assert.deepEqual(await withLocal({}, local), {itemId:'song', variantId:'p1_original', currentTime:0.5});
  assert.equal((await withLocal({player_status:{item_id:'song', playback_generation:3, current_time:83.25}}, local)).currentTime, 83.25);
  for (const position of [null, {...local, itemId:'other'}, {...local, playbackGeneration:2}, {...local, variantId:'p2'},
    {...local, currentTime:-1}, {...local, currentTime:'0.5'}, {...local, currentTime:null}]) {
    assert.equal((await withLocal({}, position)).currentTime, null, JSON.stringify(position));
  }
  // A reopened checkpoint whose cache is still pending has no selected variant:
  // carry the active return's unclaimed hint for the same item instead.
  const carried = {itemId:'song', variantId:'p1_original', currentTime:0.5};
  const withCarried = async (change, hint) => {
    const {ports,snapshot} = fixture();
    Object.assign(snapshot, {current_item:{id:'song'}, playback_program:null, player_status:null}, change);
    let handoff;
    ports.enter = async (...args) => { handoff = args; };
    ports.pendingReturn = () => hint;
    await stopAndEnter('target', ports);
    return handoff[2];
  };
  assert.deepEqual(await withCarried({}, carried), carried);
  assert.deepEqual(await withCarried({playback_program:{selected_audio_variant_id:''}}, carried), carried);
  for (const hint of [null, {...carried, itemId:'other'}, {...carried, variantId:''}, {...carried, currentTime:-1}]) {
    assert.equal(await withCarried({}, hint), undefined, JSON.stringify(hint));
  }
  // A known variant must match the carried one; a Rust status still wins.
  assert.equal((await withCarried({playback_program:{selected_audio_variant_id:'p2_instrumental'}}, carried)).currentTime, null);
  assert.deepEqual(await withCarried({playback_program:{selected_audio_variant_id:'p1_original'}}, carried), carried);
  assert.equal((await withCarried({playback_program:{selected_audio_variant_id:'p1_original'},
    player_status:{item_id:'song', playback_generation:3, current_time:9}}, carried)).currentTime, 9);
  // Without the program's audio variant the restart cannot be matched: no hint.
  assert.equal((await run({playback_program:null}))[2], undefined);
  assert.equal((await run({playback_program:{selected_audio_variant_id:''}}))[2], undefined);
});

function appFunction(source, name, end) {
  const start = source.indexOf(`function ${name}(`);
  assert.ok(start >= 0, name);
  return source.slice(start, source.indexOf(end, start));
}

test('a returning Host restores only its own paused song, never playing', async () => {
  const {readFileSync} = await import('node:fs');
  const source = readFileSync(new URL('../static/app.js', import.meta.url), 'utf8');
  const restore = new Function(`${appFunction(source, 'remoteModeReturnRestore', 'async function readRemoteModeStartup')}; return remoteModeReturnRestore;`)();
  const resume = {itemId:'song', variantId:'p1_original', currentTime:83.25};
  const returning = {returnId:'r', pausedItem:'song', resume};
  assert.deepEqual(restore(returning), {...resume, wasPlaying:false, remoteReturn:true});
  assert.deepEqual(restore({...returning, resume:{...resume, currentTime:null}}), {...resume, currentTime:0, wasPlaying:false, remoteReturn:true});
  for (const invalid of [null, {...returning, returnId:null}, {...returning, pausedItem:''}, {...returning, resume:{...resume, itemId:'other'}},
    {...returning, resume:{...resume, variantId:''}}, {...returning, resume:{...resume, variantId:7}},
    {...returning, resume:{...resume, currentTime:-1}}, {...returning, resume:{...resume, currentTime:'x'}}, {...returning, resume:null}]) {
    assert.equal(restore(invalid), null, JSON.stringify(invalid));
  }
});

test('a return restore claims the restarted program by queue item and variant, never by old incarnation', async () => {
  const {readFileSync} = await import('node:fs');
  const source = readFileSync(new URL('../static/app.js', import.meta.url), 'utf8');
  const state = {};
  const claim = new Function('state', `${appFunction(source, 'claimPendingHostPlaybackRestore', 'function mountHostPlaybackSessionElements')}; return claimPendingHostPlaybackRestore;`)(state);
  const item = {id:'song', item_incarnation_id:'i-B-1'};
  const session = {playbackProgram:{item_id:'song', item_incarnation_id:'i-B-1', selected_audio_variant_id:'p1_original'}};
  const pending = {itemId:'song', variantId:'p1_original', currentTime:83.25, wasPlaying:false, remoteReturn:true};
  state.pendingPlaybackRestore = {...pending};
  assert.deepEqual(claim(session, item), {...pending, itemIncarnationId:'i-B-1'});
  assert.equal(state.pendingPlaybackRestore, null);
  // Another current song, an unaccepted program or another variant drops it.
  for (const [label, nextSession, nextItem] of [
    ['other item', session, {id:'other', item_incarnation_id:'i-B-1'}],
    ['program for another item', {playbackProgram:{...session.playbackProgram, item_id:'other'}}, item],
    ['program for another incarnation', {playbackProgram:{...session.playbackProgram, item_incarnation_id:'i-B-0'}}, item],
    ['other variant', {playbackProgram:{...session.playbackProgram, selected_audio_variant_id:'p2_instrumental'}}, item],
  ]) {
    state.pendingPlaybackRestore = {...pending};
    assert.equal(claim(nextSession, nextItem), null, label);
    assert.equal(state.pendingPlaybackRestore, null, label);
  }
  // Ordinary same-process restores still require their exact incarnation.
  state.pendingPlaybackRestore = {itemId:'song', itemIncarnationId:'i-A-1', variantId:'p1_original', currentTime:5, wasPlaying:true};
  assert.equal(claim(session, item), null);
  assert.equal(state.pendingPlaybackRestore, null);
});

test('a gesture-free paused recovery never commits a play intent that arrived during its restore', async () => {
  const {readFileSync} = await import('node:fs');
  const source = readFileSync(new URL('../static/app.js', import.meta.url), 'utf8');
  const calls = [];
  const deps = {
    state: {}, isActiveSplitPlayer: () => true, splitPlaybackPairCanStartAutomatically: () => true,
    clearLocalPlayerSyncTimer: () => calls.push('clear-sync'), clearSplitPlaybackStartupWatchdog: () => {},
    setHostPlaybackSessionPhase: (session, phase) => { session.phase = phase; },
    updateSplitPlaybackStartOverlay: () => calls.push('gesture-overlay'), syncTauriMediaSessionState: () => {},
    publishPresentationPlaybackState: () => Promise.resolve(), frontendPlaybackMode: () => 'local',
    applyInitialHostPlaybackIntent: session => calls.push(session.logicalPlayIntent ? 'start' : 'hold-paused'),
    applyRemotePlayerControl: () => calls.push('control'),
  };
  const commit = new Function(...Object.keys(deps), `${appFunction(source, 'commitHostPlaybackSessionReadyPaused',
    'function failHostPlaybackCandidate')}; return commitHostPlaybackSessionReadyPaused;`)(...Object.values(deps));
  const media = {paused: true, dataset: {}};
  const run = intent => {
    calls.length = 0;
    const session = {phase:'binding', readyCommitted:false, seekSettling:false, pausedReadinessRecovery:true,
      logicalPlayIntent:intent, readyCommitCount:0};
    deps.state.hostPlaybackSession = session;
    deps.state.localShouldBePlaying = intent;
    return {committed: commit(session, media, media), session};
  };
  // Still held paused: commit paused and report through the ordinary paused intent.
  const held = run(false);
  assert.equal(held.committed, true);
  assert.equal(held.session.phase, 'ready-paused');
  assert.deepEqual(calls, ['hold-paused']);
  assert.equal(held.session.pausedReadinessRecovery, false);
  // A play intent arrived during the restore: no start, back to the gesture path.
  const played = run(true);
  assert.equal(played.committed, false);
  assert.equal(played.session.readyCommitted, false);
  assert.equal(played.session.phase, 'failed');
  assert.equal(played.session.failureStage, 'media-readiness');
  assert.deepEqual(calls, ['clear-sync', 'gesture-overlay']);
});

test('all WebView page and worker scripts parse unchanged for the Android WebView 83 baseline', async () => {
  const {transformSync} = await import('esbuild');
  const {readFileSync, readdirSync} = await import('node:fs');
  const root = new URL('../static/', import.meta.url);
  // Scan the whole static tree, including scripts not directly referenced by
  // HTML, so new pages, dynamic imports and workers cannot silently escape.
  // Runtime edges: native-output.js -> vendor/hls/hls.light.min.js;
  // pitch-player.js -> SignalsmithStretch83.js (import AND AudioWorklet);
  // ktv-scanner.js -> itself (Worker and nested Worker) -> qr-decoder.js,
  // zxing-reader.js.
  // The modern Signalsmith source is not loaded on 83: pitch-player selects
  // its generated *83.js variant. android_webview83.test.mjs checks that
  // artifact against build_webview83.mjs. compat83/ contains generated CSS,
  // also checked there; any future JS in that directory is scanned here.
  const scripts = readdirSync(root, {recursive:true})
    .map(name => name.replaceAll('\\', '/'))
    .filter(name => name.endsWith('.js') && name !== 'vendor/signalsmith-stretch/SignalsmithStretch.js')
    .sort();
  const covered = new Set(scripts);
  for (const page of readdirSync(root).filter(name => name.endsWith('.html'))) {
    const html = readFileSync(new URL(page, root), 'utf8');
    for (const [, src] of html.matchAll(/<script\b[^>]*\bsrc=["']([^"']+)["']/gi)) {
      const name = new URL(src, 'http://webview.local/').pathname.slice(1);
      assert.ok(covered.has(name), `${page} loads unchecked script ${src}`);
    }
  }
  for (const name of ['ktv-scanner.js', 'qr-decoder.js', 'zxing-reader.js', 'vendor/hls/hls.light.min.js',
    'vendor/signalsmith-stretch/SignalsmithStretch83.js']) {
    assert.ok(covered.has(name), `missing dynamic/worker script ${name}`);
  }
  // The same check as the KTV scanner scripts: esbuild lowers syntax newer than
  // its target, so identical output means Chromium 83 parses the file as is.
  // Optional chaining is declared supported: Chromium 80+ parses it and the
  // shared Host already relies on it, while esbuild lowers it below Chrome 91.
  // A logical assignment such as `||=` (Chrome 85) fails the whole script.
  const options = target => ({loader:'js', target, supported:{'optional-chain':true}});
  const incompatible = [];
  for (const name of scripts) {
    const code = readFileSync(new URL(name, root), 'utf8');
    if (transformSync(code, options('chrome83')).code !== transformSync(code, options('esnext')).code) {
      incompatible.push(name);
    }
  }
  assert.deepEqual(incompatible, [], 'Scripts using syntax newer than Chromium 83');
});

test('a device search after an unconfirmed release still leaves a way into Remote', async () => {
  // The report could not be read; searching for TVs then moved the operation on.
  const searched = fixture();
  searched.ports.release = {};
  const read = searched.ports.read;
  let offline = false;
  searched.ports.read = async path => {
    if (offline && path === '/api/cast/report') throw Error('offline');
    const value = await read(path);
    if (path === '/api/cast/report') offline = true;
    return value;
  };
  await assert.rejects(stopAndEnter('target', searched.ports), /report/);
  offline = false;
  searched.ports.read = read;
  searched.snapshot.cast.operation_id++;
  await stopAndEnter('target', searched.ports);
  assert.equal(searched.calls.at(-1), 'enter');

  // A release that really failed asks again for the new operation, and that answer counts.
  const failed = fixture('revoke');
  failed.ports.release = {};
  let receipt;
  await assert.rejects(stopAndEnter('target', failed.ports), error => { receipt = error.receipt; return true; });
  failed.snapshot.cast.operation_id++;
  failed.ports.approvedReceipt = receipt;
  await assert.rejects(stopAndEnter('target', failed.ports), error => {
    assert.equal(error.message, 'revoke');
    assert.notEqual(error.receipt, receipt);
    failed.ports.approvedReceipt = error.receipt;
    return true;
  });
  await stopAndEnter('target', failed.ports);
  assert.equal(failed.calls.at(-1), 'enter');
});
