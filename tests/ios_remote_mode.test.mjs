import assert from 'node:assert/strict';
import test from 'node:test';
import {createRequire} from 'node:module';
import {readFileSync} from 'node:fs';
const {available, restoreFrom, pauseAndEnter, documentScope}=createRequire(import.meta.url)('../static/ios-remote-mode.js');

function snapshot() {return {state_epoch:'epoch',playback_generation:7,current_item:{id:'song',item_incarnation_id:'incarnation'},
  playback_program:{item_id:'song',item_incarnation_id:'incarnation',selected_audio_variant_id:'audio-a'},
  player_status:{item_id:'song',playback_generation:7,is_paused:true,current_time:32.5,duration:90},
  player_control_command:null,cast:{phase:'idle',busy:false,connected:false,owns_playback:false},remote_mode:{active:false,return_hold:{state_epoch:"epoch",playback_generation:7,item_id:"song",item_incarnation_id:"incarnation"}}};}
const checkpoint={state_epoch:'epoch',playback_generation:7,item_id:'song',item_incarnation_id:'incarnation',variant_id:'audio-a',current_time:32.5};

function fixture() {
  let current=snapshot(), playing=true, lease=false;
  current.player_status.is_paused=false;
  const calls=[];
  const ports={documentId:'a'.repeat(32),clientId:'client-a',attemptId:'b'.repeat(32),read:async()=>structuredClone(current),
    post:async(path,body)=>{
      calls.push([path,body.action]);
      if(path==='/api/player/control'){assert.equal(body.action,'pause');assert.equal(body.playback_generation,7);playing=false;current.player_status.is_paused=true;return current;}
      if(body.action==='begin'){assert.equal(playing,false);lease=true;current.remote_mode={active:true,lease_id:'l'.repeat(43),document_id:ports.documentId,client_id:ports.clientId,attempt_id:body.attempt_id};
        return {lease_id:'l'.repeat(43),checkpoint,snapshot:structuredClone(current)};}
      assert.equal(body.action,'end');lease=false;current.remote_mode={active:false,return_hold:checkpoint};
      return {restored:true,checkpoint,snapshot:structuredClone(current)};
    },
    stopRoom:async()=>calls.push(['room','stop']),localPlaying:()=>playing,
    suspend:async value=>{calls.push(['renderer','retired']);assert.equal(value.remote_mode.active,true);assert.equal(lease,true);},
    open:async(target,id)=>{calls.push(['native','open']);assert.equal(target,'target');assert.equal(id,'l'.repeat(43));
      lease=false;current.remote_mode={active:false,return_hold:checkpoint};return {status:'returned',restored:true,checkpoint,snapshot:structuredClone(current)};},
    restore:async result=>{calls.push(['renderer','restore']);assert.equal(result.snapshot.remote_mode.active,false);assert.equal(restoreFrom(result.checkpoint,result.snapshot).wasPlaying,false);},
    wait:async()=>{},
  };
  return {ports,calls,read:()=>current,set:value=>current=value};
}

test('iOS Remote is offered only by the owned live native Host bridge',()=>{
  const dataset={nativeHost:'true',hostPlatform:'ios'},platform={available:()=>true,remoteMode:{open(){},waitClosed(){},documentId(){}}};
  assert.equal(available(dataset,platform),true);
  for(const changed of [{hostPlatform:'android'},{hostPlatform:'desktop'},{nativeHost:'false'}])assert.equal(available({...dataset,...changed},platform),false);
  assert.equal(available(dataset,{available:()=>false,remoteMode:platform.remoteMode}),false);
  assert.equal(available(dataset,{available:()=>true}),false);
});

test('same-process return binds epoch, generation, queue incarnation, track and valid time, and stays paused',()=>{
  assert.deepEqual(restoreFrom(checkpoint,snapshot()),{itemId:'song',itemIncarnationId:'incarnation',variantId:'audio-a',stateEpoch:'epoch',playbackGeneration:7,currentTime:32.5,wasPlaying:false});
  for(const changes of [{state_epoch:'old'},{playback_generation:6},{item_id:'old'},{item_incarnation_id:'old'},{variant_id:'b'},{current_time:null},{current_time:NaN},{current_time:-1}])assert.equal(restoreFrom({...checkpoint,...changes},snapshot()),null);
  const altered=snapshot();altered.playback_program.item_incarnation_id='other';assert.equal(restoreFrom(checkpoint,altered),null);
  assert.equal(restoreFrom({...checkpoint,current_time:100},snapshot()).currentTime,90);
  // A newer accepted Play clears the authority pause hold before a late
  // native close reply arrives. Do not replay that reply's paused checkpoint.
  const playing=snapshot();playing.remote_mode.return_hold=null;
  assert.equal(restoreFrom(checkpoint,playing),null);
  for(const changes of [{state_epoch:'old'},{playback_generation:6},{item_id:'old'},{item_incarnation_id:'old'}]){
    const value=snapshot();Object.assign(value.remote_mode.return_hold,changes);
    assert.equal(restoreFrom(checkpoint,value),null);
  }
});

test('pause, authority lease and confirmed renderer retirement precede native presentation',async()=>{
  const {ports,calls}=fixture();
  let release;ports.suspend=()=>new Promise(resolve=>{release=resolve;calls.push(['renderer','waiting']);});
  const work=pauseAndEnter('target',ports);
  while(!release)await Promise.resolve();
  assert.equal(calls.some(([name])=>name==='native'),false);
  release();await work;
  assert.deepEqual(calls,[['/api/player/control','pause'],['room','stop'],['/api/host/remote-mode','begin'],['renderer','waiting'],['native','open'],['renderer','restore']]);
});

test('an active cast or changed playback aborts before taking the lease',async()=>{
  const first=fixture();first.read().cast.connected=true;
  await assert.rejects(pauseAndEnter('target',first.ports),/cast/);assert.equal(first.calls.length,0);
  const changed=fixture();changed.ports.stopRoom=async()=>{changed.read().playback_generation++;};
  await assert.rejects(pauseAndEnter('target',changed.ports),/changed/);
  assert.equal(changed.calls.some(([,action])=>action==='begin'),false);
});

test('an idle retained receiver and historical diagnostic do not block Remote, while room work still does',async()=>{
  const idle=fixture();idle.read().cast.room_target={room_name:'retained'};idle.read().cast.error_code='cast_discovery_failed';
  await pauseAndEnter('target',idle.ports);
  const busy=fixture();busy.read().media_output={target:'local',busy:true};
  await assert.rejects(pauseAndEnter('target',busy.ports),/cast/);assert.equal(busy.calls.length,0);
});

test('failed native admission releases only its own lease and restores paused Host state',async()=>{
  const {ports,calls}=fixture();ports.open=async()=>{throw Error('native failed');};
  await assert.rejects(pauseAndEnter('target',ports),/native failed/);
  assert.deepEqual(calls.slice(-2),[['/api/host/remote-mode','end'],['renderer','restore']]);
  const superseded=fixture();superseded.ports.open=async()=>{superseded.read().remote_mode={active:true,lease_id:'new-lease'};throw Error('stale');};
  await assert.rejects(pauseAndEnter('target',superseded.ports),/stale/);
  assert.equal(superseded.calls.some(([,action])=>action==='end'),false);
});

test('an ambiguous begin reply releases only the exact committed attempt, never a foreign or later lease',async()=>{
  const committed=fixture(),post=committed.ports.post;
  committed.ports.post=async(path,body)=>{const result=await post(path,body);if(body.action==='begin')throw Error('lost reply');return result;};
  await assert.rejects(pauseAndEnter('target',committed.ports),/lost reply/);
  assert.deepEqual(committed.calls.slice(-2),[['/api/host/remote-mode','end'],['renderer','restore']]);
  assert.equal(committed.read().remote_mode.active,false);
  assert.equal(committed.calls.some(([name])=>name==='native'),false);
  for(const replacement of [null,{document_id:'c'.repeat(32)},{client_id:'another-client'},{attempt_id:'c'.repeat(32)}]){
    const other=fixture(),original=other.ports.post;
    other.ports.post=async(path,body)=>{
      if(body.action!=='begin')return original(path,body);
      if(replacement){await original(path,body);Object.assign(other.read().remote_mode,replacement);}
      throw Error('lost reply');
    };
    await assert.rejects(pauseAndEnter('target',other.ports),/lost reply/);
    assert.equal(other.calls.some(([,action])=>action==='end'),false,JSON.stringify(replacement));
    assert.equal(other.calls.some(([name])=>name==='renderer'),false,JSON.stringify(replacement));
  }
});

test('cancelling an unconfirmed retirement releases this attempt without presenting or cancelling the retirement fence',async()=>{
  const {ports,calls}=fixture(),controller=new AbortController();
  let retirementResolve,started;
  const retirement=new Promise(resolve=>{retirementResolve=resolve;});
  const waiting=new Promise(resolve=>{started=resolve;});
  ports.signal=controller.signal;
  ports.suspend=()=>{calls.push(['renderer','waiting']);started();return retirement;};
  const work=pauseAndEnter('target',ports);await waiting;controller.abort();
  await assert.rejects(work,{name:'AbortError'});
  assert.equal(calls.some(([name])=>name==='native'),false);
  assert.deepEqual(calls.slice(-2),[['/api/host/remote-mode','end'],['renderer','restore']]);
  // The real teardown is still pending and may settle independently later.
  let retired=false;retirement.then(()=>{retired=true;});await Promise.resolve();assert.equal(retired,false);
  retirementResolve();await retirement;
  assert.equal(calls.some(([name])=>name==='native'),false);
});

test('cancelling after native open waits for the native terminal receipt before restoring Host',async()=>{
  const {ports,calls}=fixture(),controller=new AbortController(),original=ports.open;
  let release,started;
  const waiting=new Promise(resolve=>{started=resolve;});
  ports.signal=controller.signal;
  ports.open=(target,id,signal)=>{assert.equal(signal,controller.signal);started();return new Promise(resolve=>{release=async()=>resolve(await original(target,id));});};
  const work=pauseAndEnter('target',ports);await waiting;controller.abort();await Promise.resolve();
  assert.equal(calls.some(([,action])=>action==='end'||action==='restore'),false);
  await release();await assert.rejects(work,{name:'AbortError'});
  assert.equal(calls.at(-1)[1],'restore');
  assert.equal(calls.some(([,action])=>action==='end'),false,'native already owns the acknowledged release');
});

test('isolated native Remote uses ephemeral WK storage and no Host script or message handler',()=>{
  const native=readFileSync(new URL('../src-tauri/src/ios_remote.rs',import.meta.url),'utf8');
  assert.match(native,/WKWebsiteDataStore::nonPersistentDataStore/);
  assert.match(native,/setUserContentController\(&WKUserContentController::new/);
  assert.doesNotMatch(native,/addScriptMessageHandler|WKUserScript|evaluateJavaScript:|callAsyncJavaScript|tauri::|initialization_script/);
  // One fixed main-frame read, with no native values or dynamic source.
  assert.equal(native.match(/evaluate_script/g)?.length,1);
  assert.match(native,/evaluate_script\(&NSString::from_str\(READ_THEME\), Some\(&done\)\)/);
  assert.equal(native.match(/const READ_THEME: &str = "([^"]+)"/)?.[1],
    "(()=>{switch(document.documentElement.dataset.theme){case 'light':return 'light';case 'dark':return 'dark';case 'blue':return 'blue';default:return ''}})()");
  assert.match(native,/epoch != ui.epoch.get\(\)/);
  assert.match(native,/controller.stop_sampling\(\)/);
  assert.match(native,/targetFrame\(\).*isMainFrame/s);
  assert.match(native,/isForMainFrame\(\).*canShowMIMEType/s);
  // The mark of a Remote view without file downloads, known to every peer Host since the Android App.
  assert.match(native,/setApplicationNameForUserAgent\(Some\(&NSString::from_str\("bilikaraRemoteMode\/1"\)\)\)/);
  // Only a tapped https link of the main frame leaves, for the system browser.
  assert.match(native,/WKNavigationType::LinkActivated/);
  assert.match(native,/qr_web_url\(&url\.to_string\(\)\)\)\s*\.filter\(\|url\| url\.scheme\(\) == "https"\)/);
  const navigation=readFileSync(new URL('../src-tauri/src/mobile_navigation.rs',import.meta.url),'utf8');
  assert.match(navigation,/matches!\(url\.path\(\), "\/" \| "\/index\.html"\)/);
});

test('LAN ATS exceptions remain explicit and global insecure loading remains disabled',()=>{
  const plist=readFileSync(new URL('../src-tauri/Info.ios.plist',import.meta.url),'utf8');
  for(const key of ['NSAllowsArbitraryLoads','NSAllowsArbitraryLoadsInWebContent','NSAllowsArbitraryLoadsForMedia'])assert.match(plist,new RegExp(`<key>${key}</key><false/>`));
  assert.match(plist,/<key>NSAllowsLocalNetworking<\/key><true\/>/);
  for(const cidr of ['10.0.0.0/8','172.16.0.0/12','192.168.0.0/16','169.254.0.0/16','100.64.0.0/10'])assert.ok(plist.includes(`<key>${cidr}</key>`));
});


test('retired-document continuations cannot restore or end a new document lease after BFCache-style renewal',async()=>{
  for(const phase of ['native-return','lost-begin']){
    const {ports,calls,read}=fixture();let document=ports.documentId;
    const scope=documentScope(()=>document),owner=scope.capture();ports.isCurrent=()=>scope.current(owner);
    let complete,started;const waiting=new Promise(resolve=>{started=resolve;});
    if(phase==='native-return')ports.open=()=>new Promise(resolve=>{complete=resolve;started();});
    else {const post=ports.post;ports.post=async(path,body)=>{
      const result=await post(path,body);if(body.action!=='begin')return result;
      return new Promise((_resolve,reject)=>{complete=()=>reject(Error('lost reply'));started();});
    };}
    const work=pauseAndEnter('target',ports);await waiting;
    scope.retire();document='c'.repeat(32);scope.resume();const replacement=scope.capture();
    assert.equal(scope.current(owner),false);assert.equal(scope.current(replacement),true);
    const newMode={active:true,lease_id:'new-lease',document_id:document,client_id:ports.clientId,attempt_id:'d'.repeat(32)};
    read().remote_mode=newMode;
    if(phase==='native-return')complete({status:'returned',restored:true,checkpoint,snapshot:snapshot()});else complete();
    await assert.rejects(work,phase==='native-return'?{name:'AbortError'}:/lost reply/);
    assert.equal(calls.some(([,action])=>action==='end'||action==='restore'),false,phase);
    assert.deepEqual(read().remote_mode,newMode);assert.equal(scope.current(replacement),true);
  }
});

test('a check of this phone or of a receiver ends by itself, a cast stays the user\'s',async()=>{
  const run=async({start,settle,refuse})=>{
    const f=fixture(),{ports,calls}=f,post=ports.post;let asked=0;
    start(f.read());
    ports.post=async(path,body)=>{
      if(!['/api/player/output','/api/cast/self-test/cancel'].includes(path))return post(path,body);
      calls.push([path,body.target??body.generation]);
      if(refuse&&!asked++)throw Object.assign(Error('busy'),{status:409});
      settle(f.read());return {};
    };
    await pauseAndEnter('target',ports);return calls.map(([name,what])=>what===undefined?name:`${name} ${what}`);
  };
  const entered=['room stop','/api/host/remote-mode begin','renderer retired','native open','renderer restore'];
  const local={start:s=>{s.media_output={target:'native',requested_target:'native',busy:false};s.cast.pipeline_running=true;s.cast.busy=true;},
    settle:s=>{s.media_output={target:'local',requested_target:'local',busy:false};s.cast.pipeline_running=false;s.cast.busy=false;}};
  assert.deepEqual(await run(local),['/api/player/control pause','/api/player/output local',...entered]);
  assert.deepEqual(await run({...local,refuse:true}),['/api/player/control pause','/api/player/output local','/api/player/output local',...entered],'an output that is just starting is asked again');
  const test={start:s=>{Object.assign(s.cast,{phase:'playing',busy:true,connected:true,owns_playback:true,self_test:{running:true,generation:4}});},
    settle:s=>{Object.assign(s.cast,{phase:'idle',busy:false,connected:false,owns_playback:false,self_test:{running:false,generation:4}});}};
  assert.deepEqual(await run(test),['/api/cast/self-test/cancel 4','/api/player/control pause',...entered]);
  await assert.rejects(run({...test,settle:s=>{s.cast.self_test.running=false;}}),/^Error: cast$/,'what goes on after the test is a cast');
  const f=fixture();Object.assign(f.read().cast,{phase:'connected',connected:true});
  await assert.rejects(pauseAndEnter('target',f.ports),/^Error: cast$/);assert.deepEqual(f.calls,[],'a cast is left alone');
  const stuck=fixture();stuck.read().media_output={target:'native',requested_target:'local',busy:true};let time=0;
  await assert.rejects(pauseAndEnter('target',{...stuck.ports,now:()=>time+=5000}),/^Error: check$/);
});
