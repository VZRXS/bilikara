import {createRequire} from 'node:module';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import vm from 'node:vm';
import test from 'node:test';

// Component behavior only; actual CSS visibility/navigation is checked by the
// existing real-Host media_output_browser suite.
function fixture(initial={}) {
  class Node {
    constructor(){this.dataset={};this.attrs=new Map();this.children=new Map();this.listeners={};this.classList={add(){}};this.hidden=false;this.disabled=false;this.textContent='';}
    querySelector(key){if(!this.children.has(key))this.children.set(key,new Node());return this.children.get(key);}
    setAttribute(key,value){this.attrs.set(key,value);}
    removeAttribute(key){this.attrs.delete(key);}
    hasAttribute(key){return this.attrs.has(key);}
    // Keep direct child order separate from the selector cache so that
    // moving the pipeline action preserves its identity and listeners.
    childNodes=[];
    insertBefore(node,reference){
      if(node.parentElement){
        const siblings=node.parentElement.childNodes;
        const previous=siblings.indexOf(node);
        assert.ok(previous>=0);
        siblings.splice(previous,1);
      }
      const index=reference===null?this.childNodes.length:this.childNodes.indexOf(reference);
      assert.ok(index>=0,'insertBefore requires a direct child');
      this.childNodes.splice(index,0,node);
      node.parentElement=this;
      for(const name of (node.className||'').split(/\s+/).filter(Boolean))this.children.set('.'+name,node);
      return node;
    }
    remove(){const siblings=this.parentElement?.childNodes;if(siblings)siblings.splice(siblings.indexOf(this),1);this.parentElement=null;}
    append(...nodes){for(const node of nodes)this.insertBefore(node,null);}
    prepend(node){this.insertBefore(node,this.childNodes[0]??null);}
    addEventListener(key,fn){this.listeners[key]=fn;}
    click(){if(!this.disabled)this.listeners.click?.();}
    getClientRects(){return this.hidden||this.parentElement?.hidden?[]:[{}];}
  }
  const root=new Node(),page=new Node(),errors=[],observers=new Set(),scanButton=new Node(),scanTool=new Node(),scans=[],created=[];
  // Where the menu and Settings keep the switch and the check of this machine.
  const places={heading:new Node(),pipeline:new Node()};
  root.parentElement=page;root.dataset.mediaOutput='settings';
  // The real #cast-open already owns local camera / Remote invitation /
  // authorization and connected management. The output component must reuse it.
  scanButton.closest=selector=>selector==='.cast-scan-tool'?scanTool:null;
  scanButton.addEventListener('click',()=>scans.push('existing-scan-flow'));
  root.querySelector('select').options=[new Node(),new Node()];root.querySelector('.media-output-mode').firstElementChild=new Node();
  let leave=()=>{};
  const context={BilikaraNativeOutput:{decoderKind:()=> 'mse'},document:{documentElement:page,addEventListener:(key,fn)=>{if(key==='visibilitychange')leave=fn;},querySelectorAll:selector=>selector==='[data-media-output]'?[root]:[],querySelector:selector=>({'#cast-settings .cast-heading':places.heading})[selector]??null,getElementById:id=>({'cast-open':scanButton,'cast-pipeline-row':places.pipeline})[id]??null,createElement:()=>{const node=new Node();created.push(node);return node;}},getComputedStyle:()=>({visibility:'visible'}),
    MutationObserver:class{constructor(fn){this.fn=fn;}observe(){observers.add(this);}disconnect(){observers.delete(this);}}};
  context.BilikaraExportGuard=createRequire(import.meta.url)('../static/export-guard.js');
  context.window=context;vm.runInNewContext(readFileSync(new URL('../static/media-output.js',import.meta.url),'utf8'),context);
  const options={host:true,t:key=>key,onError:key=>errors.push(key),request:async()=>{throw Error('request failed');}};
  let data={...initial,media_output:{target:'local',requested_target:'local',status:'authorized',authorized:true,available:true,can_manage:true,offset_mode:'splice',busy:false,...initial.media_output}};
  const sync=patch=>{data={...data,...patch};context.BilikaraMediaOutput.sync(data,options);};sync();
  return {root,page,places,options,errors,away:hidden=>{context.document.hidden=hidden;leave();},sync,scanButton,scans,created,setDecoder:kind=>{context.BilikaraNativeOutput=kind?{decoderKind:()=>kind}:undefined;},output:patch=>sync({media_output:{...data.media_output,...patch}}),
    node:key=>root.querySelector(key),status:()=>root.querySelector('.media-output-status').textContent,
    fail:async()=>{await root.querySelector('.media-output-toggle').listeners.change();await new Promise(resolve=>setImmediate(resolve));},
    visibility:()=>{for(const observer of [...observers])observer.fn();}};
}

test('IOS-R2-04b retains actionable failure across progress, revisions and localization; relevant recovery retires it',async()=>{
  const f=fixture();await f.fail();assert.equal(f.status(),'mediaOutput.actionFailed');
  assert.deepEqual(f.errors,['ktv.error.failed'],'a request that failed says so, not that the output stopped');
  assert.equal(f.node('.media-output-error').textContent,'ktv.error.failed');
  f.sync({state_revision:2});f.output({position:12,measured_adjust_latency_ms:20,busy:false});
  assert.equal(f.status(),'mediaOutput.actionFailed');
  f.options.t=key=>'translated:'+key;f.sync();assert.equal(f.status(),'translated:mediaOutput.actionFailed');
  f.output({target:'native',status:'streaming'});assert.equal(f.status(),'translated:mediaOutput.pipelinePreview');
  assert.equal(f.node('.media-output-error').hidden,true);
});

test('IOS-R2-04b retry success clears local failure while server failures retain their existing owner',async()=>{
  const f=fixture();await f.fail();f.options.request=async()=>({});await f.fail();
  assert.equal(f.node('.media-output-error').hidden,true);
  f.output({status:'error',last_error:'cast_output_codec'});
  assert.equal(f.node('.media-output-error').hidden,false);assert.equal(f.node('.media-output-error').textContent,'mediaOutput.codec');
  f.page.hidden=true;f.visibility();f.page.hidden=false;f.sync();
  assert.equal(f.node('.media-output-error').hidden,false,'navigation does not erase authoritative backend errors');
});

test('a composited cast that passes over an unsupported song says why and offers no output retry',()=>{
  const f=fixture();
  const reason='cast_media_unsupported_codec';
  f.output({target:'cast',requested_target:'cast',status:'streaming',pipeline_level:'L2',last_error:reason});
  assert.equal(f.node('.media-output-error').hidden,false);
  assert.equal(f.node('.media-output-error').textContent,'cast.error.'+reason);
  assert.equal(f.node('.media-output-retry').hidden,true,'the output itself goes on');
  f.output({last_error:null});
  assert.equal(f.node('.media-output-error').hidden,true);
});

test('a song that only the Host plays keeps the switch on, says so once and is no failure',async()=>{
  const f=fixture(),notices=[],requests=[];
  f.options.onNotice=(text,failed)=>notices.push([text,failed]);
  f.options.request=async(...args)=>{requests.push(args);return {};};
  const aside={target:'local',requested_target:'cast',status:'error',last_error:'cast_local_only',
    failure:{code:'cast_local_only',stage:'media_preparation'}};
  f.sync({current_item:{id:'one'},media_output:{target:'local',requested_target:'local',status:'authorized',
    authorized:true,available:true,can_manage:true,busy:false,...aside}});
  const toggle=f.node('.media-output-toggle');
  assert.equal(toggle.checked,true);assert.equal(toggle.disabled,false);
  assert.equal(f.status(),'cast.error.cast_local_only');
  assert.equal(f.node('.media-output-status').hidden,false);
  assert.equal(f.node('.media-output-error').hidden,true);
  assert.equal(f.node('.media-output-retry').hidden,true);
  // Only the switch turns the output off for the songs after it as well.
  toggle.checked=false;await toggle.listeners.change();
  assert.match(JSON.stringify(requests),/"local"/);assert.doesNotMatch(JSON.stringify(requests),/"cast"/);
  f.output({requested_target:'local',status:'authorized',last_error:null,failure:null});
  assert.equal(toggle.checked,false);
  assert.ok(!notices.some(([,failed])=>failed));
});

test('IOS-R2-04b closing/re-entering a group and disabling output retire only its temporary error',async()=>{
  const f=fixture();await f.fail();f.page.hidden=true;f.visibility();f.page.hidden=false;f.sync();
  assert.equal(f.node('.media-output-error').hidden,true);assert.notEqual(f.status(),'mediaOutput.actionFailed');
  await f.fail();f.sync({media_output:null});f.output({target:'local',status:'stopped',can_manage:true});
  assert.equal(f.node('.media-output-error').hidden,true);
});

test('IOS-R2-04b a pending failure after closing/re-entering still reaches the toast without reviving the group error',async()=>{
  const f=fixture();let reject;f.options.request=()=>new Promise((_,r)=>{reject=r;});
  const toggle=f.node('.media-output-toggle');toggle.listeners.change();assert.equal(toggle.disabled,true);assert.equal(toggle.hasAttribute('aria-busy'),true);
  toggle.listeners.change();f.page.hidden=true;f.visibility();f.page.hidden=false;f.sync();
  reject({code:'cast_output_backend_unavailable'});await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(f.errors,['mediaOutput.backendUnavailable']);assert.equal(toggle.disabled,false);assert.equal(toggle.hasAttribute('aria-busy'),false);
  assert.equal(f.node('.media-output-error').hidden,true);assert.notEqual(f.status(),'mediaOutput.actionFailed');
});

test('IOS-R2-04b data hiding a pending group retires late failure before subsequent navigation',async()=>{
  const f=fixture();let reject;f.options.request=()=>new Promise((_,r)=>{reject=r;});
  f.node('.media-output-toggle').listeners.change();
  f.sync({media_output:null});assert.equal(f.root.hidden,true);
  f.output({target:'local',requested_target:'local',status:'authorized',authorized:true,available:true,can_manage:true,busy:false});
  assert.equal(f.root.hidden,false);
  reject(Error('late failure'));await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(f.errors,['ktv.error.failed'],'the failure still reaches its toast owner');
  f.page.hidden=true;f.visibility();f.page.hidden=false;f.sync();
  assert.equal(f.node('.media-output-error').hidden,true);assert.notEqual(f.status(),'mediaOutput.actionFailed');
});

for(const available of [false,true])test(`R8 14.3 disconnected scan entry remains usable with companion available=${available}`,async()=>{
  const f=fixture(),requests=[];f.options.request=async(...args)=>requests.push(args);
  f.output({authorized:false,available,status:'local'});
  assert.equal(f.scanButton.hasAttribute('data-media-output-add-device'),true);
  assert.equal(f.scanButton.hidden,false);assert.equal(f.scanButton.disabled,false);
  assert.equal(f.status(),'mediaOutput.status.notConnected');
  assert.equal(f.node('.media-output-status').hidden,true,'Tools heading owns the ordinary connection summary');
  const toggle=f.node('.media-output-toggle');
  assert.equal(toggle.checked,false);assert.equal(toggle.disabled,true);
  assert.match(toggle.attrs.get('aria-label'),/mediaOutput.status.notConnected/);
  assert.equal(f.node('.media-output-targets').title,'mediaOutput.status.notConnected');
  toggle.checked=true;await f.fail();
  assert.equal(toggle.checked,false);assert.deepEqual(requests,[]);assert.deepEqual(f.scans,[],'switch never opens Scan/Manage');
  f.scanButton.click();assert.deepEqual(f.scans,['existing-scan-flow'],'entry retains the original scan handler');
  assert.deepEqual(requests,[],'entry does not claim an output target');
});

test('R8 14.3 connected devices retain their original action and explicit output switching',async()=>{
  const f=fixture(),requests=[];f.options.request=async(...args)=>requests.push(args);
  f.output({authorized:false,status:'local'});
  f.output({authorized:true,status:'authorized'});
  assert.equal(f.scanButton.hasAttribute('data-media-output-add-device'),false,'no disconnected entry after connection');
  assert.equal(f.scanButton.hidden,false,'the original Manage/Disconnect action remains mounted');
  const toggle=f.node('.media-output-toggle');assert.equal(toggle.disabled,false);
  toggle.checked=true;await f.fail();
  assert.equal(requests.length,1);assert.equal(requests[0][0],'/api/player/output');
  assert.equal(requests[0][1].target,'cast');assert.equal(requests[0][1].experimental,true);
  assert.deepEqual(f.scans,[]);
});

test('Remote keeps output visible while the receiver volume reports reconnecting',()=>{
  const f=fixture();f.options.host=false;
  f.output({target:'local',authorized:false,can_manage:false,status:'stopped',
    receiver_volume:{reconnecting:true}});
  assert.equal(f.root.hidden,false);
  assert.equal(f.status(),'mediaOutput.volumeReconnecting');
  assert.equal(f.node('.media-output-error').hidden,true);
  assert.equal(f.node('.media-output-targets').hidden,true);
  f.output({receiver_volume:null,last_error:'cast_output_interrupted'});
  assert.equal(f.root.hidden,true,'generic interruption does not prove retries were exhausted');
});

test('the connected empty room shows the waiting status after natural EOF',()=>{
  const f=fixture();
  f.output({target:'local',requested_target:'cast',authorized:true,status:'waiting',last_error:null});
  assert.equal(f.status(),'mediaOutput.status.waiting');
  assert.equal(f.node('.media-output-status').hidden,false);
  assert.equal(f.node('.media-output-error').hidden,true);
});

for(const host of [true,false])test(`waiting and failed cache are visible with local playback ownership (host=${host})`,()=>{
  const f=fixture();f.options.host=host;
  for(const reason of ['cache','cache_failed','song']){
    f.output({target:'local',requested_target:'cast',authorized:true,status:'waiting',waiting_reason:reason,last_error:reason==='cache_failed'?'cast_cache_failed':null});
    assert.equal(f.root.hidden,false);
    assert.equal(f.node('.media-output-status').hidden,false);
    assert.equal(f.status(),`cast.waiting.${reason}`);
    assert.equal(f.node('.media-output-toggle').checked,true);
  }
});

test('local output shows each automatic retry and the exhaustion error',()=>{
  const f=fixture();
  f.output({target:'local',authorized:false,status:'error'});
  f.options.t=(key,values)=>values?.attempt?`${key} ${values.attempt}/${values.limit}`:key;
  for(const attempt of [1,2,3]){
    f.sync({player_status:{is_paused:false},cast:{auto_reconnect:{attempt,limit:3}}});
    assert.equal(f.status(),`cast.autoReconnect ${attempt}/3`);
    assert.equal(f.node('.media-output-status').hidden,false);
    assert.equal(f.node('.media-output-error').hidden,true);
  }
  f.sync({cast:{auto_reconnect:null,error_code:'cast_reconnect_exhausted'}});
  assert.equal(f.node('.media-output-error').hidden,false);
  assert.equal(f.node('.media-output-error').textContent,'cast.error.cast_reconnect_exhausted');
});

test('a TV that stayed stopped is named when the cast ends, and not before',()=>{
  const f=fixture();
  f.output({target:'local',requested_target:'local',status:'error',authorized:false,last_error:'cast_output_interrupted'});
  const cast={phase:'recovering',connected:false,error_code:'cast_transport_stopped'};
  f.sync({player_status:{is_paused:false},cast:{...cast,auto_reconnect:{attempt:3,limit:3}}});
  assert.equal(f.status(),'cast.autoReconnect');assert.equal(f.node('.media-output-error').hidden,true);
  f.sync({cast:{...cast,auto_reconnect:null}});
  assert.equal(f.node('.media-output-error').hidden,false);
  assert.equal(f.node('.media-output-error').textContent,'cast.error.cast_transport_stopped');
});

test('after an iPhone left the App a lost cast names that reason, once and for a minute',()=>{
  for(const platform of ['ios','android']){
    const f=fixture({cast:{phase:'active'}}),notices=[];f.page.dataset.hostPlatform=platform;
    f.options.onNotice=message=>notices.push(message);
    const lose=id=>{f.output({target:'local',requested_target:'local',status:'error',authorized:false,recovery:{id,phase:'recovering',remaining_ms:9000,retry_available:false}});
      f.sync({player_status:{is_paused:false},cast:{phase:'recovering',auto_reconnect:{attempt:1,limit:3}}});};
    const play=()=>{f.output({target:'cast',requested_target:'cast',status:'streaming',authorized:true,recovery:null});f.sync({cast:{phase:'active'}});};
    play();f.away(true);f.away(false);lose(1);
    assert.deepEqual(notices,[platform==='ios'?'cast.lostAway':'cast.lostPlaying'],platform);
    // A later loss with the App on the screen is the TV's.
    play();lose(2);assert.equal(notices.at(-1),'cast.lostPlaying');
    // Left without a cast: nothing of it was lost by leaving.
    f.away(true);f.away(false);play();lose(3);assert.equal(notices.at(-1),'cast.lostPlaying');
  }
});

test('a TV that stayed stopped is named when the cast ends, and not before',()=>{
  const f=fixture();
  f.output({target:'local',requested_target:'local',status:'error',authorized:false,last_error:'cast_output_interrupted'});
  const cast={phase:'recovering',connected:false,error_code:'cast_transport_stopped'};
  f.sync({player_status:{is_paused:false},cast:{...cast,auto_reconnect:{attempt:3,limit:3}}});
  assert.equal(f.status(),'cast.autoReconnect');assert.equal(f.node('.media-output-error').hidden,true);
  f.sync({cast:{...cast,auto_reconnect:null}});
  assert.equal(f.node('.media-output-error').hidden,false);
  assert.equal(f.node('.media-output-error').textContent,'cast.error.cast_transport_stopped');
});

test('a lost TV says where the song plays now, once as a toast and then in the group',()=>{
  const f=fixture(),notices=[],recovery={id:7,phase:'recovering',remaining_ms:9000,retry_available:false};
  f.options.onNotice=message=>notices.push(message);
  f.output({target:'cast',requested_target:'cast',status:'error',last_error:'cast_output_interrupted'});
  f.sync({cast:{phase:'recovering',error_code:'cast_receiver_unreachable'}});
  assert.equal(f.status(),'cast.receiverSilent','the TV may still answer within the recovery window');
  assert.equal(f.node('.media-output-error').hidden,true);
  f.sync({cast:{phase:'recovering',error_code:'cast_transport_stopped'}});
  assert.equal(f.status(),'mediaOutput.status.error','a TV that answers and stopped keeps its own message');
  // Rust hands the song back with its play state before this page has reported it.
  const cast=(attempt,more)=>({phase:'recovering',auto_reconnect:{attempt,limit:3},...more});
  f.output({target:'local',requested_target:'local',status:'error',authorized:false,recovery});
  f.sync({player_status:{is_paused:true},cast:cast(1,{resume_pending:true,resume:{is_paused:false}})});
  assert.equal(f.status(),'cast.autoReconnect');
  f.sync({player_status:{is_paused:false},cast:{phase:'connecting'}});
  f.sync({cast:cast(2)});assert.equal(f.status(),'cast.autoReconnect');
  assert.deepEqual(notices,['cast.lostPlaying'],'one toast for one loss');
  f.sync({cast:{phase:'waiting_network',error_code:'cast_receiver_unreachable'}});
  assert.equal(f.status(),'cast.lostPlaying');assert.equal(f.node('.media-output-error').hidden,true);
  f.output({recovery:{...recovery,id:8}});
  f.sync({player_status:{is_paused:true},cast:cast(1,{resume_pending:true,resume:{is_paused:true}})});
  assert.equal(f.status(),'cast.autoReconnectPaused');
  assert.deepEqual(notices,['cast.lostPlaying','cast.lostPaused']);
  f.options.host=false;f.output({can_manage:false});f.sync({cast:undefined,player_status:{is_paused:false}});
  assert.equal(f.root.hidden,false);assert.equal(f.status(),'cast.lostRemotePlaying');
  f.output({recovery:null});assert.equal(f.root.hidden,true);
});

test('R8 14.3 an active standalone pipeline can still return to local without opening device management',async()=>{
  const f=fixture(),requests=[];f.options.request=async(...args)=>requests.push(args);
  f.output({authorized:false,target:'native',status:'streaming'});
  const toggle=f.node('.media-output-toggle'),stop=f.node('.media-output-pipeline-test');
  assert.equal(stop.parentElement,f.places.pipeline,'the check of this machine is a setting');
  assert.equal(f.node('.media-output-targets').parentElement,f.places.heading,'the switch stands beside the menu\'s title');
  assert.equal(f.node('.media-output-mode').parentElement,null,'the delay setting belongs to the connected device');
  assert.equal(toggle.disabled,true);assert.equal(toggle.checked,false);
  assert.equal(stop.hidden,false);assert.equal(stop.textContent,'mediaOutput.pipelineStop');
  stop.click();stop.click();await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(requests.map(request=>request[1].target),['local']);assert.deepEqual(f.scans,[]);
});

test('R8 14.3 disconnected status is localized in all three supported languages',()=>{
  const {languages}=JSON.parse(readFileSync(new URL('../static/i18n.json',import.meta.url),'utf8'));
  for(const [language,label] of [['zh','未连接设备'],['en','Not connected'],['ja','機器未接続']]){
    assert.equal(languages[language]['mediaOutput.status.notConnected'],label);
  }
});

test('standalone pipeline action starts native explicitly, guards duplicates, and can return to local',async()=>{
  const f=fixture(),requests=[];let release;
  f.options.request=(...args)=>{requests.push(args);return new Promise(resolve=>{release=resolve;});};
  f.output({authorized:false,target:'local',available:true});
  const button=f.node('.media-output-pipeline-test'),toggle=f.node('.media-output-toggle');
  assert.equal(button.hidden,false);assert.equal(button.disabled,false);
  assert.equal(button.textContent,'mediaOutput.pipelineTest');
  assert.equal(toggle.checked,false);assert.equal(toggle.disabled,true);
  button.click();button.click();
  assert.equal(requests.length,1);assert.equal(requests[0][0],'/api/player/output');
  assert.equal(requests[0][1].target,'native');assert.equal(requests[0][1].experimental,true);
  assert.equal(button.disabled,true);assert.equal(button.hasAttribute('aria-busy'),true);
  assert.equal(button.textContent,'mediaOutput.working');assert.deepEqual(f.scans,[]);
  release();await new Promise(resolve=>setImmediate(resolve));
  assert.equal(button.hasAttribute('aria-busy'),false);assert.equal(button.disabled,false);
  f.output({target:'native',status:'streaming'});assert.equal(button.hidden,false);
  assert.equal(toggle.checked,false);assert.equal(toggle.disabled,true);
  button.click();assert.equal(requests[1][1].target,'local');
  release();await new Promise(resolve=>setImmediate(resolve));
});

for(const [available,decoder] of [[false,'mse'],[true,'unavailable'],[true,null]])test(`standalone action is absent without companion/decoder: ${available}/${decoder}`,async()=>{
  const f=fixture(),requests=[];f.options.request=async(...args)=>requests.push(args);f.setDecoder(decoder);
  f.output({authorized:false,target:'local',available});
  const button=f.node('.media-output-pipeline-test');assert.equal(button.hidden,true);
  button.click();await new Promise(resolve=>setImmediate(resolve));assert.deepEqual(requests,[]);
  assert.equal(f.node('.media-output-toggle').disabled,true);assert.equal(f.node('.media-output-toggle').checked,false);
  assert.equal(f.node('.media-output-note').textContent,available?'mediaOutput.decoderUnavailable':'mediaOutput.backendUnavailable');
});

test('standalone action is absent when connected, rechecks capability, and keeps failure ownership',async()=>{
  const f=fixture(),button=f.node('.media-output-pipeline-test');assert.equal(button.hidden,true);
  f.output({authorized:false});assert.equal(button.hidden,false);
  f.output({authorized:true});assert.equal(button.hidden,true);
  f.output({authorized:false});f.setDecoder('unavailable');button.click();
  await new Promise(resolve=>setImmediate(resolve));assert.deepEqual(f.errors,[],'lost decoder is checked before starting');
  f.setDecoder('native');f.sync();button.click();await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(f.errors,['ktv.error.failed']);assert.equal(button.hasAttribute('aria-busy'),false);
  assert.equal(f.node('.media-output-toggle').checked,false);assert.equal(f.node('.media-output-toggle').disabled,true);
});

test('standalone backend refusal leaves the test and receiver entry usable and names the local preview',async()=>{
  const f=fixture(),requests=[];
  f.output({target:'local',authorized:false,available:true});
  f.options.request=async(path,body)=>{
    requests.push([path,body.target,body.experimental]);
    throw {code:'cast_output_backend_unavailable'};
  };
  const action=f.node('.media-output-pipeline-test');
  action.click();await new Promise(resolve=>setImmediate(resolve));
  assert.deepEqual(requests,[['/api/player/output','native',true]]);
  assert.deepEqual(f.errors,['mediaOutput.standaloneUnavailable']);
  assert.equal(action.hidden,false);assert.equal(action.disabled,false);
  const toggle=f.node('.media-output-toggle');
  assert.equal(toggle.checked,false);assert.equal(toggle.disabled,true);
  f.scanButton.click();assert.deepEqual(f.scans,['existing-scan-flow']);
  f.output({authorized:true});
  toggle.checked=true;
  await f.fail();
  assert.deepEqual(requests.at(-1),['/api/player/output','cast',true]);
  assert.deepEqual(f.errors,['mediaOutput.standaloneUnavailable','mediaOutput.backendUnavailable']);
});

test('standalone action has an explicit three-language test label',()=>{
  const {languages}=JSON.parse(readFileSync(new URL('../static/i18n.json',import.meta.url),'utf8'));
  for(const [language,label] of [['zh','检测本机'],['en','Check this device'],['ja','この端末を確認']]){
    assert.equal(languages[language]['mediaOutput.pipelineTest'],label);
    assert.notEqual(languages[language]['mediaOutput.standaloneUnavailable'],undefined);
  }
});

test('the info tip lists receiver capabilities, what the picture lacks and a composited fallback',()=>{
  const f=fixture(),caps=()=>f.created.find(node=>node.className==='media-output-capabilities');
  assert.equal(caps().hidden,true,'nothing while local');
  f.output({target:'cast',status:'streaming',picture:'composited',composite_reason:'receiver_live_unsupported',
    receiver_capabilities:{declared:{ts:'yes',h264:'unknown',mpeg2:'no',mp4:'no',live:'yes'},composited_codec:'mpeg2',missing:{pure:[],composited:['mpeg2']}}});
  const [line,missing,reason]=caps().textContent.split('\n');
  assert.equal(line,'cast.capability.title · cast.capability.ts ✓ · cast.capability.h264 ? · cast.capability.mpeg2 ✗ · cast.capability.mp4 ✗ · cast.capability.live ✓');
  assert.equal(missing,'cast.capability.missing');
  assert.equal(reason,'receiver_live_unsupported','an untranslated reason stays readable');
  assert.equal(caps().hidden,false);
  f.options.t=key=>({'cast.capability.missing':'Missing: {list}','cast.capability.mpeg2':'MPEG-2','cast.compositeRefused.receiver_live_unsupported':'Fell back'})[key]??key;
  f.output({picture:'pure'});
  assert.deepEqual(caps().textContent.split('\n').slice(1),['Fell back'],'pure media lacks nothing here');
  f.output({picture:'composited',composite_reason:null});
  assert.equal(caps().textContent.split('\n')[1],'Missing: MPEG-2');
  f.output({target:'local'});assert.equal(caps().hidden,true);
});


test('file delivery shows a pending regeneration and confirms each committed rebuild once',()=>{
  const f=fixture(), notices=[];
  f.options.onNotice=message=>notices.push(message);
  f.options.t=(key,args)=>args?`${key} ${JSON.stringify(args)}`:key;
  const applied=(sequence,offset,key,item='song-a')=>({sequence,item_id:item,av_offset_ms:offset,key_shift:key});
  f.sync({current_item:{id:'song-a'}});
  f.output({target:'cast',requested_target:'cast',status:'streaming',delivery_mode:'file',file_regenerating:false,file_settings:{av_offset_ms:0,key_shift:0},file_applied:null});
  assert.equal(f.status(),'mediaOutput.status.streaming');
  f.output({file_regenerating:true});
  assert.equal(f.status(),'mediaOutput.fileRegenerating');
  assert.deepEqual(notices,[]);
  // Rust committed the rebuild: confirm its own settings once.
  f.output({file_regenerating:false,file_settings:{av_offset_ms:200,key_shift:-1},file_applied:applied(1,200,-1)});
  assert.equal(f.status(),'mediaOutput.status.streaming');
  assert.deepEqual(notices,['mediaOutput.fileApplied {"offset":"+200","key":"-1"}']);
  // Repeated snapshots of the same rebuild do not repeat it.
  f.output({state_revision:9});
  f.sync({state_revision:10});
  assert.equal(notices.length,1,'one confirmation per committed rebuild');
  // An edit undone within the debounce: pending ends, nothing was committed.
  f.output({file_regenerating:true});
  f.output({file_regenerating:false});
  assert.equal(notices.length,1,'a cancelled edit is not a confirmation');
  // Edited while paused, rebuilt on Play: pending never showed, still confirmed.
  f.output({status:'paused'});
  f.output({status:'streaming',file_settings:{av_offset_ms:0,key_shift:-1},file_applied:applied(2,0,-1)});
  assert.deepEqual(notices.at(-1),'mediaOutput.fileApplied {"offset":"0","key":"-1"}');
  assert.equal(notices.length,2);
  // A song change clears it; a rebuild record for another item is not shown.
  f.sync({current_item:{id:'song-b'}});
  f.output({file_applied:null,file_settings:{av_offset_ms:0,key_shift:-1}});
  f.output({file_applied:applied(3,100,0,'song-a')});
  assert.equal(notices.length,2,'a rebuild of another item is not confirmed');
  // Casting stopped while pending: no confirmation.
  f.output({file_regenerating:true,file_applied:null});
  f.output({target:'local',requested_target:'local',status:'local',file_regenerating:false});
  assert.equal(notices.length,2);
});

test('a rebuild already present on first load is not announced',()=>{
  const notices=[];
  const applied={sequence:4,item_id:'song-a',av_offset_ms:200,key_shift:0};
  const f=fixture({current_item:{id:'song-a'},media_output:{target:'cast',requested_target:'cast',status:'streaming',delivery_mode:'file',file_settings:{av_offset_ms:200,key_shift:0},file_applied:applied}});
  f.options.onNotice=message=>notices.push(message);
  f.output({state_revision:2});
  assert.deepEqual(notices,[],'an earlier rebuild is not confirmed again after a reload');
  f.output({file_applied:{...applied,sequence:5,av_offset_ms:-100}});
  assert.equal(notices.length,1,'a later rebuild is confirmed');
});

test('the way a delay is applied is closed with its reason while the receiver gets the sound as it is',()=>{
  const f=fixture({media_output:{target:'cast',requested_target:'cast',status:'streaming',pipeline_level:'L0'}});
  assert.equal(f.node('select').disabled,true);
  for(const level of ['L1','L2']){f.output({pipeline_level:level});assert.equal(f.node('select').disabled,false,level);}
  f.output({pipeline_level:'L0',pipeline_reason:'long_gop'});assert.equal(f.node('select').disabled,true);
  f.output({pipeline_level:null,pipeline_reason:null});assert.equal(f.node('select').disabled,true,'as the pitch and delay controls');
  f.output({target:'local',pipeline_level:null});assert.equal(f.node('select').disabled,false);
});

test('live delivery refusals keep their specific explanation',()=>{
  const f=fixture();
  for(const code of ['cast_live_rejected','cast_live_unsupported']){
    f.output({target:'local',requested_target:'local',authorized:true,status:'error',last_error:code});
    assert.equal(f.node('.media-output-error').hidden,false,code);
    assert.equal(f.node('.media-output-error').textContent,`cast.error.${code}`);
  }
});

test('the info tip displays the delivery selected by the cast session',()=>{
  const f=fixture(), caps=()=>f.created.find(node=>node.className==='media-output-capabilities');
  f.output({target:'cast',status:'streaming',delivery_mode:'live',delivery_reason:'auto_default_live'});
  assert.equal(caps().hidden,false);
  assert.equal(caps().textContent,'cast.delivery · cast.mode.live');
  for(const reason of ['auto_fallback_rejected','auto_fallback_no_request','auto_fallback_unsupported']){
    f.output({delivery_mode:'file',delivery_reason:reason});
    assert.equal(caps().textContent,'cast.deliveryFallback');
  }
  f.output({delivery_mode:'file',delivery_reason:'learned'});
  assert.equal(caps().textContent,'cast.delivery · cast.mode.file');
});

test('Tools collapses a duplicate connection caption while retaining independent media and recovery states',()=>{
  const f=fixture();
  f.output({authorized:false,target:'local',requested_target:'local',status:'local'});
  assert.equal(f.node('.media-output-status').hidden,true);
  for(const status of ['probing','unverified','waiting','unsupported','error']){
    f.output({status});
    assert.equal(f.node('.media-output-status').hidden,false,status+' stays visible');
  }
  f.output({target:'native',requested_target:'native',status:'streaming'});
  assert.equal(f.node('.media-output-status').hidden,false,'standalone preview has its own activity');
  f.output({target:'local',requested_target:'local',status:'local'});
  f.sync({cast:{auto_reconnect:{attempt:1,limit:3}}});
  assert.equal(f.node('.media-output-status').hidden,false,'network recovery overrides the ordinary connection caption');
});
