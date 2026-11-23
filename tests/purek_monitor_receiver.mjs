// P6: delivery proves bytes, GetTransportInfo/position determine completion.
import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './cast_receiver_support.mjs';
import {waitFor} from './native_host_support.mjs';
const eof=process.env.BILIKARA_TEST_PUREK_EOF==='1';
const f=await fixture({vendor:process.env.BILIKARA_TEST_PUREK_DLNA!=='1'});
try{
  let release;
  if(eof){
    const s=await f.state(),item=s.current_item,headers={'X-Bilikara-Client':'monitor-resume'};
    assert.equal((await f.client.api('/api/player/claim-program',{playback_generation:s.playback_generation,item_incarnation_id:item.item_incarnation_id,artifact_set_id:item.artifact_set_id},headers)).claimed,true);
    await f.client.api('/api/player/status',{playback_generation:s.playback_generation,item_id:item.id,status_sequence:1,observed_phase:'playing',is_paused:false,current_time:92,duration:120},headers);
    f.options.ignoreSeek=true;
    f.options.positionGate=new Promise(resolve=>{release=resolve;});
  }
  // DpsPlayer initially reports an invalid time and later starts providing
  // normal RelTime. A single parse failure must leave position polling live.
  f.duration='invalid';await f.connect();
  await waitFor(async()=>{
    if(f.actions.includes('GetPositionInfo'))return true;
    const s=await f.state();
    assert.equal(s.cast.error_code,null,`receiver startup failed in ${s.cast.phase}: ${s.cast.error_code}`);
    return false;
  },'initial position poll');
  if(eof){
    try{
      assert.ok(f.actions.includes('Seek'));
      const starting=await f.state();
      assert.equal(starting.cast.position,0,'unapplied resume Seek cannot move the clock to 92s');
    }finally{release();delete f.options.positionGate;}
  }
  await f.status('streaming');await waitFor(()=>f.media.length===1,'complete real body');
  f.duration=120;f.position=7;
  await waitFor(async()=>(await f.state()).cast.position===7,'position polls recover after invalid time');
  const first=(await f.state()).current_item.id;
  if(eof){
    await delay(2500);assert.equal((await f.state()).current_item.id,first,'sender EOF with PLAYING cannot advance');
    f.position=119;await waitFor(async()=>(await f.state()).cast.position===119,'near-end observation');
    const previousUri=f.uri;
    f.transport='STOPPED';f.position='0';f.duration='0';
    let s=await waitFor(async()=>{const s=await f.state();return s.current_item?.id==='purek-fixture-1'&&f.uri!==previousUri&&s.media_output.status==='streaming'&&!s.cast.busy&&s;},'receiver-confirmed finish and next delivery');
    f.duration=120;
    const second=s.playback_generation;f.position=1;
    s=await waitFor(async()=>{const s=await f.state();return s.cast.position===1&&s;},'new receiver timeline');
    assert.equal(s.current_item.id,'purek-fixture-1');assert.equal(s.playback_generation,second);
    await f.remote.api('/api/player/next',{playback_generation:second});
    await waitFor(async()=>(await f.state()).cast.phase==='idle','uncached next explicit failure');await delay(1500);
    s=await f.state();assert.equal(s.current_item.id,'purek-fixture-2');assert.equal(s.cast.error_code,'cast_media_unavailable');
  }else{
    f.position=10;await waitFor(async()=>(await f.state()).cast.position===10,'mid-song position');
    f.transport='STOPPED';await delay(2400);assert.equal((await f.state()).current_item.id,first,'mid-song Stop is not EOF');
    f.transport='PLAYING';await f.status('streaming');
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
    f.refuse=false;await f.connect();await f.status('streaming');
    const resumed=await f.state();
    await f.client.api('/api/playlist/clear',{expected_queue_version:resumed.queue_version});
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
  process.stdout.write('purek-node-receiver-ok\n');
}finally{f.refuse=false;await f.close();}
