import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import test from 'node:test';
import vm from 'node:vm';

const require=createRequire(import.meta.url),sync=require('../static/presentation-sync.js');
const app=readFileSync(new URL('../static/app.js',import.meta.url),'utf8');
const publishCode=app.slice(app.indexOf('function publishPresentationOutputState('),app.indexOf('const presentationModes ='));
// The production bound, not a test copy: changing it in app.js changes these checks.
const correctionMs=Number(app.match(/const presentationInternalCorrectionMs = (\d+);/)?.[1]);
const correctionJumpSeconds=Number(app.match(/const presentationCorrectionJumpSeconds = ([\d.]+);/)?.[1]);

function publisher(native=true) {
  let now=1000,offset=.2,mono=null;
  const nativeMessages=[],browserMessages=[],writes=[];
  const remoteAccess={preferred_url:'http://127.0.0.1:1234/remote',connected_count:1};
  const video={currentTime:0,paused:false,playbackRate:1,seeking:false};
  const scene={generation:7,revision:1,currentItemIdentity:'song',title:'Song',videoUrl:'/media/song.mp4',overlay:{visible:false}};
  const state={presentationSession:{generation:7,mode:'localDualScreen',phase:'active'},language:'zh',
    hostPlaybackSession:{video},presentationOutputSequence:0,presentationOutputSenderId:'host',
    internetRemoteDisplay:{active:true,password:'fixture',qr_image:'data:image/svg+xml;base64,PHN2Zy8+'}};
  const api=vm.runInNewContext(publishCode+';({publish:publishPresentationOutputState,begin:typeof beginInternalAudioCorrection==="function"?beginInternalAudioCorrection:null,observe:typeof observeInternalAudioCorrectionLanding==="function"?observeInternalAudioCorrectionLanding:null});',{
    state,window:{},Date:{now:()=>now},performance:{now:()=>mono??now},
    presentationOutputClockIntervalMs:250,presentationOutputHeartbeatMs:1000,presentationInternalCorrectionMs:correctionMs,presentationCorrectionJumpSeconds:correctionJumpSeconds,
    presentationSyncApi:()=>sync,currentPresentationScene:()=>scene,activePrimaryVideoElement:()=>video,
    isCurrentHostPlaybackSession:session=>session===state.hostPlaybackSession,currentAvOffsetSeconds:()=>offset,
    remoteAccessForPresentation:()=>({...remoteAccess}),
    relayPresentationOutputState:envelope=>{if(native)nativeMessages.push(envelope);return native;},
    ensurePresentationOutputChannel:()=>({postMessage:envelope=>browserMessages.push(envelope)}),
    localStorage:{setItem:(...args)=>writes.push(args),removeItem:(...args)=>writes.push(args)},
  });
  const publish=api.publish;
  return {state,video,scene,remoteAccess,publish,begin:api.begin,observe:api.observe,nativeMessages,browserMessages,writes,
    setNow:value=>{now=value;},setMono:value=>{mono=value;},setOffset:value=>{offset=value;}};
}

test('native audience clocks are bounded without duplicate browser storage writes',()=>{
  const f=publisher();
  for(let i=0;i<100;i++){f.setNow(1000+i*20);f.video.currentTime=i*.02;f.publish();}
  assert.ok(f.nativeMessages.length<=9,`native messages: ${f.nativeMessages.length}`);
  assert.equal(f.browserMessages.length,0);assert.equal(f.writes.length,0);
  assert.ok(f.nativeMessages.length>=7,'a playing clock must still reach the audience regularly');
});

test('pause seek scene and feedback changes publish immediately between clock samples',()=>{
  const f=publisher();f.publish();
  f.setNow(1020);f.video.paused=true;f.publish();assert.equal(f.nativeMessages.length,2);
  f.setNow(1040);f.video.currentTime=30;f.publish();assert.equal(f.nativeMessages.length,3);
  f.setNow(1060);f.scene.title='Updated';f.publish();assert.equal(f.nativeMessages.length,4);
  f.setNow(1080);f.state.presentationActionFeedback={generation:7,sequence:1,kind:'volume',value:'65%'};
  f.publish();assert.equal(f.nativeMessages.length,5);
  f.setNow(1100);f.publish();assert.equal(f.nativeMessages.length,5,'unchanged content waits for the heartbeat');
});

test('idle clocks retain a heartbeat and an audience replay can force unchanged content',()=>{
  const f=publisher();f.video.paused=true;f.publish();
  f.setNow(1500);f.publish();assert.equal(f.nativeMessages.length,1);
  f.setNow(2000);f.publish();assert.equal(f.nativeMessages.length,2);
  f.setNow(2010);f.publish(undefined,{force:true});assert.equal(f.nativeMessages.length,3);
});

test('browser-only output retains its same-origin fallbacks',()=>{
  const f=publisher(false);f.publish();
  assert.equal(f.nativeMessages.length,0);assert.equal(f.browserMessages.length,1);assert.equal(f.writes.length,2);
});

function playbackPublisher(invoke) {
  const session={video:{},audio:{},readyCommitted:true,playbackGeneration:1,playbackProgram:{item_id:'song'}};
  const state={hostPlaybackSession:session,presentationSession:{generation:7,phase:'active'},presentationPlaybackRevision:0};
  const playback={currentTimeSeconds:0,paused:false,volumePercent:100};
  const code=app.slice(app.indexOf('function publishPresentationPlaybackState('),app.indexOf('function tauriEventListen('));
  const publish=vm.runInNewContext(code+';publishPresentationPlaybackState;',{
    state,tauriInvoke:()=>invoke,isCurrentHostPlaybackSession:current=>current===state.hostPlaybackSession,
    presentationPlaybackStateModel:()=>({...playback}),
  });
  return {publish,playback,state};
}

test('native playback observations coalesce clock progress but retain immediate controls and subsecond seeks',async()=>{
  const calls=[],f=playbackPublisher(async(name,args)=>calls.push([name,args]));
  for(let i=0;i<100;i++){f.playback.currentTimeSeconds=i*.02;await f.publish();}
  assert.equal(calls.length,2);
  f.playback.paused=true;await f.publish();assert.equal(calls.length,3);
  f.playback.volumePercent=65;await f.publish();assert.equal(calls.length,4);
  f.playback.currentTimeSeconds=1.5;await f.publish(undefined,{force:true});assert.equal(calls.length,5);
  assert.equal(calls.at(-1)[1].playbackState.currentTimeSeconds,1.5,'publish the unrounded actual observation');
});

test('a busy native relay discards superseded queued playback observations',async()=>{
  const calls=[];
  let release;
  const f=playbackPublisher(async(name,args)=>{
    calls.push(args);
    if(calls.length===1)await new Promise(resolve=>{release=resolve;});
  });
  const first=f.publish();
  await new Promise(resolve=>setImmediate(resolve));
  const pending=[];
  for(let i=1;i<=30;i++){f.playback.currentTimeSeconds=i;pending.push(f.publish());}
  f.playback.paused=true;pending.push(f.publish());release();
  await Promise.all([first,...pending]);
  assert.equal(calls.length,2);assert.equal(calls[1].playbackState.currentTimeSeconds,30);
  assert.equal(calls[1].playbackState.paused,true);
});


test('owned audio output keeps the audience running through internal Host video holds and corrective seeks',()=>{
  const f=publisher();
  Object.assign(f.state,{localShouldBePlaying:true});
  Object.assign(f.state.hostPlaybackSession,{readyCommitted:true,logicalPlayIntent:true,audio:{paused:false,bilikaraAudioClock:{time:()=>10,isOutputRunning:()=>true}}});
  Object.assign(f.video,{currentTime:9.9,paused:true,seeking:true});
  f.publish(undefined,{force:true});
  const clock=f.nativeMessages.at(-1).payload.clock;
  assert.equal(clock.paused,false,'an internal video hold is not a user pause');
  assert.equal(clock.seeking,false,'a local decoder correction is not an audience seek command');
  assert.equal(clock.mediaTime,10.2,'captured audio output plus the effective AV delay owns audience time');
  f.state.hostPlaybackSession.logicalPlayIntent=false;f.publish(undefined,{force:true});
  assert.equal(f.nativeMessages.at(-1).payload.clock.paused,true,'explicit pause stays immediate');
});

test('an explicit split seek retains its target and interrupted output is not reported as playing',()=>{
  const f=publisher();f.state.localShouldBePlaying=true;
  const audio={paused:false,bilikaraAudioClock:{time:()=>10,isOutputRunning:()=>false}};
  Object.assign(f.state.hostPlaybackSession,{readyCommitted:true,logicalPlayIntent:true,audio});
  f.publish(undefined,{force:true});assert.equal(f.nativeMessages.at(-1).payload.clock.paused,true);
  Object.assign(f.state.hostPlaybackSession,{seekSettling:true});Object.assign(f.video,{currentTime:40,seeking:true,paused:true});
  f.publish(undefined,{force:true});const clock=f.nativeMessages.at(-1).payload.clock;
  assert.equal(clock.mediaTime,40);assert.equal(clock.seeking,true);
});


test('negative AV delay holds the audience at its start while captured audio prerolls',()=>{
  const f=publisher();f.state.localShouldBePlaying=true;f.setOffset(-.5);
  Object.assign(f.state.hostPlaybackSession,{readyCommitted:true,logicalPlayIntent:true,audio:{paused:false,bilikaraAudioClock:{time:()=>.1,isOutputRunning:()=>true}}});
  f.publish(undefined,{force:true});const clock=f.nativeMessages.at(-1).payload.clock;
  assert.equal(clock.mediaTime,0);assert.equal(clock.paused,true);
  f.state.hostPlaybackSession.audio.bilikaraAudioClock.time=()=>.6;
  f.publish(undefined,{force:true});assert.equal(f.nativeMessages.at(-1).payload.clock.paused,false);
});


test('uncaptured desktop audio owns audience time during a video hold and retains DSP delay compensation',()=>{
  const f=publisher();f.state.localShouldBePlaying=true;
  Object.assign(f.state.hostPlaybackSession,{readyCommitted:true,logicalPlayIntent:true,audio:{paused:false,readyState:4,currentTime:10,bilikaraPitch:{delay:()=>.08}}});
  Object.assign(f.video,{currentTime:8,paused:true,seeking:true});
  f.publish(undefined,{force:true});const clock=f.nativeMessages.at(-1).payload.clock;
  assert.equal(clock.paused,false);assert.equal(clock.seeking,false);assert.ok(Math.abs(clock.mediaTime-10.12)<1e-9);
});


test('large unchanged QR images avoid signature serialization but changes and replay retain the full payload [P0-PERF-02]',()=>{
  const f=publisher(),image='data:image/svg+xml;base64,'+'A'.repeat(520000);
  f.state.internetRemoteDisplay.qr_image=image;f.remoteAccess.qr_image=image;
  f.publish();assert.equal(f.nativeMessages.length,1);
  assert.ok(f.state.presentationOutputLastPublication.signature.length<4096);
  for(let i=1;i<10;i++){f.setNow(1000+i*20);f.video.currentTime=i*.02;f.publish();}
  assert.equal(f.nativeMessages.length,1,'unchanged clocks still honor the original cadence');
  assert.equal(f.nativeMessages[0].payload.internetRemote.qr_image,image);
  assert.equal(f.nativeMessages[0].payload.remoteAccess.qr_image,image);
  f.setNow(1200);f.state.internetRemoteDisplay.qr_image=image.slice(0,-1)+'B';f.publish();
  assert.equal(f.nativeMessages.length,2,'a changed QR bypasses clock throttling immediately');
  f.setNow(1210);f.remoteAccess.qr_image='';f.publish();assert.equal(f.nativeMessages.length,3);
  assert.equal(f.nativeMessages.at(-1).payload.remoteAccess.qr_image,'','clearing QR is also immediate');
  f.setNow(1220);f.remoteAccess.connected_count=2;f.publish();assert.equal(f.nativeMessages.length,4);
  f.setNow(1230);f.publish(undefined,{force:true});assert.equal(f.nativeMessages.length,5);
  assert.equal(f.nativeMessages.at(-1).payload.internetRemote.qr_image,image.slice(0,-1)+'B','output-ready replay remains complete');
});


// Uncaptured desktop audio follows video through Host drift-correction seeks
// (syncSplitPlayer marks them on the session). That internal correction is not
// transport intent: the audience must neither pause nor receive extra jumps.
function uncapturedPlaying() {
  const f=publisher();f.state.localShouldBePlaying=true;
  const audio={paused:false,readyState:4,seeking:false,currentTime:9.8,playbackRate:1};
  Object.assign(f.state.hostPlaybackSession,{readyCommitted:true,logicalPlayIntent:true,audio});
  Object.assign(f.video,{currentTime:10,readyState:4});
  f.publish();assert.equal(f.nativeMessages.length,1);
  return {...f,audio};
}
function beginInternalCorrection(f,at,target) {
  f.setNow(at);assert.equal(typeof f.begin,'function','syncSplitPlayer starts corrections through beginInternalAudioCorrection');
  f.begin(f.state.hostPlaybackSession,f.audio,f.video,target);
  Object.assign(f.audio,{seeking:true,readyState:1,currentTime:target});
}
const clockAt=(f,at,video,extra={})=>{f.setNow(at);f.video.currentTime=video;Object.assign(f.audio,extra);f.publish();return f.nativeMessages.at(-1).payload.clock;};

test('an internal uncaptured audio drift correction keeps the audience clock on the playing video',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,10.1-.2);f.video.currentTime=10.1;f.publish();
  f.setNow(1200);f.video.currentTime=10.2;f.publish();
  assert.equal(f.nativeMessages.length,1,'the correction seek publishes neither a pause nor a jump');
  f.setNow(1260);f.video.currentTime=10.26;f.publish();
  assert.equal(f.nativeMessages.length,2,'the ordinary clock cadence continues');
  const during=f.nativeMessages.at(-1).payload.clock;
  assert.equal(during.paused,false);assert.equal(during.seeking,false);
  assert.ok(Math.abs(during.mediaTime-10.26)<1e-9,'the playing video carries audience time during the seek');
  // The resumed audio rejoins about 0.1 s behind video. The cadence carries it;
  // switching the clock source back is not a jump of its own.
  f.setNow(1300);Object.assign(f.audio,{seeking:false,readyState:4,currentTime:10.0});f.video.currentTime=10.3;f.publish();
  f.setNow(1400);f.audio.currentTime=10.1;f.video.currentTime=10.4;f.publish();
  assert.equal(f.nativeMessages.length,2,'the resumed audio does not publish a clock jump');
  f.setNow(1520);f.audio.currentTime=10.22;f.video.currentTime=10.52;f.publish();
  assert.equal(f.nativeMessages.length,3);
  const after=f.nativeMessages.at(-1).payload.clock;
  assert.equal(after.paused,false);assert.ok(Math.abs(after.mediaTime-10.42)<1e-9,'audio output owns audience time again');
  f.setNow(1540);f.audio.currentTime=11;f.video.currentTime=11.2;f.publish();
  assert.equal(f.nativeMessages.length,4,'a later real audio jump is published immediately again');
});

test('an explicit seek during an internal correction still reaches the audience immediately as a jump',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  const before=f.nativeMessages.length;
  // Host seek bar and Remote seek both settle through seekSettling.
  f.setNow(1120);Object.assign(f.state.hostPlaybackSession,{seekSettling:true});
  Object.assign(f.video,{currentTime:40,seeking:true});Object.assign(f.audio,{currentTime:39.8,seeking:true});f.publish();
  assert.equal(f.nativeMessages.length,before+1,'a user seek is not throttled behind the correction');
  const seek=f.nativeMessages.at(-1).payload.clock;assert.equal(seek.seeking,true);assert.equal(seek.mediaTime,40);
  const plan=sync.planClockCorrection(seek,{currentTime:10.1,paused:false,seeking:false},1120);
  assert.equal(plan.action,'seek','the audience jumps to the user target');
  f.setNow(1300);f.state.hostPlaybackSession.seekSettling=false;
  Object.assign(f.video,{seeking:false,currentTime:40.1});Object.assign(f.audio,{seeking:false,readyState:4,currentTime:39.9});f.publish();
  assert.equal(f.nativeMessages.length,before+2,'settling publishes the landed position at once');
  // A jump on the same clock source inside the correction window is still a jump.
  const g=uncapturedPlaying();
  beginInternalCorrection(g,1100,9.9);g.video.currentTime=10.1;g.publish();
  g.setNow(1150);g.video.currentTime=25;g.publish();
  assert.equal(g.nativeMessages.length,2,'a video jump during the correction publishes clockJumped');
  assert.equal(sync.planClockCorrection(g.nativeMessages.at(-1).payload.clock,{currentTime:10.15,paused:false,seeking:false},1150).action,'seek');
});

test('a real pause or a stalled video during an internal correction still pauses the audience',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  f.setNow(1120);Object.assign(f.state.hostPlaybackSession,{logicalPlayIntent:false});f.state.localShouldBePlaying=false;
  f.video.paused=true;f.publish();
  assert.equal(f.nativeMessages.length,2);assert.equal(f.nativeMessages.at(-1).payload.clock.paused,true,'explicit pause is immediate');
  assert.equal(sync.planClockCorrection(f.nativeMessages.at(-1).payload.clock,{currentTime:10.1,paused:false,seeking:false},1120).action,'pause');
  const g=uncapturedPlaying();
  beginInternalCorrection(g,1100,9.9);g.video.currentTime=10.1;g.publish();
  g.setNow(1120);g.video.readyState=2;g.publish();
  assert.equal(g.nativeMessages.length,2);assert.equal(g.nativeMessages.at(-1).payload.clock.paused,true,'a buffering video is a real stall');
  const h=uncapturedPlaying();
  beginInternalCorrection(h,1100,9.9);h.video.currentTime=10.1;h.publish();
  h.setNow(2200);h.video.currentTime=11.2;h.publish();
  assert.equal(h.nativeMessages.at(-1).payload.clock.paused,true,'an audio seek that never lands within a second is a real stall');
});

function captureClocks(marked) {
  const f=publisher();f.state.localShouldBePlaying=true;let output=10;const running={value:true};
  Object.assign(f.state.hostPlaybackSession,{readyCommitted:true,logicalPlayIntent:true,
    audio:{paused:false,readyState:1,seeking:true,currentTime:9,bilikaraAudioClock:{time:()=>output,isOutputRunning:()=>running.value}}});
  Object.assign(f.video,{currentTime:10.2,readyState:4});
  // A complete pending marker (as if left from an uncaptured period) must still be ignored.
  if(marked)f.state.hostPlaybackSession.internalAudioCorrection={generation:1,startedAt:1000,target:9,phase:'pending',videoTime:10.2,videoAt:1000};
  const steps=[[1000,10,10.2,true],[1100,10.1,10.3,true],[1150,10.4,10.35,true],[1200,10.4,10.4,false],[1300,10.5,10.5,true]];
  for(const [at,time,video,isRunning] of steps){f.setNow(at);output=time;f.video.currentTime=video;running.value=isRunning;f.publish();}
  return JSON.parse(JSON.stringify(f.nativeMessages.map(m=>m.payload.clock)));
}

test('captured audio output clocks are unchanged by an internal correction marker',()=>{
  const marked=captureClocks(true),plain=captureClocks(false);
  assert.ok(plain.length>=3,'the fixture exercises jump and pause publications');
  assert.deepEqual(marked,plain);
});

test('native output pipeline clocks ignore the local internal correction marker',()=>{
  const clocks=marked=>{
    const f=uncapturedPlaying();const preview={currentTime:5,paused:false,seeking:false,playbackRate:1};
    f.state.data={media_output:{target:'native',desired_playing:true}};f.state.nativeOutputPreview={video:()=>preview};
    if(marked)beginInternalCorrection(f,1100,9.9);else f.setNow(1100);
    f.publish();f.setNow(1150);preview.currentTime=9;f.publish();
    return JSON.parse(JSON.stringify(f.nativeMessages.slice(1).map(m=>m.payload.clock)));
  };
  const marked=clocks(true),plain=clocks(false);
  assert.equal(plain.length,2,'the native preview clock publishes and jumps');
  assert.equal(plain[1].mediaTime,9);assert.deepEqual(marked,plain);
});

test('only the Host drift correction marks an internal correction and only audience output reads it',()=>{
  const body=name=>{const start=app.indexOf(`function ${name}(`);assert.ok(start>=0,name);
    const end=app.indexOf('\nfunction ',start+1);return app.slice(start,end);};
  const sync=body('syncSplitPlayer');
  assert.match(sync,/internalAudioCorrectionPhase\(session\.internalAudioCorrection, audio, performance\.now\(\)\);\s*if \(setMediaCurrentTime\(audio, targetAudioTime\)\) \{[\s\S]*?action = "audio-drift-correction";[\s\S]*?beginInternalAudioCorrection\(session, audio, video, targetAudioTime\);/,
    'only a drift correction starts one, after recording whether the previous one landed');
  assert.match(body('beginInternalAudioCorrection'),/if \(audio\.bilikaraAudioClock\) \{\s*session\.internalAudioCorrection = null;/,
    'captured audio is never marked');
  const users=[...app.matchAll(/internalAudioCorrection/g)].map(match=>{
    const before=app.lastIndexOf('\nfunction ',match.index);return app.slice(before+10,app.indexOf('(',before));});
  assert.deepEqual([...new Set(users)].sort(),['beginInternalAudioCorrection','beginSplitPlayerSeek','internalAudioCorrectionPhase',
    'observeInternalAudioCorrectionLanding','publishPresentationOutputState','syncSplitPlayer'],
    'Host status, cast/DLNA and ear-monitor clocks never read the marker');
  assert.match(body('beginSplitPlayerSeek'),/session\.seekSettling = true;\s*session\.internalAudioCorrection = null;/,
    'an explicit seek retires a pending correction');
  assert.doesNotMatch(body('observedHostPlayerStatus'),/internalAudioCorrection|presentationOutputLastPublication/);
});


// [111 P2-1] Borrowing the video clock needs actual video progress, not only flags.
test('a frozen video at high readiness during an internal correction pauses the audience',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  // readyState 4, not paused, not seeking — but its media time no longer moves.
  clockAt(f,1360,10.1);clockAt(f,1620,10.1);
  const clock=f.nativeMessages.at(-1).payload.clock;
  assert.equal(clock.paused,true,'a frozen video is not playing output');
  assert.equal(sync.planClockCorrection(clock,{currentTime:10.1,paused:false,seeking:false},1620).action,'pause');
  const sent=f.nativeMessages.length;clockAt(f,1700,10.1);clockAt(f,1800,10.1);
  assert.equal(f.nativeMessages.length,sent,'a frozen clock does not keep publishing jumps');
});

test('an advancing video and repeated samples of one frame keep borrowing the video clock',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  clockAt(f,1150,10.133);clockAt(f,1170,10.133);clockAt(f,1190,10.133);
  assert.equal(f.nativeMessages.length,1,'one frame sampled several times is not a stall');
  const clock=clockAt(f,1360,10.36);
  assert.equal(f.nativeMessages.length,2);assert.equal(clock.paused,false);assert.ok(Math.abs(clock.mediaTime-10.36)<1e-9);
  f.video.error={code:3};const failed=clockAt(f,1380,10.38);
  assert.equal(failed.paused,true,'a video error ends borrowing at once');
});

// [111 P2-2] A correction ends when its audio lands and cannot be borrowed again.
test('audio that lands and then waits again in the same second is not a correction',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  clockAt(f,1300,10.3,{seeking:false,readyState:4,currentTime:10.1});
  const waiting=clockAt(f,1400,10.4,{seeking:true,readyState:1});
  assert.equal(waiting.paused,true,'an unrelated audio wait after landing pauses the audience');
  assert.equal(f.state.hostPlaybackSession.internalAudioCorrection.phase,'ended');
});

test('audio that reports playing but stays before its target pauses once the correction expires',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  Object.assign(f.audio,{seeking:false,readyState:4,paused:false,currentTime:9.5});
  assert.equal(clockAt(f,1100+correctionMs-1,10.1+(correctionMs-1)/1000).paused,false,'still inside its bound');
  const expired=clockAt(f,1100+correctionMs,10.1+correctionMs/1000);
  assert.equal(expired.paused,true,'an unlanded correction becomes a real stall at its bound');
  assert.equal(clockAt(f,1100+correctionMs+300,10.1+(correctionMs+300)/1000).paused,true,'and stays paused until the audio lands');
  const landed=clockAt(f,1100+correctionMs+400,10.1+(correctionMs+400)/1000,{currentTime:10.0});
  assert.equal(landed.paused,false,'landing on its target releases the stall');
});

test('a repeated correction during the same unrecovered stall keeps its first start',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);const first=f.state.hostPlaybackSession.internalAudioCorrection;
  f.video.currentTime=10.1;f.publish();
  clockAt(f,1500,10.5);beginInternalCorrection(f,1900,10.7);
  const again=f.state.hostPlaybackSession.internalAudioCorrection;
  assert.equal(again.generation,first.generation);assert.equal(again.startedAt,first.startedAt);
  assert.equal(again.target,10.7,'the newer target still applies');
  assert.equal(clockAt(f,1100+correctionMs,10.1+correctionMs/1000).paused,true,'the bound counts from the first start');
});

test('a correction after a landed one gets its own generation and start',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);const first=f.state.hostPlaybackSession.internalAudioCorrection;
  f.video.currentTime=10.1;f.publish();
  clockAt(f,1300,10.3,{seeking:false,readyState:4,currentTime:10.1});
  beginInternalCorrection(f,2050,10.85);const second=f.state.hostPlaybackSession.internalAudioCorrection;
  assert.ok(second.generation>first.generation);assert.equal(second.phase,'pending');
  const clock=clockAt(f,2150,11.15);
  assert.equal(clock.paused,false,'an independent later correction borrows the playing video again');
  assert.ok(Math.abs(clock.mediaTime-11.15)<1e-9);
});

// [111 P3] The production bound, measured on the monotonic clock.
test('the production correction bound is checked on both sides on a monotonic clock',()=>{
  assert.ok(Number.isSafeInteger(correctionMs)&&correctionMs>0,'app.js declares presentationInternalCorrectionMs');
  const run=(elapsed,wallStep)=>{
    const f=uncapturedPlaying();
    f.setMono(5000);beginInternalCorrection(f,1100,9.9);f.setMono(5000);f.video.currentTime=10.1;f.publish();
    // Wall time steps by wallStep while the monotonic clock moves by elapsed.
    f.setMono(5000+elapsed);return clockAt(f,1100+wallStep,10.1+elapsed/1000);
  };
  assert.equal(run(correctionMs-1,correctionMs-1).paused,false);
  assert.equal(run(correctionMs,correctionMs).paused,true);
  assert.equal(run(correctionMs,-10000).paused,true,'a wall clock stepping back does not extend the bound');
  assert.equal(run(correctionMs-1,60000).paused,false,'a wall clock stepping forward does not cut it short');
});


// [111 P2-1, second pass] An unlanded correction whose video cannot be borrowed
// must not fall back to the audio element's readiness flags.
test('a frozen video with ready audio still before its target pauses without jump spam',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  Object.assign(f.audio,{currentTime:9.5,seeking:false,paused:false,readyState:4});
  clockAt(f,1360,10.1);
  const paused=f.nativeMessages.at(-1).payload.clock;
  assert.equal(paused.paused,true,'neither clock is usable: the audience pauses');
  const sent=f.nativeMessages.length;clockAt(f,1480,10.1);clockAt(f,1600,10.1);
  assert.equal(f.nativeMessages.length,sent,'two frozen clocks publish no further jumps');
  const g=uncapturedPlaying();
  beginInternalCorrection(g,1100,9.9);g.video.currentTime=10.1;g.publish();
  Object.assign(g.audio,{currentTime:9.5,seeking:false,paused:false,readyState:4});
  g.video.error={code:3};
  assert.equal(clockAt(g,1150,10.15).paused,true,'a video error before landing pauses at once');
});

test('a Host-internal video hold after a landed correction still follows the running audio',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  clockAt(f,1300,10.3,{seeking:false,readyState:4,currentTime:10.1});
  assert.equal(f.state.hostPlaybackSession.internalAudioCorrection.phase,'ended');
  Object.assign(f.video,{paused:true,seeking:true});
  const held=clockAt(f,1600,10.3,{currentTime:10.4});
  assert.equal(held.paused,false,'an internal video hold is not a pause once audio has landed');
  assert.ok(Math.abs(held.mediaTime-10.6)<1e-9,'the running audio owns audience time');
});

// [111 P2-2, second pass] Landing is recorded from the audio media events, so a
// later independent wait cannot reuse the correction even without a publication.
test('a correction that lands between publications cannot be reused by a later audio wait',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  const first=f.state.hostPlaybackSession.internalAudioCorrection;
  assert.equal(typeof f.observe,'function','audio seeked/canplay/playing record landing');
  // seeked at 1150: the audio reached its target. No publication happens here.
  f.setNow(1150);Object.assign(f.audio,{seeking:false,readyState:4,currentTime:9.95});f.video.currentTime=10.15;
  f.observe(f.state.hostPlaybackSession,f.audio);
  assert.equal(first.phase,'ended','the landing is recorded by the event itself');
  // An independent wait begins before the next publication.
  const waiting=clockAt(f,1200,10.2,{seeking:true,readyState:1});
  assert.equal(waiting.paused,true,'the later wait does not borrow the ended correction');
  assert.equal(f.state.hostPlaybackSession.internalAudioCorrection.generation,first.generation);
  beginInternalCorrection(f,1500,10.4);const second=f.state.hostPlaybackSession.internalAudioCorrection;
  assert.ok(second.generation>first.generation,'a new correction after landing has its own generation');
  // A late event of a retired session records nothing, even on a pending marker.
  const retired=f.state.hostPlaybackSession;f.state.hostPlaybackSession={...retired};
  Object.assign(f.audio,{seeking:false,readyState:4,currentTime:10.45});
  f.observe(retired,f.audio);
  assert.equal(second.phase,'pending','only the current session records a landing');
});

test('the mounted audio seeked, canplay and playing listeners record correction landing first',()=>{
  for(const eventName of ['seeked','canplay','playing']){
    const start=app.indexOf('addMountedPlayerListener(audio, "'+eventName+'", () => {');
    assert.ok(start>=0,eventName);
    const head=app.slice(start,app.indexOf('\n',app.indexOf('\n',start)+1));
    assert.match(head,/\n\s*observeInternalAudioCorrectionLanding\(session, audio\);/,eventName+' records landing before its other work');
  }
});


// [diagnosed in the idle window] After a correction lands the uncaptured audio
// restarts behind the prediction for 100–250 ms. Within that correction's bound
// such sub-cadence drift rides the cadence instead of a jump per correction.
test('audio restarting after a landed correction rides the cadence instead of publishing jumps',()=>{
  const f=uncapturedPlaying();
  beginInternalCorrection(f,1100,9.9);f.video.currentTime=10.1;f.publish();
  clockAt(f,1260,10.26);const sent=f.nativeMessages.length;
  // seeked at 1280: landed on its target, then the audio crawls while it restarts.
  f.setNow(1280);Object.assign(f.audio,{seeking:false,readyState:4,currentTime:9.9});f.video.currentTime=10.28;
  f.observe(f.state.hostPlaybackSession,f.audio);
  clockAt(f,1300,10.3,{currentTime:9.9});
  clockAt(f,1400,10.4,{currentTime:9.91});
  assert.equal(f.nativeMessages.length,sent,'a restart crawl of 0.09 s inside the bound is not an urgent jump');
  const cadence=clockAt(f,1520,10.52,{currentTime:10.03});
  assert.equal(f.nativeMessages.length,sent+1,'the cadence still carries the actual audio time');
  assert.ok(Math.abs(cadence.mediaTime-10.23)<1e-9);assert.equal(cadence.paused,false);
  clockAt(f,1560,10.56,{currentTime:10.6});
  assert.equal(f.nativeMessages.length,sent+2,'a jump of at least one cadence interval stays immediate inside the bound');
  // After the bound the ordinary 60 ms jump threshold applies again.
  const after=1100+correctionMs;
  clockAt(f,after+100,11.1,{currentTime:10.6+(after+100-1560)/1000});
  const settled=f.nativeMessages.length;
  clockAt(f,after+150,11.15,{currentTime:10.6+(after+150-1560)/1000-.09});
  assert.equal(f.nativeMessages.length,settled+1,'past the bound a 90 ms jump publishes at once again');
});


// [111 round 4, P3] A landed correction with an audio-owned reference sent at
// 1200 ms: offset 0.25 s and 125 ms elapsed keep the boundary arithmetic exact.
function landedReference() {
  const f=uncapturedPlaying();f.setOffset(.25);
  beginInternalCorrection(f,1100,9.75);f.video.currentTime=10;
  f.setNow(1150);Object.assign(f.audio,{seeking:false,readyState:4,currentTime:9.75});f.video.currentTime=10.05;
  f.observe(f.state.hostPlaybackSession,f.audio);
  f.setNow(1200);f.video.currentTime=10.1;f.publish(undefined,{force:true});
  assert.equal(f.nativeMessages.at(-1).payload.clock.mediaTime,10,'reference 10.0 s at 1200 ms');
  return f;
}

test('inside a correction bound a drift of exactly one cadence publishes at once',()=>{
  assert.equal(correctionJumpSeconds,.25,'the cadence-sized threshold is 0.25 s');
  const sentFor=drift=>{
    const f=landedReference(),sent=f.nativeMessages.length;
    // Predicted at 1325 ms: 10.125 s. Published: audio + 0.25 s.
    clockAt(f,1325,10.225,{currentTime:9.875+drift});
    return f.nativeMessages.length-sent;
  };
  assert.equal(sentFor(.249),0,'just below one cadence rides the cadence');
  assert.equal(sentFor(.25),1,'exactly one cadence is urgent');
  assert.equal(sentFor(.251),1,'above one cadence is urgent');
});

test('a small explicit seek inside a correction bound still publishes at once',()=>{
  const f=landedReference(),sent=f.nativeMessages.length;
  f.setNow(1250);f.state.hostPlaybackSession.seekSettling=true;
  Object.assign(f.audio,{seeking:true,currentTime:9.85});Object.assign(f.video,{seeking:true,currentTime:10.1});f.publish();
  assert.equal(f.nativeMessages.length,sent+1,'the seeking transition is never held back');
  assert.equal(f.nativeMessages.at(-1).payload.clock.seeking,true);
});

test('a paused position change inside a correction bound publishes at once',()=>{
  const f=landedReference();
  f.setNow(1250);Object.assign(f.state.hostPlaybackSession,{logicalPlayIntent:false});f.state.localShouldBePlaying=false;
  Object.assign(f.audio,{paused:true,currentTime:9.8});f.video.paused=true;f.publish();
  const pausedAt=f.nativeMessages.at(-1).payload.clock;
  assert.equal(pausedAt.paused,true);assert.ok(Math.abs(pausedAt.mediaTime-10.05)<1e-9);
  // An AV-delay edit moves the still position by 90 ms.
  const sent=f.nativeMessages.length;f.setOffset(.34);f.setNow(1300);f.publish();
  assert.equal(f.nativeMessages.length,sent+1,'a paused clock is not held for the restart grace');
  assert.ok(Math.abs(f.nativeMessages.at(-1).payload.clock.mediaTime-10.14)<1e-9);
});
