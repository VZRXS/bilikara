// The continuous composited cast (L2) over the actual HTTP endpoint. A pause
// that the receiver refuses and the song after this one stay in one stream;
// another pitch, a seek and another song by hand begin a new address. The receiver
// only captures bytes; the outer test decodes them (video and audio) with
// FFmpeg.
import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
import path from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture,transfer} from './cast_receiver_support.mjs';
import {readPlaybackCheckpoint,waitFor} from './native_host_support.mjs';

const home = process.env.BILIKARA_TEST_CAST_HOME;
const savedPlayback = () => readPlaybackCheckpoint(home);

const f=await fixture({vendor:true,maxMediaBytes:64*1024*1024});
try{
  await f.connect();let s=await f.status('streaming');
  const connection=s.cast_connection.output.target_room_id,device=s.cast.selected;
  assert.equal(s.cast.picture,'pure');assert.equal(s.media_output.picture,'pure');
  assert.equal(s.media_output.composite_encoder,null);
  // The receiver declared video/MP2T without a profile: either codec.
  assert.deepEqual(s.media_output.receiver_capabilities.missing,{pure:[],composited:[]});
  await f.client.api('/api/player/advance-delay',{delay_seconds:3});
  // Choosing the composited picture hands the receiver one live URI.
  const before=f.uri;
  s=await f.state();
  await f.client.api('/api/cast/command',{command:'cast.set_device_picture',device_key:device,revision:s.revision,picture:'composited'});
  s=await waitFor(async()=>{const s=await f.state();return s.media_output.pipeline_level==='L2'&&f.uri!==before&&!s.media_output.busy&&s;},'composited show',30000);
  assert.equal(s.cast.picture,'composited');assert.equal(s.cast.effective_mode,'live');
  assert.equal(s.media_output.picture,'composited');
  const expectedFallback = process.env.BILIKARA_TEST_CAST_SHOW_H264_UNAVAILABLE
    ? 'h264_encoder_unavailable' : null;
  assert.equal(s.media_output.pipeline_reason,expectedFallback);
  // Linux packages no H.264 encoder: the companion's software MPEG-2.
  assert.match(s.media_output.composite_encoder,/^(companion_mpeg2|mpeg2_software)$/);
  assert.equal(s.media_output.receiver_capabilities.composited_codec,'mpeg2');
  const report = await f.client.api('/api/cast/report');
  assert.equal(report.delivery.pipeline_reason,expectedFallback);
  assert.match(report.delivery.composite_encoder,/^(companion_mpeg2|mpeg2_software)$/);
  assert.equal(s.media_output.composite_reason,null);
  assert.equal(s.cast_connection.output.target_room_id,connection);assert.equal(f.registrations,1);
  for(const key of ['supports_pitch_shift','supports_runtime_av_offset','supports_track_switch'])assert.equal(s.cast_connection.output.capabilities[key],true,key);
  const uri=f.uri,setActions=()=>f.actions.filter(a=>a==='SetAVTransportURI').length,sets=setActions();
  // The Host's notices and the card labels; invalid models are refused.
  await assert.rejects(f.client.api('/api/cast/overlay',{toast:{key:'k',label:'x',title:'t',expires_at:Date.now()+3_600_000}}),
    e=>e.status===400&&/expiry/i.test(e.data?.error));
  await assert.rejects(f.client.api('/api/cast/overlay',{toast:null,theme:'sepia'}),e=>e.status===400);
  await assert.rejects(f.remote.api('/api/cast/overlay',{toast:null,feedback:[]}));
  const now=Date.now();
  await f.client.api('/api/cast/overlay',{toast:{key:'k',label:'新点歌',title:'Composited fixture',expires_at:now+55_000},
    feedback:[{key:'v',kind:'pitch',label:'变调',value:'+2',expires_at:now+55_000}],labels:{empty:'No songs yet',next:'Up next'},
    theme:'light',motion:true});
  await delay(1500);
  // Switching to this URI already applied the picture change. A duplicate
  // Restart cuts the opening AAC even when it misses the 440 Hz sample window.
  const opening = (await f.client.api('/api/cast/report')).diagnostics.cast.output.composite_timing;
  assert.equal(opening.segments_finished,0,'the opening must be one uninterrupted segment before edits');
  // Another pitch is heard at once under a new address, where the song is;
  // what the receiver still holds of the old one would delay it.
  await f.remote.api('/api/player/key-shift',{key_shift:2});
  const at=(await f.state()).cast.position;
  const tuned=await waitFor(()=>f.uri!==uri&&f.uri,'the address of the new pitch');
  s=await waitFor(async()=>{const s=await f.state();return s.cast.position>=at&&s;},'the song goes on where it was');
  assert.ok(s.cast.position<at+4,`the song goes on where it was: ${at} -> ${s.cast.position}`);
  await delay(2000);
  // A receiver that refuses Pause is not asked for anything else: its stream
  // holds the picture (silence), and play continues from there.
  f.refusePause=true;
  await f.command('pause');s=await f.status('paused');
  assert.equal(s.player_status.is_paused,true);
  await delay(2500);
  await f.command('play');await f.status('streaming');
  await delay(1500);
  assert.equal(f.uri,tuned);assert.equal(setActions(),sets+1,'a pause keeps the address');
  // A seek near the end, under a new address: the song ends, the 3 s card, then the next song. The
  // songs last 30 s: about 20 s of delays fit in before the first one would
  // end by itself, show a card of its own and be re-entered by this seek.
  const first=(await f.state()).current_item.id;
  const open = await waitFor(() => savedPlayback()?.played.find(entry =>
    entry.item_id === first && entry.ended_at == null), 'outgoing playback was persisted');
  await f.command('seek-absolute',{target_seconds:27});
  const sought=await waitFor(()=>f.uri!==tuned&&f.uri,'the address of the seek');
  s=await f.state();
  assert.ok(s.cast.position>=27&&s.cast.position<28.5,`the Host is at the target: ${s.cast.position}`);
  const ended = await waitFor(() => {
    const saved = savedPlayback();
    if (!saved) return false;
    assert.equal(saved.current, first, 'outgoing timestamp must be on disk before the transition promotes Next');
    assert.deepEqual(saved.played.filter(entry => entry.item_id !== first), []);
    return saved.played.find(entry => entry.item_id === first && entry.ended_at != null);
  }, 'ended_at committed during the L2 transition', 15000);
  assert.equal(ended.played_at, open.played_at);
  assert.ok(ended.ended_at >= open.played_at);
  // The end is saved ahead of the picture. The receiver still shows the last
  // seconds, and with them the part of the song that makes it count as played.
  const times = ({threshold_reached, ...entry}) => entry;
  s=await waitFor(async()=>{const s=await f.state();return s.current_item?.id!==first&&s;},'the show advances to the next song',30000);
  assert.equal(s.media_output.pipeline_level,'L2');
  assert.equal(f.uri,sought,'the next song follows in the same stream');
  const [started] = await Promise.all([
    waitFor(() => {
      const saved = savedPlayback();
      if (!saved) return false;
      assert.deepEqual(saved.played.filter(entry => entry.item_id === first).map(times), [times(ended)]);
      return saved.played.find(entry => entry.item_id === s.current_item.id);
    }, 'incoming playback is confirmed on the same live URI'),
    delay(3000),
  ]);
  assert.equal(savedPlayback().played.find(entry => entry.item_id === first).threshold_reached, true, 'the first song was shown to its end');
  assert.ok(started.played_at > ended.ended_at);
  assert.equal(started.ended_at, null);
  const second = s.current_item.id, third = s.playlist[0].id;
  await f.command('next-track', {expected_queue_version:(await f.state()).queue_version});
  await waitFor(async()=> (await f.state()).current_item?.id === third,'manual Next promotes the waiting head');
  const chosen=await waitFor(()=>f.uri!==sought&&f.uri,'the address of the chosen song');
  await waitFor(()=>savedPlayback()?.played.some(entry => entry.item_id === third),
    'the manually promoted song starts after its card');
  assert.ok(savedPlayback()?.played.some(entry => entry.item_id === second && entry.ended_at != null));
  assert.equal((await f.state()).current_item.id, third, 'the card does not advance the queue twice');
  await delay(2500);
  assert.equal(f.uri,chosen);assert.equal(setActions(),sets+3,'one address each for the pitch, the seek and Next');
  const cast=(await f.client.api('/api/cast/report')).diagnostics.cast;
  const outputs=cast.recent_outputs.filter(o=>o.composite_timing);
  assert.deepEqual(outputs.at(-1).composite_timing,cast.output.composite_timing);
  assert.deepEqual(outputs.at(-1).composite_controls,cast.output.composite_controls);
  const shows=outputs.slice(-4),total=name=>shows.reduce((sum,o)=>sum+o.composite_timing[name],0);
  assert.deepEqual(shows.map(o=>(o.composite_controls??[]).map(c=>[c.kind,c.way])),
    [[],[['adjust','new_address'],['pause','in_stream'],['resume','in_stream']],[['seek','new_address']],[['change','new_address']]]);
  for(const control of shows.flatMap(o=>o.composite_controls??[])){
    assert.deepEqual(Object.keys(control).sort(),['confirmed_ms','kind','receiver_lag_ms','way']);
    assert.equal(control.confirmed_ms!==null,control.way==='new_address');
  }
  for(const [index,{composite_timing:timing}] of shows.entries()){
    assert.deepEqual(Object.keys(timing).sort(),['last_audio_gap_us','last_silence_fill_us','lead_ms','min_lead_ms',
      'segments_finished','silent_cuts','total_audio_gap_us','total_silence_fill_us']);
    assert.ok(timing.last_silence_fill_us>=0&&timing.total_silence_fill_us>=timing.last_silence_fill_us);
    // The first address is left before its stream has built up a lead of which to know the least.
    const {min_lead_ms:least,...counts}=timing;
    assert.ok(Object.values(counts).every(Number.isSafeInteger));
    assert.ok(index===0&&least===null||Number.isSafeInteger(least)&&least<=timing.lead_ms,`${index}: ${JSON.stringify(timing)}`);
    assert.equal(timing.last_audio_gap_us,0);
    assert.equal(timing.total_audio_gap_us,0);
  }
  assert.deepEqual([shows[0].composite_timing.segments_finished,shows[0].composite_timing.silent_cuts],[1,0],'the opening is one uninterrupted segment');
  assert.ok(total('silent_cuts')>=3&&total('segments_finished')>=6);
  assert.equal(f.actions.filter(a=>a==='Pause').length,1);
  assert.ok(!f.actions.includes('Seek'),'a live stream is never sought');
  // Back to pure media: the show ends (its capture completes) and the
  // per-song pipeline publishes the current song again.
  s=await f.state();
  await f.client.api('/api/cast/command',{command:'cast.set_device_mode',device_key:device,revision:s.revision,mode:'live'});
  s=await f.state();
  assert.equal(f.uri,chosen,'changing the pure delivery preference does not restart a composited show');
  // An encoder keeps the rate it began with: another rate is another show.
  await f.client.api('/api/cast/command',{command:'cast.set_device_bit_rate',device_key:device,revision:s.revision,bit_rate:4000});
  s=await waitFor(async()=>{const s=await f.state();return f.uri!==chosen&&s.media_output.pipeline_level==='L2'&&!s.media_output.busy&&s;},'a show with the chosen bit rate',30000);
  assert.equal(s.current_item.id,third,'the song goes on');
  const slower=f.uri;
  await f.client.api('/api/cast/command',{command:'cast.set_device_picture',device_key:device,revision:s.revision,picture:'pure'});
  s=await waitFor(async()=>{const s=await f.state();return s.cast.picture==='pure'&&!s.media_output.busy&&s.media_output.pipeline_level!=='L2'&&f.uri!==slower&&s;},'pure picture again',30000);
  assert.equal(s.media_output.composite_encoder,null);assert.equal(s.cast.devices[device].picture,'pure');
  const {headers}=await transfer(f.uri,{method:'HEAD'});
  assert.equal(headers['accept-ranges'],'none','pure media uses the saved live delivery mode instead of the mode at connect time');
  assert.equal(s.cast_connection.output.target_room_id,connection);assert.equal(f.registrations,1);
  for(const [name,address] of [['composited-opening',uri],['composited-tuned',tuned],['composited',sought],['composited-next',chosen]]){
    const show=await waitFor(()=>f.media.find(m=>m.uri===address),`complete ${name} capture`,30000);
    writeFileSync(path.join(process.env.BILIKARA_TEST_CAST_HOME,`${name}.ts`),show.bytes);
  }
  await f.disconnect();assert.equal(f.releases,1);
  process.stdout.write('node-receiver-ok\n');
}finally{await f.close();}
