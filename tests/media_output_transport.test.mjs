import assert from 'node:assert/strict';
import test from 'node:test';
import {outputTransportFixture} from './media_output_transport_support.mjs';
test('public Remote preserves shared output facts and sends only typed mode commands',async()=>{
  const adapter=outputTransportFixture();
  const {state,localState,fetchInternet,stub}=adapter;state.authorized=true;
  const output={schema_version:1,target:'purek',status:'streaming',can_manage:false,offset_mode:'splice',qualified:false,measured_adjust_latency_ms:null};
  const publicState={revision:1,player_settings:{},media_output:output};
  assert.equal(localState(publicState).media_output,output);
  for(const reason of ['song','cache','cache_failed']){
    const waiting={...output,target:'local',requested_target:'purek',status:'waiting',waiting_reason:reason,last_error:reason==='cache_failed'?'cast_cache_failed':null};
    assert.equal(localState({...publicState,media_output:waiting}).media_output,waiting);
  }
  const calls=[];stub(async(kind,body)=>{calls.push({kind,body});return {data:publicState};});
  const post=body=>fetchInternet('/api/player/output',{method:'POST',body:JSON.stringify(body)});
  for(const body of [{target:'purek',experimental:true},{target:'local'},{offset_mode:'gradual',target:'purek'},{offset_mode:'unsafe'}])assert.equal((await post(body)).status,403);
  assert.equal(calls.length,0);
  assert.equal((await post({offset_mode:'gradual'})).status,200);
  assert.equal(calls.length,1);assert.equal(calls[0].kind,'output.set_offset_mode');assert.equal(calls[0].body.offset_mode,'gradual');
});
test('an Internet Remote refuses playback commands while its room is away',async()=>{
  const {state,fetchInternet,stub,connectedBefore}=outputTransportFixture();
  const sent=[];stub(async kind=>{sent.push(kind);return {data:{revision:1,player_settings:{}}};});
  connectedBefore();state.authorized=false;state.overlay={};
  const post=(url,body)=>fetchInternet(url,{method:'POST',body:JSON.stringify(body)});
  for(const [url,body] of [['/api/player/key-shift',{key_shift:2}],['/api/player/next',{playback_generation:1}],['/api/player/volume',{volume_percent:40}],
    ['/api/player/control',{action:'pause',item_id:'a',playback_generation:1}],['/api/player/av-delay-action',{type:'reset'}]]){
    const reply=await Promise.race([post(url,body),new Promise(resolve=>setTimeout(resolve,200,'held'))]);
    assert.notEqual(reply,'held',`${url} waits for the room and then changes a later song`);
    assert.equal(reply.status,503);assert.equal((await reply.json()).error,'尚未连接 Host');
  }
  // A song request still waits for the room to come back.
  let answered=false;void post('/api/playlist/add',{url:'BV1xx411c7mD'}).then(()=>{answered=true;},()=>{answered=true;});
  await new Promise(resolve=>setTimeout(resolve,20));
  assert.equal(answered,false);assert.deepEqual(sent,[]);
  // The room is back, but its state is not here yet: the page still shows the song from before.
  state.authorized=true;assert.equal((await post('/api/player/key-shift',{key_shift:2})).status,503);
  state.sessionReady=true;assert.equal((await post('/api/player/key-shift',{key_shift:2})).status,200);assert.deepEqual(sent.filter(kind=>kind.startsWith('player.')),['player.set_key_shift']);
});
test('an Internet Remote can restart a loaded song',()=>{
  const {localState}=outputTransportFixture();
  const at=status=>localState({revision:1,player_settings:{},current_item:{id:'a'},player_status:status}).player_status;
  assert.equal(at({playing:true,position_seconds:12,duration_seconds:200}).observed_phase,'playing');
  assert.equal(at({playing:false,position_seconds:12,duration_seconds:200}).observed_phase,'paused');
  assert.equal(at({playing:false,position_seconds:0,duration_seconds:0}).observed_phase,undefined,'a song still loading has nothing to restart');
  assert.equal(at({playing:false,position_seconds:0,duration_seconds:200}).observed_phase,undefined,'a song that has not started has nothing to restart');
});
test('the Internet reconnect form follows a rename but keeps an edited name',()=>{
  const {state,publishState}=outputTransportFixture();
  const roster=(revision,name)=>({revision,state_epoch:'e',session_user_edit_version:1,session_user_entries:[{id:'u',name}],player_settings:{}});
  Object.assign(state,{authorized:true,identity:'小明',identityUserId:'u',identityInput:{value:'小明'}});
  publishState(roster(1,'大明'),false);
  assert.equal(state.identityInput.value,'大明');
  state.identityInput.value='阿明';
  publishState(roster(2,'明明'),false);
  assert.equal(state.identityInput.value,'阿明');
});
