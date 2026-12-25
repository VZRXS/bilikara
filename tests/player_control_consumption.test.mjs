import {hostOutputGuards} from './frontend_contract_support.mjs';
// Actual production consumer with held/rejected ACKs; no backend policy mirror.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { runInNewContext } from 'node:vm';
import { setImmediate as microtaskTurn } from 'node:timers/promises';
import test from 'node:test';
import { root } from './desktop_construction_support.mjs';

test('status acknowledges only settled controls, even if playback looks unchanged', () => {
  const source = readFileSync(path.join(root, 'static/app.js'), 'utf8');
  const start = source.indexOf('function reportPlayerStatus(');
  const end = source.indexOf('function reportPlayerStatusHeartbeat(', start);
  const state = { data: {}, lastAppliedPlayerControlSeq: 0 };
  const session = { playbackGeneration: 3 };
  const sent = [];
  const report = runInNewContext(source.slice(start, end) + ';reportPlayerStatus;', {
    state, window: {}, networkOutputOwnsPlayback: () => false, usesIosApplicationTransport: () => true,
    observedHostPlayerStatus: () => ({
      observed_phase: 'paused', is_paused: true, play_intent: false, current_time: 40, duration: 120,
    }),
    syncTauriMediaSessionState() {}, publishPresentationPlaybackState: async () => {},
    nextHostPlayerStatusSequence: () => sent.length + 1,
    sendHostPlayerStatus: (_, payload) => sent.push(payload),
  });
  const sample = () => report('song', {}, session);
  assert.equal(sample(), true);
  state.lastAppliedPlayerControlSeq = 7;
  session.seekSettling = true;
  assert.equal(sample(), true);
  session.seekSettling = false;
  assert.equal(sample(), true);
  assert.equal(sample(), false);
  state.lastAppliedPlayerControlSeq = 8;
  assert.equal(sample(), true);
  assert.deepEqual(sent.map(s => s.last_applied_control_seq), [0, null, 7, 8]);
  assert.deepEqual(sent.map(s => s.play_intent_control_seq), [0, 7, 7, 8]);
});

// The production path of a Remote command: consumption, intent, report and ACK.
function commandPage(engine, { playing, settling = false }) {
  const source = readFileSync(path.join(root, 'static/app.js'), 'utf8');
  const slice = (from, to) => source.slice(source.indexOf(from), source.indexOf(to, source.indexOf(from)));
  const posts = [], calls = [], media = { currentTime: 20, duration: 90, paused: !playing, dataset: { playerItemId: 'song' }, pause() { this.paused = true; } };
  const video = { ...media, bilikaraNative: engine === 'native' }, audio = { ...media };
  const session = { playbackGeneration: 3, video, audio, readyCommitted: true, seekSettling: settling, statusSequence: 0,
    ownershipClaimed: true,
    logicalPlayIntent: playing, phase: playing ? 'playing' : 'paused',
    native: engine === 'native' ? { pause: async () => { calls.push('pause'); }, play: async () => { calls.push('play'); },
      seek: async (time, play) => { calls.push(['seek', time, play]); return true; }, position: () => 20, ended: () => false } : null };
  const state = { data: { playback_generation: 3, current_item: { id: 'song' } }, hostPlaybackSession: session,
    lastAppliedPlayerControlSeq: 6, localShouldBePlaying: playing, localPlaybackStartState: 'established' };
  const nothing = () => {};
  const { apply, setIntent, seekNative } = runInNewContext(hostOutputGuards()
    + slice('// A handback queues a seek', 'function requestSplitPlaybackStartFromUserGesture(')
    + slice('function setSplitPlaybackIntent(', 'function tauriWebKitMediaSession(')
    + slice('function setNativePlaybackIntent(', '// A non-fatal stall')
    + slice('function applyRemotePlayerControl(', 'function reportPlayerStatusHeartbeat(')
    + ';({apply: applyRemotePlayerControl, setIntent: setSplitPlaybackIntent, seekNative: beginNativePlayerSeek});', {
    state, window: {}, elements: { playerFrame: { querySelector: s => s === 'video' ? video : audio } }, playerStatusMaxSeconds: 1e6,
    apiPost: async (route, body) => { posts.push([route.split('/').at(-1), body]); },
    activeLocalPlayerElements: () => ({ video, audio }), usesIosApplicationTransport: () => true,
    isCurrentHostPlaybackSession: s => s === session, isActiveSplitPlayer: () => true, isTauriWebKitRuntime: () => false,
    holdLocalPlaybackForNetworkOutput: () => false, splitPlaybackPairNeedsStart: () => false,
    shouldHoldCurrentItemForTransition: () => false, isSplitPlayerSeekSettling: () => session.seekSettling,
    hostPlaybackSessionObservedPlaying: () => !video.paused, setHostPlaybackSessionPhase: (s, phase) => { s.phase = phase; },
    publishPresentationPlaybackState: async () => {}, currentAvOffsetSeconds: () => 0,
    clearSplitAudioClockRecovery: nothing, reportSplitStartupDiagnostic: nothing, clearSplitPlaybackStartupWatchdog: nothing,
    updateSplitPlaybackStartOverlay: nothing, syncTauriMediaSessionState: nothing, showPresentationOperationFeedback: nothing,
    beginSplitPlayerSeek: (_video, _audio, options) => session.readyCommitted && seekNative(session, options),
    startSplitPlaybackPair: nothing, syncSplitPlayer: nothing, recordPlaybackTrace: nothing, maybeShowRatingPromptForProgress: nothing,
  });
  const consume = command => {
    state.data.player_control_command = { item_id: 'song', playback_generation: 3, ...command };
    apply(state.data.player_control_command, { id: 'song' }, 'local');
  };
  return { posts, calls, session, consume, setIntent: (play, options) => setIntent(video, audio, play, options) };
}

for (const engine of ['web', 'native']) for (const playing of [true, false]) for (const settling of [false, true]) {
  test(`${engine}: a toggle from ${playing ? 'play' : 'pause'}${settling ? ' in an unsettled seek' : ''} is named by every report`, async () => {
    const page = commandPage(engine, { playing, settling });
    page.consume({ seq: 7, action: 'toggle-play' });
    for (let turn = 0; turn < 5; turn += 1) await microtaskTurn();
    assert.equal(page.session.logicalPlayIntent, !playing);
    assert.deepEqual(page.posts.filter(([route]) => route === 'control-ack').map(([, body]) => body.seq), [7]);
    const reports = page.posts.filter(([route]) => route === 'status').map(([, body]) => body);
    // A pause tells the Host at once, before the page counts the command.
    if (playing) assert.equal(page.posts[0][0], 'status');
    if (playing || !settling) assert.ok(reports.length > 0);
    for (const report of reports) {
      assert.equal(report.play_intent, !playing);
      assert.equal(report.play_intent_control_seq, 7);
      assert.equal(report.last_applied_control_seq, settling ? null : 7);
    }
  });
}

for (const returned of ['play', 'pause']) for (const chosen of [null, 'play', 'pause']) {
  test(`native: a returned ${returned} and the user's ${chosen ?? 'silence'} while the song loads`, async () => {
    const page = commandPage('native', { playing: true });
    page.session.readyCommitted = false;
    const seek = { seq: 7, action: 'seek-absolute', target_seconds: 40, play_intent: returned === 'play' };
    page.consume(seek);
    if (chosen) page.setIntent(chosen === 'play', { userGesture: true });
    for (let turn = 0; turn < 5; turn += 1) await microtaskTurn();
    const intents = page.posts.filter(([route]) => route === 'status').map(([, body]) => body);
    assert.deepEqual(intents.map(r => [r.intent_only, r.play_intent, r.play_intent_control_seq]),
      chosen ? [[true, chosen === 'play', 8]] : []);
    page.session.readyCommitted = true;
    page.consume(seek);
    for (let turn = 0; turn < 5; turn += 1) await microtaskTurn();
    page.calls.length = 0;
    page.consume({ seq: 8, action: returned });
    for (let turn = 0; turn < 5; turn += 1) await microtaskTurn();
    const plays = (chosen ?? returned) === 'play';
    assert.equal(page.session.logicalPlayIntent, plays);
    assert.deepEqual(page.calls, chosen ? [] : [returned], 'the repeated state must not undo the choice');
    assert.deepEqual(page.posts.filter(([route]) => route === 'control-ack').map(([, body]) => body.seq), [7, 8]);
    // A later Remote command counts as usual.
    page.consume({ seq: 9, action: plays ? 'pause' : 'play' });
    assert.equal(page.session.logicalPlayIntent, !plays);
  });
}

test('native: the play event of a start by the page itself does not replace a returned pause', async () => {
  const page = commandPage('native', { playing: false });
  page.session.readyCommitted = false;
  const seek = { seq: 7, action: 'seek-absolute', target_seconds: 40, play_intent: false };
  page.consume(seek);
  page.setIntent(true, { source: 'native-video-play-intent', userGesture: true });
  page.session.readyCommitted = true;
  page.consume(seek);
  page.consume({ seq: 8, action: 'pause' });
  assert.equal(page.session.logicalPlayIntent, false);
  assert.deepEqual(page.calls, [['seek', 40, false], 'pause']);
});

for (const [playing, wanted] of [[true, false], [false, true]]) {
  test(`native: a loading song reports a toggle to ${wanted ? 'play' : 'pause'} with its own number`, async () => {
    const page = commandPage('native', { playing });
    page.session.readyCommitted = false;
    page.consume({ seq: 7, action: 'toggle-play' });
    for (let turn = 0; turn < 5; turn += 1) await microtaskTurn();
    const [route, report] = page.posts[0];
    assert.equal(route, 'status');
    assert.deepEqual([report.intent_only, report.play_intent, report.play_intent_control_seq], [true, wanted, 7]);
  });
}

test('an iOS ACK prompts a settled report even without a playing heartbeat', async () => {
  const source = readFileSync(path.join(root, 'static/app.js'), 'utf8');
  const start = source.indexOf('async function ackRemotePlayerControl(');
  const end = source.indexOf('function observedHostPlayerStatus(', start);
  const session = { readyCommitted: true, video: { dataset: { playerItemId: 'song' } } };
  const state = { data: {}, hostPlaybackSession: session };
  let ios = false;
  const reports = [];
  const ack = runInNewContext(source.slice(start, end) + ';ackRemotePlayerControl;', {
    state, apiPost: async () => {}, usesIosApplicationTransport: () => ios,
    reportPlayerStatus: item => reports.push(item),
  });
  await ack(1);
  assert.deepEqual(reports, []);
  ios = true;
  session.seekSettling = true;
  await ack(2);
  assert.deepEqual(reports, []);
  session.seekSettling = false;
  await ack(3);
  assert.deepEqual(reports, ['song']);
});

test('a current command waits for its session and media mount before being acknowledged',async()=>{
  const source=readFileSync(path.join(root,'static/app.js'),'utf8');
  const start=source.indexOf('function applyRemotePlayerControl('),end=source.indexOf('function observedHostPlayerStatus(',start);
  const state={data:{playback_generation:3},hostPlaybackSession:null,lastAppliedPlayerControlSeq:0,localShouldBePlaying:false};
  const video={currentTime:0,duration:90,paused:true};let mounted=false;const acknowledgements=[],seeks=[];
  const apply=runInNewContext(hostOutputGuards()+source.slice(start,end)+';applyRemotePlayerControl;',{
    state,elements:{playerFrame:{querySelector:s=>mounted&&s==='video'?video:null}},
    isCurrentHostPlaybackSession:session=>Boolean(session&&session===state.hostPlaybackSession),
    setMediaCurrentTime:(_video,time)=>{seeks.push(time);video.currentTime=time;},
    apiPost:async(_route,body)=>{acknowledgements.push(body.seq);},
  });
  const command={seq:1,action:'seek-absolute',item_id:'same-song',playback_generation:3,target_seconds:12};
  const consume=()=>apply(command,{id:'same-song'},'local');
  consume();assert.deepEqual(acknowledgements,[],'session creation must not discard the FIFO head');
  state.hostPlaybackSession={playbackGeneration:3};consume();
  assert.deepEqual(acknowledgements,[],'a not-yet-mounted video must retain the FIFO head');
  mounted=true;consume();consume();await microtaskTurn();
  assert.deepEqual(seeks,[12]);assert.deepEqual(acknowledgements,[1]);
});

test('failed ACK retries its head without applying a relative seek twice or sending parallel ACKs', async () => {
  const source = readFileSync(path.join(root,'static/app.js'),'utf8');
  const start = source.indexOf('function applyRemotePlayerControl('), end = source.indexOf('function observedHostPlayerStatus(',start);
  assert.ok(start >= 0 && end > start);
  const state = {data:{playback_generation:1},hostPlaybackSession:{playbackGeneration:1},lastAppliedPlayerControlSeq:0,localShouldBePlaying:false};
  const video = {currentTime:0,duration:60,paused:true}; let applied=0,calls=0,rejectAck,resolveAck;
  const apply = runInNewContext(hostOutputGuards()+source.slice(start,end)+'; applyRemotePlayerControl;',{
    state,elements:{playerFrame:{querySelector:selector=>selector==='video'?video:null}},
    isCurrentHostPlaybackSession:session=>session===state.hostPlaybackSession,
    setMediaCurrentTime:(media,time)=>{applied++;media.currentTime=time;},
    apiPost:(route,body)=>{assert.equal(route,'/api/player/control-ack');assert.equal(body.seq,1);calls++;return new Promise((resolve,reject)=>{resolveAck=resolve;rejectAck=reject;});},
  });
  const command={seq:1,action:'seek-relative',item_id:'fixture',playback_generation:1,delta_seconds:7};
  const consume=()=>apply(command,{id:'fixture'},'local');
  consume();consume();assert.equal(calls,1);assert.equal(applied,1);
  rejectAck(new Error('controlled ACK failure'));await microtaskTurn();
  consume();consume();assert.equal(calls,2);assert.equal(applied,1);assert.equal(video.currentTime,7);
  resolveAck({ok:true});await microtaskTurn();assert.equal(state.playerControlAckInFlight.size,0);
});

for (const [action, timing, expected] of [
  ['seek-relative', {delta_seconds: 7}, 27],
  ['seek-absolute', {target_seconds: 12}, 12],
]) test(`${action} remains at the FIFO head when the media pair cannot yet seek`, async () => {
  const source = readFileSync(path.join(root, 'static/app.js'), 'utf8');
  const start = source.indexOf('function applyRemotePlayerControl('), end = source.indexOf('function observedHostPlayerStatus(', start);
  assert.ok(start >= 0 && end > start);
  const state = {data: {playback_generation: 3}, hostPlaybackSession: {playbackGeneration: 3, readyCommitted: false},
    lastAppliedPlayerControlSeq: 0, localShouldBePlaying: true};
  const video = {currentTime: 0, duration: NaN, paused: true}, audio = {};
  const seeks = [], acknowledgements = [];
  const apply = runInNewContext(hostOutputGuards()+source.slice(start, end) + '; applyRemotePlayerControl;', {
    state, elements: {playerFrame: {querySelector: selector => selector === 'video' ? video : audio}},
    isCurrentHostPlaybackSession: session => session === state.hostPlaybackSession,
    isTauriWebKitRuntime: () => false,
    beginSplitPlayerSeek: (_video, _audio, options) => {
      if (!state.hostPlaybackSession.readyCommitted) return false;
      seeks.push(options.targetTime); video.currentTime = options.targetTime; return true;
    },
    apiPost: async (route, body) => { assert.equal(route, '/api/player/control-ack'); acknowledgements.push(body.seq); },
  });
  const command = {seq: 7, action, item_id: 'same-song', playback_generation: 3, ...timing};
  const consume = () => apply(command, {id: 'same-song'}, 'local');
  consume(); consume();
  assert.equal(state.lastAppliedPlayerControlSeq, 0);
  assert.deepEqual(seeks, []); assert.deepEqual(acknowledgements, []);
  video.currentTime = 20; video.duration = 90; video.paused = false;
  state.hostPlaybackSession.readyCommitted = true;
  consume(); consume();
  assert.deepEqual(seeks, [expected]); assert.equal(state.lastAppliedPlayerControlSeq, 7);
  assert.deepEqual(acknowledgements, [7]);
  await microtaskTurn();
});

function statusSender() {
  const source=readFileSync(path.join(root,'static/app.js'),'utf8');
  const start=source.indexOf('function sendHostPlayerStatus('),end=source.indexOf('function reportPlayerStatus(',start);
  assert.ok(start>=0&&end>start);
  const session={video:{},audio:{},lastReportedStatusSignature:''};
  const state={data:{media_output:{target:'local'}},hostPlaybackSession:session};
  const calls=[];
  const send=runInNewContext(hostOutputGuards()+source.slice(start,end)+';sendHostPlayerStatus;',{
    state,isCurrentHostPlaybackSession:s=>s===state.hostPlaybackSession,
    apiPost:(route,payload)=>new Promise((resolve,reject)=>calls.push({route,payload,resolve,reject})),
  });
  return {session,state,calls,send:(seq)=>{const signature=String(seq);session.lastReportedStatusSignature=signature;return send(session,{status_sequence:seq},signature);}};
}

test('Host observations serialize HTTP delivery and retain only the latest queued status',async()=>{
  const f=statusSender();f.send(1);f.send(2);f.send(3);
  assert.equal(f.calls.length,1,'a newer observation cannot overtake the in-flight request');
  assert.equal(f.session.pendingPlayerStatus.payload.status_sequence,3,'the pending buffer holds one current observation');
  f.calls[0].resolve({accepted:true});await microtaskTurn();
  assert.deepEqual(f.calls.map(c=>c.payload.status_sequence),[1,3]);
  f.calls[1].resolve({accepted:true});await f.session.playerStatusRequest;
  assert.equal(f.session.playerStatusInFlight,false);assert.equal(f.session.pendingPlayerStatus,null);
});

test('retired sessions and network output discard queued local observations',async()=>{
  for(const reason of ['retired','network']){
    const f=statusSender();f.send(1);f.send(2);
    if(reason==='retired')f.state.hostPlaybackSession=null;
    else f.state.data.media_output.target='purek';
    f.calls[0].resolve({accepted:true});await f.session.playerStatusRequest;
    assert.equal(f.calls.length,1,reason);assert.equal(f.session.pendingPlayerStatus,null);
  }
});

test('a failed observation releases the sender and permits the unchanged current status to retry',async()=>{
  const f=statusSender();f.send(1);f.calls[0].reject(new Error('fixture connection lost'));
  await f.session.playerStatusRequest;assert.equal(f.session.lastReportedStatusSignature,'');
  assert.equal(f.session.playerStatusInFlight,false);
  f.send(2);f.calls[1].resolve({accepted:true});await f.session.playerStatusRequest;
  assert.deepEqual(f.calls.map(c=>c.payload.status_sequence),[1,2]);
});
