// The L1 edit/TS contract over the actual HTTP endpoint.
// No product parser or DSP is imported by this receiver.
import assert from 'node:assert/strict';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture,loopbackAlias,transfer} from './cast_receiver_support.mjs';
import {waitFor} from './native_host_support.mjs';
import {inspectTs} from './cast_ts_observer.mjs';
import {writeFileSync} from 'node:fs';
import path from 'node:path';

function firstVideo(bytes){
  for(let n=0;n<bytes.length;n+=188){
    const p=bytes.subarray(n,n+188);assert.equal(p[0],0x47);
    if(!(p[1]&64)||!(p[3]&16))continue;
    const b=p.subarray((p[3]&32)?5+p[4]:4);
    if(b[0]!==0||b[1]!==0||b[2]!==1||b[3]<0xe0||b[3]>0xef)continue;
    const t=b.subarray(9,14),pts=((t[0]>>1)&7)*2**30+t[1]*2**22+(t[2]>>1)*2**15+t[3]*128+(t[4]>>1);
    assert.ok(b.subarray(9+b[8]).includes(Buffer.from([0,0,0,1,0x09])),'video access unit delimiter');
    return {pts,pid:((p[1]&31)<<8)|p[2]};
  }
  assert.fail('video PES at joined keyframe');
}

// Media seconds already delivered on an open GET: the latest PES timestamp
// relative to the stream's first video PES.
function receivedSeconds(chunks){
  const bytes=Buffer.concat(chunks),whole=bytes.subarray(0,bytes.length-bytes.length%188);
  const origin=firstVideo(whole).pts;let latest=origin;
  for(let n=0;n<whole.length;n+=188){
    const p=whole.subarray(n,n+188);
    if(!(p[1]&64)||!(p[3]&16))continue;
    const b=p.subarray((p[3]&32)?5+p[4]:4);
    if(b.length<14||b[0]!==0||b[1]!==0||b[2]!==1||!(b[7]&0x80))continue;
    const t=b.subarray(9,14);latest=Math.max(latest,((t[0]>>1)&7)*2**30+t[1]*2**22+(t[2]>>1)*2**15+t[3]*128+(t[4]>>1));
  }
  return (latest-origin)/90000;
}

const f=await fixture({vendor:true});
try{
  const peer=await loopbackAlias('127.0.0.2','L1 late join from another peer')?'127.0.0.2':undefined;
  await f.connect();let s=await f.status('streaming');
  const original=s.current_item,connection=s.cast_connection.output.target_room_id;
  // File delivery renders pitch, delay and track into a regenerated file:
  // edits are accepted, quick edits settle into one render and one new URI,
  // and neutral settings return to the unprocessed T3 copy.
  assert.equal(s.media_output.pipeline_level,'L1');assert.equal(s.media_output.pipeline_reason,null);
  // Runtime capabilities describe a live L1 stream only.
  for(const [key,value] of Object.entries(s.cast_connection.output.capabilities))if(key.startsWith('supports_'))assert.equal(value,false,key);
  const sets=()=>f.actions.filter(a=>a==='SetAVTransportURI').length;
  const regenerated=(previous,label)=>waitFor(async()=>{const s=await f.state();return f.uri!==previous&&s.media_output.status==='streaming'&&!s.media_output.busy&&s;},label,30000);
  const neutralFile=f.uri,setsBefore=sets();
  await f.remote.api('/api/player/key-shift',{key_shift:1});await f.remote.api('/api/player/key-shift',{key_shift:2});
  s=await regenerated(neutralFile,'file regeneration');
  assert.equal(sets(),setsBefore+1,'two quick edits settle into one regeneration');
  assert.equal(s.player_settings.key_shift,2);assert.equal(s.media_output.pipeline_level,'L1');
  const pitched=f.uri,rendered=await waitFor(()=>f.media.find(m=>m.uri===pitched),'regenerated file capture',30000);
  assert.equal(Number(rendered.headers['content-length']),rendered.bytes.length);
  writeFileSync(path.join(process.env.BILIKARA_TEST_CAST_HOME,'file-dsp.ts'),rendered.bytes);
  await f.remote.api('/api/player/key-shift',{key_shift:0});
  s=await regenerated(pitched,'neutral file');assert.equal(s.player_settings.key_shift,0);
  await f.client.api('/api/cast/command',{command:'cast.set_device_mode',device_key:s.cast.selected,revision:s.revision,mode:'live'});
  s=await waitFor(async()=>{const s=await f.state();return s.media_output.pipeline_level==='L1'&&s.media_output.status==='streaming'&&!s.media_output.busy&&s;},'T4 L1 publication');
  const uri=f.uri,generation=s.media_output.stream_generation,playback=s.playback_generation;
  assert.equal(s.cast.effective_mode,'live');assert.equal(s.media_output.authorized,true);assert.equal(s.media_output.pipeline_reason,null);
  assert.equal(s.cast_connection.output.target_room_id,connection);
  for(const key of ['supports_midstream_param_change','supports_pitch_shift','supports_runtime_av_offset','supports_track_switch'])assert.equal(s.cast_connection.output.capabilities[key],true,key);
  const head=await transfer(uri,{method:'HEAD'});assert.equal(head.status,200);assert.equal(head.headers['content-length'],undefined);assert.equal(head.headers['content-type'],'video/MP2T');
  const beforeActions=f.actions.filter(a=>['Stop','SetAVTransportURI','Play'].includes(a));
  const offset=value=>f.remote.api('/api/player/av-delay-action',{type:'set_effective',effective_delay_ms:value});
  const change=async action=>{await action();await delay(120);};
  let landed;
  async function editDuringStream(){
    await change(()=>offset(150));await change(()=>offset(0));await change(()=>offset(-150));
    await change(()=>f.remote.api('/api/player/output',{offset_mode:'gradual'}));
    await change(()=>offset(150));await change(()=>offset(0));
    await change(()=>f.remote.api('/api/player/audio-variant',{item_id:original.id,expected_item_incarnation_id:original.item_incarnation_id,variant_id:'instrumental'}));
    await change(()=>f.remote.api('/api/player/key-shift',{key_shift:2}));
    await change(()=>f.remote.api('/api/player/volume',{volume_percent:35,is_muted:true}));
    await change(()=>f.remote.api('/api/player/volume',{is_muted:false}));
    await change(()=>f.remote.api('/api/player/output',{offset_mode:'splice'}));
    // The producer cannot apply an acknowledged edit before media it has
    // already delivered, so this bounds the final edit's position from below.
    landed=receivedSeconds(f.received.get(uri));
    s=await f.state();assert.equal(s.media_output.stream_generation,generation);assert.equal(f.uri,uri);
    assert.equal(s.media_output.offset_mode,'splice');assert.equal(s.current_item.selected_audio_variant_id,'instrumental');
    assert.equal(s.playback_generation,playback+1);assert.equal(s.player_settings.key_shift,2);
    assert.equal(s.player_settings.volume_percent,35);assert.equal(s.player_settings.is_muted,false);
    assert.deepEqual(f.actions.filter(a=>['Stop','SetAVTransportURI','Play'].includes(a)),beforeActions,'edits must not restart the receiver');
  }
  // Time the second reader from confirmed L1 streaming. Waiting for the
  // control round trips first can put the GET inside the final GOP.
  const [late]=await Promise.all([
    delay(1500).then(()=>transfer(uri,{headers:{Range:'bytes=188-375'},localAddress:peer})),
    editDuringStream(),
  ]);
  assert.equal(late.status,200);assert.equal(late.headers['content-length'],undefined);
  const full=await waitFor(()=>f.media.find(m=>m.uri===uri),'complete primary T4 capture');
  inspectTs(full.bytes,{videoFrames:240,channels:2,sampleRate:48000});
  const first=firstVideo(full.bytes),joined=firstVideo(late.bytes);
  const skipped=(joined.pts-first.pts)/(90000*1001/24000);
  assert.ok(Number.isInteger(skipped)&&skipped>=24&&skipped<=96,
    `join a later one-second keyframe, before EOF (first PTS ${first.pts}, joined PTS ${joined.pts}, skipped ${skipped})`);
  assert.equal(skipped%24,0);assert.ok(late.bytes.includes(Buffer.from([0,0,1,0x65])),'joined IDR');
  inspectTs(late.bytes,{videoFrames:240-skipped,channels:2,sampleRate:48000});
  writeFileSync(path.join(process.env.BILIKARA_TEST_CAST_HOME,'captured.ts'),full.bytes);
  writeFileSync(path.join(process.env.BILIKARA_TEST_CAST_HOME,'edits.json'),JSON.stringify({last_edit_received_seconds:landed}));
  const counters=new Map();for(let i=0;i<late.bytes.length;i+=188){const p=late.bytes.subarray(i,i+188),pid=((p[1]&31)<<8)|p[2];if(pid!==8191&&(p[3]&16)&&!counters.has(pid)){assert.equal(p[3]&15,0,'fresh reader starts each PID at zero');counters.set(pid,0);}}
  // T5 program replacement retains the receiver connection and registration.
  await f.remote.api('/api/player/next',{playback_generation:s.playback_generation});
  s=await waitFor(async()=>{const s=await f.state();return s.current_item?.id!==original.id&&s.media_output.status==='streaming'&&!s.media_output.busy&&s;},'next song remains cast');
  assert.equal(s.media_output.pipeline_level,'L1');assert.equal(s.cast_connection.output.target_room_id,connection);
  assert.equal(f.registrations,1);assert.equal(f.releases,0);assert.notEqual(f.uri,uri);
  const nextUri=f.uri;await waitFor(()=>f.media.some(m=>m.uri===nextUri),'next stream completes');
  await f.command('pause');s=await f.status('paused');
  const pausedGeneration=s.media_output.stream_generation,pausedUri=f.uri;
  const pausedActions=f.actions.filter(a=>['Stop','SetAVTransportURI','Play'].includes(a));
  await f.remote.api('/api/player/audio-variant',{item_id:s.current_item.id,expected_item_incarnation_id:s.current_item.item_incarnation_id,variant_id:'instrumental'});
  await delay(250);s=await f.state();
  assert.equal(s.media_output.status,'paused');assert.equal(s.media_output.pipeline_level,'L1');
  assert.equal(s.media_output.stream_generation,pausedGeneration);assert.equal(f.uri,pausedUri);
  assert.equal(s.current_item.selected_audio_variant_id,'instrumental');
  assert.deepEqual(f.actions.filter(a=>['Stop','SetAVTransportURI','Play'].includes(a)),pausedActions,'paused track edit must stay paused');
  await f.client.api('/api/player/output',{target:'local'});
  s=await waitFor(async()=>{const s=await f.state();return s.media_output.target==='local'&&!s.media_output.busy&&s;},'suspend L1');
  assert.equal(s.cast.connected,true);assert.equal(f.releases,0);
  assert.equal(s.media_output.pipeline_level,null);
  assert.equal((await transfer(uri)).status,404,'retired T4 generation');
  await f.disconnect();assert.equal(f.releases,1);
  process.stdout.write('node-receiver-ok\n');
}finally{await f.close();}
