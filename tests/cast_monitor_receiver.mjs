// P6: delivery proves bytes, GetTransportInfo/position determine completion.
import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './cast_receiver_support.mjs';
import {waitFor} from './native_host_support.mjs';
const eof=process.env.BILIKARA_TEST_CAST_EOF==='1';
const f=await fixture({vendor:process.env.BILIKARA_TEST_CAST_DLNA!=='1'});

async function waitForNetworkExpiry(firstAttempt, description){
  const attempts=new Set([firstAttempt.cast.auto_reconnect.attempt]);
  const waiting=await waitFor(async()=>{
    const state=await f.state();
    if(state.cast.auto_reconnect)attempts.add(state.cast.auto_reconnect.attempt);
    return state.cast.phase==='waiting_network'&&state;
  },description,31000);
  assert.equal(waiting.cast.connected,false);
  assert.equal(waiting.cast.busy,false);
  assert.equal(waiting.cast.auto_reconnect,null);
  assert.deepEqual([...attempts],[1,2,3]);
  assert.equal(waiting.cast.waiting_network.cause,firstAttempt.cast.error_code);
  assert.equal(waiting.cast.waiting_network.limit_ms,3000);
  assert.ok(waiting.cast.waiting_network.remaining_ms>0&&waiting.cast.waiting_network.remaining_ms<=3000);
  assert.equal(waiting.media_output.pipeline_reason,'waiting_network');
  assert.equal(waiting.media_output.target,'local');
  const outputMode=async()=>(await f.client.api('/api/cast/report')).lifecycle.platform.output_mode;
  assert.equal(await outputMode(),'retained','the paused platform output lease survives all three attempts');
  const expired=await waitFor(async()=>{
    const state=await f.state();
    return state.cast.error_code==='cast_network_wait_expired'&&state;
  },'network wait deadline releases the retained receiver',8000);
  assert.equal(expired.cast.phase,'recovering');
  assert.equal(expired.cast.waiting_network,null);
  assert.equal(expired.cast.auto_reconnect,null);
  assert.equal(expired.cast.busy,false);
  assert.equal(expired.playback_generation,waiting.playback_generation);
  assert.deepEqual(expired.cast.resume,waiting.cast.resume);
  assert.equal(await outputMode(),'stopped','expiry releases the platform output lease');
  return expired;
}

// It answers and never plays: no network can bring that back, so there is
// nothing to wait for. The song stays with the Host.
async function waitForStoppedEnd(firstAttempt, description){
  const attempts=new Set([firstAttempt.cast.auto_reconnect.attempt]);
  const ended=await waitFor(async()=>{
    const state=await f.state();
    if(state.cast.auto_reconnect)attempts.add(state.cast.auto_reconnect.attempt);
    assert.equal(state.cast.waiting_network,null,'a receiver that answers is not waited for');
    return !state.cast.auto_reconnect&&!state.cast.busy&&state;
  },description,31000);
  assert.deepEqual([...attempts],[1,2,3]);
  assert.equal(ended.cast.error_code,'cast_transport_stopped');
  assert.equal(ended.cast.connected,false);
  assert.equal(ended.media_output.recovery,null);
  assert.equal(ended.media_output.target,'local');
  assert.equal(ended.current_item.id,firstAttempt.current_item.id);
  assert.equal(ended.playback_generation,firstAttempt.playback_generation);
  assert.equal(ended.queue_version,firstAttempt.queue_version);
  assert.equal((await f.client.api('/api/cast/report')).lifecycle.platform.output_mode,'stopped','the end releases the platform output lease');
  return ended;
}

async function verifyStartupDelivery(){
  const before=await f.state();
  const run=async missed=>{
    const start=f.actions.length;
    f.options.silentPlays=missed;
    await f.connect();
    const state=missed===2
      ?await waitFor(async()=>{const s=await f.state();return !s.cast.connected&&s.cast.phase==='recovering'&&s;},'two missing GETs require reconnect')
      :await f.status('streaming');
    const actions=f.actions.slice(start);
    const sets=actions.flatMap((action,i)=>action==='SetAVTransportURI'?[i]:[]);
    assert.equal(sets.length,2);
    assert.equal(f.bodies[start+sets[0]],f.bodies[start+sets[1]],'retry the same URI and metadata');
    for(const i of sets)assert.deepEqual(actions.slice(i-2,i+2),['Stop','GetTransportInfo','SetAVTransportURI','Play']);
    const beforeRetry=actions.slice(sets[0]+2,sets[1]-2);
    assert.equal(beforeRetry.filter(action=>action==='GetMediaInfo').length,1,'read back the new URI once');
    assert.ok(beforeRetry.includes('GetTransportInfo'),'sample the handoff while waiting for GET');
    assert.deepEqual(beforeRetry.filter(action=>!['GetMediaInfo','GetTransportInfo'].includes(action)),[],
      'the receiver only gets read-only handoff observations before retry');
    assert.equal(state.current_item.id,before.current_item.id);
    assert.equal(state.playback_generation,before.playback_generation);
    return state;
  };
  const stalled=await run(2);
  assert.equal(stalled.cast.error_code,'cast_receiver_stalled');
  assert.equal(stalled.media_output.status,'error');
  assert.equal(stalled.cast.auto_reconnect.attempt,1);
  assert.equal(stalled.cast.resume.is_paused,false);
  const report=await f.client.api('/api/cast/report');
  assert.equal(report.diagnostics.cast.output.stage,'receiver_stalled');
  assert.equal(report.diagnostics.cast.output.code,'cast_receiver_stalled');
  assert.deepEqual(report.diagnostics.cast.session_evidence.transport_polls,[],
    'pre-delivery STOPPED cannot enter the playback monitor');
  const handoff=report.diagnostics.cast.output.transition;
  assert.equal(handoff.first_get_since_stop_ms,null);
  assert.ok(handoff.states.some(sample=>sample.state==='stopped'));
  assert.equal(handoff.uri_check.result,'equal');
  f.options.pullWhileStopped=true;
  const received=f.media.length;
  const exhausted=await waitForStoppedEnd(stalled,'GET without playback cannot renew the reconnect budget');
  const settled=f.actions.length;
  assert.equal(exhausted.playback_generation,before.playback_generation);
  assert.equal(exhausted.cast.resume.is_paused,false);
  assert.equal(f.media.length,received+3,'all three automatic attempts fetched their file but stayed STOPPED');
  await delay(3500);
  assert.equal(f.actions.length,settled,'nothing is tried again after the end');
  assert.equal((await f.state()).playback_generation,before.playback_generation);
  delete f.options.pullWhileStopped;
  await f.disconnect();
  const recovered=await run(1);
  assert.equal(recovered.cast.error_code,null);
  assert.equal(recovered.cast.connected,true);
  await f.disconnect();
}

try{
  let release;
  if(eof){
    const s=await f.state(),item=s.current_item,headers={'X-Bilikara-Client':'monitor-resume'};
    assert.equal((await f.client.api('/api/player/claim-program',{playback_generation:s.playback_generation,item_incarnation_id:item.item_incarnation_id,artifact_set_id:item.artifact_set_id},headers)).claimed,true);
    await f.client.api('/api/player/status',{playback_generation:s.playback_generation,item_id:item.id,status_sequence:1,observed_phase:'playing',is_paused:false,current_time:92,duration:120},headers);
    f.options.ignoreSeek=true;
    // Model the receiver's reply and GET latencies. The test waits on observed
    // SOAP/media events, including a receiver that only pulls after Play.
    f.options.setResponseMs=3500;f.options.getDelayMs=1000;
    f.options.positionGate=new Promise(resolve=>{release=resolve;});
  }else await verifyStartupDelivery();
  // DpsPlayer initially reports an invalid time and later starts providing
  // normal RelTime. A single parse failure must leave position polling live.
  const startup=f.actions.length;
  f.duration='invalid';await f.connect();
  await waitFor(async()=>{
    if(f.actions.slice(startup).includes('GetPositionInfo'))return true;
    const s=await f.state();
    assert.equal(s.cast.error_code,null,`receiver startup failed in ${s.cast.phase}: ${s.cast.error_code}`);
    return false;
  },'initial position poll');
  if(eof){
    try{
      assert.ok(f.actions.includes('Seek'));
      assert.equal(f.actions.filter(a=>a==='SetAVTransportURI').length,1,'slow SetURI plus GET after Play needs no retransmission');
      delete f.options.setResponseMs;delete f.options.getDelayMs;
      const starting=await f.state();
      assert.equal(starting.cast.position,0,'unapplied resume Seek cannot move the clock to 92s');
    }finally{release();delete f.options.positionGate;}
  }
  await f.status('streaming');await waitFor(()=>f.media.some(media=>media.uri===f.uri),'complete current body');
  f.duration=120;f.position=7;
  await waitFor(async()=>(await f.state()).cast.position===7,'position polls recover after invalid time');
  const first=(await f.state()).current_item.id;
  if(eof){
    await delay(2500);assert.equal((await f.state()).current_item.id,first,'sender EOF with PLAYING cannot advance');
    // Move the fixture near the end, then provide adjacent, advancing samples
    // before the receiver resets its position on STOPPED.
    f.position=117;await waitFor(async()=>(await f.state()).cast.position===117,'first near-end observation');
    f.position=119;await waitFor(async()=>(await f.state()).cast.position===119,'near-end observation');
    const previousUri=f.uri;
    const atEnd=f.actions.length;
    f.options.silentPlays=1;
    f.transport='STOPPED';f.position='0';f.duration='0';
    let s=await waitFor(async()=>{const s=await f.state();return s.current_item?.id==='cast-fixture-1'&&f.uri!==previousUri&&s.media_output.status==='streaming'&&!s.cast.busy&&s;},'receiver-confirmed finish and next delivery');
    const successorSets=f.actions.flatMap((action,i)=>i>=atEnd&&action==='SetAVTransportURI'?[f.bodies[i]]:[]);
    assert.equal(successorSets.length,2,'the new song waits for delivery and retries once');
    assert.equal(successorSets[0],successorSets[1]);
    f.duration=120;
    const second=s.playback_generation;f.position=1;
    s=await waitFor(async()=>{const s=await f.state();return s.cast.position===1&&s;},'new receiver timeline');
    assert.equal(s.current_item.id,'cast-fixture-1');assert.equal(s.playback_generation,second);
    await f.remote.api('/api/player/next',{playback_generation:second});
    s=await waitFor(async()=>{const s=await f.state();return s.current_item?.id==='cast-fixture-2'&&s.media_output.status==='waiting'&&s;},'manual Next retains receiver for uncached head');
    assert.equal(s.playback_generation,second+1);assert.equal(s.cast.connected,true);assert.equal(s.cast.error_code,null);
    const remoteWaiting=(await f.remote.api('/api/state')).media_output;
    assert.equal(remoteWaiting.status,'waiting');assert.equal(remoteWaiting.waiting_reason,s.media_output.waiting_reason);
    assert.ok(['cache','cache_failed'].includes(remoteWaiting.waiting_reason));
    await f.remote.api('/api/player/next',{playback_generation:s.playback_generation});
    const empty=await waitFor(async()=>{const s=await f.state();return s.media_output.waiting_reason==='song'&&s;},'last manual Next waits for requests');
    assert.equal(empty.current_item,null);assert.equal(empty.cast.connected,true);assert.equal(empty.playback_generation,s.playback_generation+1);
    assert.equal((await f.remote.api('/api/state')).media_output.waiting_reason,'song');
  }else{
    f.position=10;await waitFor(async()=>(await f.state()).cast.position===10,'mid-song position');
    f.transport='STOPPED';await delay(2400);assert.equal((await f.state()).current_item.id,first,'mid-song Stop is not EOF');
    f.transport='PLAYING';await f.status('streaming');
    const count=action=>f.actions.filter(value=>value===action).length;
    const positionReads=count('GetPositionInfo');
    f.options.positionFault=true;
    await waitFor(()=>count('GetPositionInfo')>=positionReads+3,'three consecutive position faults');
    const transportReads=count('GetTransportInfo');
    await waitFor(()=>count('GetTransportInfo')>=transportReads+2,'transport stays monitored');
    assert.equal(count('GetPositionInfo'),positionReads+3);
    delete f.options.positionFault;
    f.unsupported=true;await delay(4500);assert.equal((await f.state()).cast.connected,true,'UPnP 401 disables monitoring without a network failure');
    await f.disconnect();f.unsupported=false;await f.connect();await f.status('streaming');
    f.position=119;await waitFor(async()=>(await f.state()).cast.position===119,'online near-end observation before loss');
    const generation=(await f.state()).playback_generation;
    const began=Date.now();f.refuse=true;
    await delay(4000);assert.equal((await f.state()).cast.connected,true,'fast failures do not shorten the silence window');
    const s=await waitFor(async()=>{const s=await f.state();return !s.cast.connected&&s.cast.phase==='recovering'&&s;},'8 second silence plus bounded recovery',14000);
    assert.ok(Date.now()-began>=7500);assert.ok(Date.now()-began<16500);
    assert.equal(s.current_item.id,first);assert.equal(s.media_output.target,'local');assert.equal(s.cast.error_code,'cast_receiver_unreachable');
    assert.equal(s.playback_generation,generation);assert.equal(s.cast.resume.position,119);assert.equal(s.media_output.status,'error');
    assert.equal(s.cast.resume.is_paused,false);
    assert.equal(s.player_control_command.play_intent,true);
    assert.deepEqual(s.cast.auto_reconnect,{attempt:1,limit:3});
    f.offline=true;
    const exhausted=await waitForNetworkExpiry(s,'bounded recovery preserves local playback intent');
    assert.equal(exhausted.cast.auto_reconnect,null);assert.equal(exhausted.cast.busy,false);
    assert.equal(exhausted.playback_generation,generation);assert.equal(exhausted.cast.resume.position,119);
    assert.equal(exhausted.cast.resume.is_paused,false);
    f.offline=false;f.refuse=false;await f.connect();await f.status('streaming');
    const resumed=await f.state();
    await f.client.api('/api/playlist/clear',{expected_queue_version:resumed.queue_version});
    f.position=116;await waitFor(async()=>(await f.state()).cast.position===116,'first last-song near-end observation');
    f.position=118;await waitFor(async()=>(await f.state()).cast.position===118,'last song near end');
    f.transport='STOPPED';f.duration='0';f.position='0';
    const waiting=await waitFor(async()=>{const s=await f.state();return s.current_item===null&&s.media_output.status==='waiting'&&s;},'empty room after receiver EOF');
    assert.equal(waiting.playback_generation,resumed.playback_generation+1);
    assert.equal(waiting.cast.connected,true);assert.equal(waiting.cast.phase,'active');assert.equal(waiting.cast.receiver_state,'stopped');
    assert.equal(waiting.cast.position,0);assert.equal(waiting.cast.duration,0);assert.equal(waiting.media_output.failure,null);
    const report=await f.client.api('/api/cast/report');
    assert.equal(report.diagnostics.cast.output.stage,'natural_end');
    assert.equal(report.diagnostics.cast.output.failure,null);
  }
  assert.ok(f.actions.includes('GetTransportInfo'));assert.ok(f.media[0].bytes.length>0);
  process.stdout.write('node-receiver-ok\n');
}finally{f.refuse=false;await f.close();}
