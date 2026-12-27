// P6 mapping: real R1 SOAP Pause/Seek replaces the previous L1 rebuild policy.
import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
import {fixture} from './cast_receiver_support.mjs';
import {waitFor} from './native_host_support.mjs';
import {inspectTs} from './cast_ts_observer.mjs';

const dlna=process.env.BILIKARA_TEST_CAST_DLNA==='1';
const f=await fixture({vendor:!dlna,rejectMetadata:dlna});
try{
  assert.equal((await f.remote.request('/api/player/output',{target:'cast',experimental:true})).status,403);
  assert.equal((await f.client.request('/api/player/output',{target:'cast'})).status,400);
  const initial=await f.state();await f.connect();let s=await f.status('streaming');
  assert.equal(s.cast_connection.connection_type,dlna?'dlna':'purek');assert.equal(s.media_output.qualified,false);assert.equal(s.media_output.pipeline_level,'L1');assert.equal(s.media_output.pipeline_reason,null);
  assert.equal((await f.client.api('/api/player/claim-program',{playback_generation:s.playback_generation,item_incarnation_id:s.current_item.item_incarnation_id,artifact_set_id:s.current_item.artifact_set_id},{'X-Bilikara-Client':'controller-fixture'})).claimed,false);
  assert.equal((await f.client.request('/api/player/control-ack',{seq:1})).status,409);
  const publicState=await f.remote.api('/api/state');assert.equal(publicState.media_output.can_manage,false);assert.equal(publicState.cast_connection,undefined);assert.equal(publicState.cast,undefined);
  assert.ok(!JSON.stringify(publicState.media_output).includes('Controller fixture'));
  const outputKeys=['schema_version','target','requested_target','status','available','authorized','can_manage','experimental','qualified','busy','desired_playing','position','duration','transition_remaining_ms','pipeline_level','volume_control','receiver_volume','volume_error','pipeline_reason','delivery_mode','delivery_reason','file_regenerating','file_settings','file_applied','recovery','audio_track_switch','picture','composite_encoder','composite_reason','composite_slower','receiver_capabilities','stream_generation','producer_eof','preview_tail_sequence','offset_mode','last_error','measured_adjust_latency_ms','position_source','thermal_status','thermal_headroom','failure'];
  if(dlna){
    assert.equal(publicState.media_output.room_handoff,undefined);
    assert.equal(s.cast.handoff_binding,null);
  }else{
    outputKeys.push('room_handoff');
    assert.deepEqual(s.media_output.room_handoff,{state:'active',can_yield:true,can_resume:false,error_code:null});
    assert.deepEqual(publicState.media_output.room_handoff,{state:'active',can_yield:false,can_resume:false,error_code:null});
    assert.deepEqual(Object.keys(s.cast.handoff_binding).sort(),['connection_id','operation_id','output_generation','playback_generation','revision','room_generation']);
  }
  assert.deepEqual(Object.keys(s.media_output).sort(),outputKeys.sort());
  assert.equal(s.media_output.delivery_mode,'file');assert.equal(s.media_output.delivery_reason,'manual');
  // Check the exact projected fields so the adapter cannot leak internal cast state.
  const keys=(value,expected)=>assert.deepEqual(Object.keys(value).sort(),expected.split(' ').sort());
  // File delivery: the settings baked into the receiver's current file, no
  // regeneration pending, no committed settings rebuild yet, and no recovery.
  assert.equal(s.media_output.file_regenerating,false);
  assert.deepEqual(s.media_output.file_settings,{av_offset_ms:0,key_shift:0});
  assert.equal(s.media_output.file_applied,null);
  assert.equal(s.media_output.recovery,null);
  keys(s.cast_connection,'auto_discovery auto_reconnect busy connected room_name room_kind connection_type discovered discovery_hint discovery_outcome error_code error_stage network_retry capabilities output phase revision state_epoch waiting_network');
  assert.equal(s.cast_connection.phase,'active');
  assert.equal(s.cast_connection.network_retry,false);
  assert.equal(s.cast_connection.auto_reconnect,null);
  assert.equal(s.cast_connection.waiting_network,null);
  assert.equal(s.cast_connection.discovery_hint,null);
  assert.equal(s.cast_connection.discovery_outcome,null,'direct connect did not start discovery');
  keys(s.cast_connection.output,'schema_version target_room_id generation status capabilities pipeline_level offset_mode last_error measured_adjust_latency_ms');
  keys(s.cast_connection.output.capabilities,'has_av_transport has_rendering_control has_connection_manager protocol_info_state protocol_info_error supports_play supports_pause supports_seek supports_live_stream supports_midstream_param_change supports_runtime_av_offset supports_track_switch supports_pitch_shift sink_formats');
  keys(s.ktv_assistance,'devices session recovery host_epoch revision candidate_owned authorization_link_available');
  keys(s.ktv_assistance.recovery,'available source_label remaining_seconds');
  keys(publicState.ktv_room,'status connected connection_type room_kind');
  assert.equal(typeof s.cast_connection.output.target_room_id,'string');
  assert.equal(s.cast_connection.state_epoch,s.state_epoch);
  assert.equal((await f.remote.request('/api/player/control',{action:'pause',playback_generation:s.playback_generation})).status,400);
  assert.equal((await f.remote.request('/api/player/control',{action:'next-track',item_id:s.current_item.id,playback_generation:s.playback_generation,expected_queue_version:5})).status,400);
  const first=f.uri;await f.command('pause');s=await f.status('paused');assert.equal(s.player_status.is_paused,true);assert.ok(f.actions.includes('Pause'));
  await f.command('play');await f.status('streaming');assert.equal(f.uri,first,'file resume uses receiver Play');
  await f.command('seek-absolute',{target_seconds:15});await waitFor(()=>f.position===15,'real receiver Seek');await f.status('streaming');assert.equal(f.uri,first);
  await f.command('pause');await f.status('paused');await f.command('seek-absolute',{target_seconds:20});await waitFor(()=>f.position===20,'paused receiver Seek');await f.status('paused');
  await f.command('play');await f.status('streaming');
  // File DSP edits regenerate the file (covered by cast_l1_receiver.mjs);
  // restarting the program stays unavailable while the receiver owns playback.
  assert.equal((await f.client.request('/api/player/restart-program',{})).status,409,'restart-program is explicit while casting');
  assert.equal((await f.remote.request('/api/player/next',{playback_generation:s.playback_generation,expected_queue_version:'stale'})).status,409);
  await f.remote.api('/api/player/next',{playback_generation:s.playback_generation});
  s=await waitFor(async()=>{const s=await f.state();return s.current_item?.id!==initial.current_item.id&&s.media_output.status==='streaming'&&!s.media_output.busy&&s;},'next cached song');
  assert.equal(s.current_item.id,'cast-fixture-1');assert.notEqual(f.uri,first);
  const generation=s.playback_generation;
  // Lose the same song while playing, then again after an explicit pause.
  // Local seek and receiver reconnection must both preserve the prior intent.
  for(const [paused,position] of [[false,37],[true,49]]){
    f.position=position;
    await waitFor(async()=>(await f.state()).cast.position===position,'receiver position');
    if(paused)await f.command('pause');
    s=await f.status(paused?'paused':'streaming');
    assert.equal(s.cast.is_paused,paused);
    assert.equal(f.transport,paused?'PAUSED_PLAYBACK':'PLAYING');
    const plays=f.actions.filter(action=>action==='Play').length;
    const transfers=f.media.length;
    f.refuse=true;
    s=await waitFor(async()=>{const s=await f.state();return s.media_output.status==='error'&&s.media_output.target==='local'&&s;},'recovery returns local',20000);
    assert.equal(s.media_output.target,'local');assert.equal(s.cast.connected,false);
    assert.equal(s.current_item.id,'cast-fixture-1');assert.equal(s.playback_generation,generation);
    for(const record of [s.cast.resume,s.player_control_command]){
      assert.equal(record.item_id,s.current_item.id);
      assert.equal(record.playback_generation,generation);
    }
    assert.equal(s.cast.resume.position,position);assert.equal(s.cast.resume.is_paused,paused);
    keys(s.player_control_command,'seq action item_id playback_generation delta_seconds target_seconds issued_at play_intent');
    assert.equal(s.player_control_command.action,'seek-absolute');assert.equal(s.player_control_command.target_seconds,position);
    assert.equal(s.player_control_command.play_intent,!paused);
    assert.equal(s.cast.auto_reconnect.attempt,1);
    assert.equal(s.cast_connection.phase,'recovering');
    assert.deepEqual(s.cast_connection.auto_reconnect,{attempt:1,limit:3});
    // The shared recovery stage for Host and Remote controls; only a network wait offers a retry.
    keys(s.media_output.recovery,'id phase remaining_ms retry_available');
    assert.equal(s.media_output.recovery.phase,'recovering');assert.equal(s.media_output.recovery.retry_available,false);
    assert.ok(Number.isSafeInteger(s.media_output.recovery.id)&&s.media_output.recovery.remaining_ms>=0);
    assert.equal(s.cast_connection.waiting_network,null);
    f.refuse=false;
    if(paused){
      s=await f.status('paused');
      assert.equal(s.cast.connected,true);assert.equal(s.cast.is_paused,true);assert.equal(s.cast.position,position);
      assert.equal(f.actions.filter(action=>action==='Play').length,plays,'paused reconnect waits for explicit Play');
      await f.command('play');
    }
    s=await f.status('streaming');
    await waitFor(()=>f.media.length>=3&&f.media.length>transfers,'real reconnected bytes');
    assert.equal(f.position,position,'receiver resumes the same song at its last position');
    assert.equal(s.current_item.id,'cast-fixture-1');assert.equal(s.playback_generation,generation);
    assert.equal(s.media_output.recovery,null,'a completed reconnect ends the recovery');
  }
  f.position=119;await waitFor(async()=>(await f.state()).cast.position===119,'near-end observation');f.transport='STOPPED';
  s=await waitFor(async()=>{const s=await f.state();return s.current_item?.id==='cast-fixture-2'&&s.media_output.status==='waiting'&&s;},'receiver natural finish advances once and waits for cache');
  assert.equal(s.cast.connected,true);assert.equal(s.cast.owns_playback,false);assert.equal(s.cast.error_code,null);
  assert.equal(s.media_output.position,0);assert.equal(s.media_output.failure,null);
  assert.equal((await f.state()).playback_generation,s.playback_generation);
  const full=f.media[0];inspectTs(full.bytes,{profile:'cast-file'});assert.ok(s.session_played.some(x=>x.item_id==='cast-fixture-1'&&x.threshold_reached));
  await f.disconnect();const counts=Object.fromEntries([...new Set(f.actions)].map(a=>[a,f.actions.filter(v=>v===a).length]));
  assert.equal(f.registrations>0,!dlna);assert.equal(f.releases>0,!dlna);
  writeFileSync(process.env.BILIKARA_TEST_CAST_REPORT,JSON.stringify({connection_type:dlna?'dlna':'purek',qualified:false,actions:counts,empty_metadata_retry:dlna&&f.retried,stream_bytes:full.bytes.length,video_frames:24})+'\n');
  process.stdout.write('node-receiver-ok\n');
}finally{await f.close();}
