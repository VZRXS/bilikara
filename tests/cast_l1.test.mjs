// Required real native pipelines. FFmpeg only constructs independent fixtures;
// application output still runs through the native DSP, AAC and TS companion.
import assert from 'node:assert/strict';
import test from 'node:test';
import {createHash} from 'node:crypto';
import {mkdtempSync,mkdirSync,readFileSync,rmSync,existsSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {buildNativeHostTests} from './native_runtime_artifacts.mjs';
import {runNative,root} from './desktop_construction_support.mjs';
import {isolatedEnvironment} from './native_host_support.mjs';
import {inspectTs,l2Transport} from './cast_ts_observer.mjs';
import {observeFile} from './cast_l2_media_observer.mjs';

// Decode only in the outer test process. The isolated Host and its receiver
// retain their executable-denying PATH and cannot depend on a media CLI.
async function decodeTone(directory,name,filters=[]){
  const ts=path.join(directory,`${name}.ts`),pcm=path.join(directory,`${name}.f32`);
  const decoded=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG||'ffmpeg',[
    '-hide_banner','-loglevel','error','-y','-i',ts,'-map','0:a:0',...filters,'-ac','1','-ar','48000','-f','f32le',pcm,
  ],process.env,30000);
  assert.equal(decoded.status,0,decoded.stderr);
  const samples=readFileSync(pcm);
  return function tone(start,end){
    const first=Math.round(start*48000),last=Math.round(end*48000);
    assert.ok(samples.length>=last*4,'actual decoded tail');
    let crossings=0,power=0;
    for(let i=first;i<last;i++){
      const value=samples.readFloatLE(i*4);assert.ok(Number.isFinite(value));
      power+=value*value;
      if(i>first&&samples.readFloatLE((i-1)*4)<=0&&value>0)crossings++;
    }
    return {frequency:crossings/(end-start),rms:Math.sqrt(power/(last-first))};
  };
}

async function verifyCastAudio(directory){
  // File delivery rendered the original track at +2 semitones from the start.
  const file=(await decodeTone(directory,'file-dsp'))(1.0,1.5);
  assert.ok(Math.abs(file.frequency-440*2**(2/12))<4,`file render with +2 semitones: ${JSON.stringify(file)}`);
  const tone=await decodeTone(directory,'captured');
  // Sample the opening inside the producer's initial lead (before any edit) and
  // the final state at least one second after the media already delivered when
  // the receiver saw the last edit acknowledged. A slow Host moves that window
  // later instead of sampling before the edits landed; it must still fit.
  const {last_edit_received_seconds:landed}=JSON.parse(readFileSync(path.join(directory,'edits.json'),'utf8'));
  assert.ok(Number.isFinite(landed)&&landed>=0,`edit position: ${landed}`);
  const settled=Math.max(8.0,landed+1.0);
  assert.ok(settled+0.5<=9.9,`edits finished at ${landed.toFixed(2)}s, too late to observe a settled final window`);
  const before=tone(0.7,1.2),after=tone(settled,settled+0.5);
  assert.ok(Math.abs(before.frequency-440)<4,`original 440Hz tone: ${JSON.stringify(before)}`);
  assert.ok(Math.abs(after.frequency-660*2**(2/12))<4,`FLAC track with +2 semitones: ${JSON.stringify(after)}`);
  assert.ok(Math.abs(after.rms/before.rms-0.35)<0.035,`live 35% gain: ${after.rms/before.rms}`);
}

// With a `marker`, a white mark moves 3 pixels a picture: a picture that stands
// still can be told from one that plays.
async function makeVideo(home,name,frames,marker=false){
  const output=path.join(home,name),rate='r=24000/1001',plain=`color=c=blue:s=320x180:${rate}`;
  const source=marker?`${plain}[v];color=c=white:s=12x8:${rate}[m];[v][m]overlay=x=64+mod(3*n\\,204):y=40`:plain;
  const fixture=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG||'ffmpeg',[
    '-hide_banner','-loglevel','error','-y','-f','lavfi','-i',source,
    '-frames:v',String(frames),'-c:v','libx264','-preset','ultrafast','-g','24','-keyint_min','24','-sc_threshold','0','-pix_fmt','yuv420p',
    '-movflags','+faststart',output,
  ],process.env,30000);
  assert.equal(fixture.status,0,fixture.stderr);
  return output;
}

test('vendored native DSP matches the pinned upstream blobs and ships both licenses',()=>{
  const base=path.join(root,'media-libav/signalsmith');
  const manifest=JSON.parse(readFileSync(path.join(base,'sources.json'),'utf8'));
  assert.equal(manifest.schema_version,1);assert.equal(manifest.files.length,22);
  const revisions=new Map([
    ['Signalsmith-Audio/signalsmith-stretch','57b93f4e9206a089a45387eaa39bdc9f310d3308'],
    ['Signalsmith-Audio/linear','7bb1c8f36794d6980080ce817c91f8da8fe56a66'],
  ]);
  const names=new Set();
  for(const file of manifest.files){
    assert.match(file.path,/^[\w./-]+$/);assert.ok(!file.path.split('/').includes('..'));
    assert.ok(!path.isAbsolute(file.path));assert.ok(!names.has(file.path));names.add(file.path);
    assert.ok(revisions.has(file.repository));
    assert.equal(file.revision,revisions.get(file.repository));
    const bytes=readFileSync(path.join(base,file.path));
    assert.equal(createHash('sha256').update(bytes).digest('hex'),file.sha256,file.path);
    assert.equal(createHash('sha1').update(`blob ${bytes.length}\0`).update(bytes).digest('hex'),file.git_blob,file.path);
  }
  for(const license of ['LICENSE.txt','signalsmith-linear/LICENSE.txt']){
    assert.ok(names.has(license));assert.match(readFileSync(path.join(base,license),'utf8'),/Permission is hereby granted/);
  }
});

test('P2 native Signalsmith, AAC/FLAC L1, independent TS and live Host edits',{timeout:240000},async t=>{
  const companion=process.env.BILIKARA_TEST_LIBAV_COMPANION;
  assert.ok(companion&&path.isAbsolute(companion)&&existsSync(companion),'actual L1 companion is required');
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-cast-l1-'));t.after(()=>rmSync(home,{recursive:true,force:true}));
  const binary=await buildNativeHostTests(),env=isolatedEnvironment(home);
  env.BILIKARA_TEST_LIBAV_COMPANION=companion;env.BILIKARA_LIBAV_COMPANION=companion;
  env.BILIKARA_TEST_L1_OUTPUT=path.join(home,'ts');
  for(const name of [
    'experimental_libav::live_audio::native::real_signalsmith_pitch_and_impulse_verify_frequency_and_latency_compensation',
    'experimental_libav::live_audio::tests::real_l1_tracks_offsets_pitch_gain_and_resampling_keep_one_ts_clock',
    'experimental_libav::live_audio::events::tests::real_l1_seek_reports_actual_source_and_preserves_ts_bytes',
  ]){
    const result=await runNative(binary,['--exact',name,'--ignored','--nocapture'],env,30000,root);
    assert.equal(result.status,0,result.stdout+result.stderr);assert.match(result.stdout,/1 passed; 0 failed; 0 ignored/);
  }
  for(const name of ['splice','gradual'])inspectTs(readFileSync(path.join(env.BILIKARA_TEST_L1_OUTPUT,name+'.ts')),{channels:2,sampleRate:48000});
  // P6 retains standalone L1 HLS instead of the retired receiver transport.
  // A one-second GOP keeps startup inside its six-segment window; the former
  // all-IDR fixture made a segment per frame and evicted the first two seconds.
  // Still require all 144 video frames and the same complete TS/audio checks.
  env.BILIKARA_TEST_CAST_VIDEO=await makeVideo(home,'l1-video.mp4',144);
  env.BILIKARA_TEST_CAST_L1='1';env.BILIKARA_TEST_CAST_HOME=path.join(home,'data');mkdirSync(env.BILIKARA_TEST_CAST_HOME);
  env.BILIKARA_TEST_NODE=process.execPath;env.BILIKARA_CF_API_URL='';env.BILIKARA_CATALOG_SHEETS_URL='';
  const result=await runNative(binary,['--exact','native_host::node_receiver_tests::node_receiver_live_output_integration','--ignored','--nocapture'],env,90000,root);
  assert.equal(result.status,0,result.stdout+result.stderr);assert.match(result.stdout,/1 passed; 0 failed; 0 ignored/);
  // P8 additionally routes the same real L1 fixture and edit contract through
  // T4. Keep the independent standalone invocation and every assertion above.
  // Use a longer live fixture to leave steady output after the edits, even
  // when HTTP round trips and the producer's lead put them late in the stream.
  env.BILIKARA_TEST_CAST_VIDEO=await makeVideo(home,'cast-l1-video.mp4',240);
  for(const [key,name,frequency,codec] of [
    ['BILIKARA_TEST_CAST_AUDIO','tone.m4a',440,['-c:a','aac']],
    ['BILIKARA_TEST_CAST_SECOND_AUDIO','second.mp4',660,['-c:a','flac','-strict','-2']],
  ]){
    env[key]=path.join(home,name);
    const audio=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG||'ffmpeg',[
      '-hide_banner','-loglevel','error','-y','-f','lavfi','-i',`sine=frequency=${frequency}:sample_rate=48000:duration=10.1`,
      '-ac','2',...codec,env[key],
    ],process.env,30000);
    assert.equal(audio.status,0,audio.stderr);
  }
  env.BILIKARA_TEST_L1_LATE_VIDEO=await makeVideo(home,'late.mp4',600);env.BILIKARA_TEST_L1_LATE_AUDIO=path.join(home,'late.m4a');
  const late=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG||'ffmpeg',['-hide_banner','-loglevel','error','-y','-f','lavfi','-i','sine=frequency=440:sample_rate=48000:duration=25','-ac','2','-c:a','aac',env.BILIKARA_TEST_L1_LATE_AUDIO],process.env,30000);
  assert.equal(late.status,0,late.stderr);
  const before=await runNative(binary,['--exact','experimental_libav::live_audio::tests::real_l1_reads_sound_from_before_its_start','--ignored','--nocapture'],env,30000,root);
  assert.equal(before.status,0,before.stdout+before.stderr);assert.match(before.stdout,/1 passed; 0 failed; 0 ignored/);
  env.BILIKARA_TEST_L1_T4='1';
  env.BILIKARA_TEST_CAST_HOME=path.join(home,'cast-data');mkdirSync(env.BILIKARA_TEST_CAST_HOME);
  const cast=await runNative(binary,['--exact','native_host::node_receiver_tests::node_receiver_live_output_integration','--ignored','--nocapture'],env,90000,root);
  assert.equal(cast.status,0,cast.stdout+cast.stderr);assert.match(cast.stdout,/1 passed; 0 failed; 0 ignored/);
  await verifyCastAudio(env.BILIKARA_TEST_CAST_HOME);
});

// Inspect actual receiver bytes. A resampler must not hide the gap left by
// cancelling a silent Hold or countdown just before the next Play.
function checkCompositedSplices(bytes){
  const frame=1024*90000/48000;
  let audioEnd,video=0,audio=0,uncovered=0;
  for(let i=0;i+188<=bytes.length;i+=188){
    const p=bytes.subarray(i,i+188);
    assert.equal(p[0],0x47);
    if(!(p[1]&64)||!(p[3]&16))continue;
    const pes=p.subarray(p[3]&32?5+p[4]:4);
    if(pes.length<14||pes.readUIntBE(0,3)!==1||!(pes[7]&128))continue;
    const pts=((pes[9]>>1)&7)*2**30+pes[10]*2**22+(pes[11]>>1)*2**15+pes[12]*128+(pes[13]>>1);
    if((pes[3]&0xe0)===0xc0){
      if(audioEnd!==undefined)assert.equal(pts,audioEnd,`missing AAC at PES ${audio}, expected ${audioEnd}, got ${pts}`);
      audioEnd=pts+frame;
      audio++;
    }else if((pes[3]&0xf0)===0xe0){
      // Even if the Host retargets right after this picture, the receiver
      // must already have audio covering its presentation instant.
      if(audioEnd===undefined||audioEnd<=pts)uncovered++;
      video++;
    }
  }
  assert.ok(audio>100&&video>100,'both tracks captured across the transitions');
  assert.equal(uncovered,0,'video sent ahead of its corresponding AAC');
}

// A receiver decodes in this order. Where a screen gives way to a song with
// reordered pictures, the song's first one is due before it is shown.
function checkDecodingTimes(bytes,name){
  const stamp=(b,at)=>((b[at]>>1)&7)*2**30+b[at+1]*2**22+(b[at+2]>>1)*2**15+b[at+3]*128+(b[at+4]>>1);
  let last,reordered=0,pictures=0;
  for(let i=0;i+188<=bytes.length;i+=188){
    const p=bytes.subarray(i,i+188);
    if(!(p[1]&64)||!(p[3]&16))continue;
    const pes=p.subarray(p[3]&32?5+p[4]:4);
    if(pes.length<19||pes.readUIntBE(0,3)!==1||(pes[3]&0xf0)!==0xe0||!(pes[7]&128))continue;
    const pts=stamp(pes,9),dts=pes[7]&64?stamp(pes,14):pts;
    assert.ok(dts<=pts,`${name}: picture ${pictures} is decoded after it is shown`);
    assert.ok(last===undefined||dts>last,`${name}: picture ${pictures} is decoded ${(last-dts)/90} ms before the last one`);
    last=dts;pictures++;if(dts<pts)reordered++;
  }
  assert.ok(pictures>100&&reordered>50,`${name}: ${reordered} of ${pictures} pictures are reordered`);
}

// Songs in their own pictures between composited screens. The encoder of those
// is a stand-in: Linux packages no H.264 one. Everything else is the product.
// The second song lacks the rim of the screens, like the many of 1906x1080: they take its width.
// The third is a song of 720 lines, and that size is chosen for the receiver.
for(const [shape,song,screen] of [['of its size','320x180','320x180'],['a little wider','952x540','960x540'],['of the chosen size','1280x720',720]])test(`songs pass through a composited stream ${shape} unchanged`,{timeout:180000,skip:process.platform!=='linux'&&'the stand-in for a platform encoder exists only for Linux'},async t=>{
  const companion=process.env.BILIKARA_TEST_LIBAV_COMPANION;
  assert.ok(companion&&path.isAbsolute(companion)&&existsSync(companion),'actual L2 companion is required');
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-cast-passing-'));t.after(()=>rmSync(home,{recursive:true,force:true}));
  const ffmpeg=process.env.BILIKARA_TEST_FIXTURE_FFMPEG||process.env.PATH.split(path.delimiter).map(d=>path.join(d,'ffmpeg')).find(existsSync);
  const run=async args=>{const result=await runNative(ffmpeg,['-hide_banner','-loglevel','error','-y',...args],process.env,60000);assert.equal(result.status,0,result.stderr);return result;};
  const binary=await buildNativeHostTests(),env=isolatedEnvironment(home);
  env.BILIKARA_TEST_LIBAV_COMPANION=companion;env.BILIKARA_LIBAV_COMPANION=companion;env.BILIKARA_TEST_CAST_COMPANION=companion;
  const unit=await runNative(binary,['experimental_libav::copied::tests','--ignored'],env,60000,root);
  assert.equal(unit.status,0,unit.stdout+unit.stderr);assert.match(unit.stdout,/[1-9]\d* passed; 0 failed; 0 ignored/);
  // Reordered pictures and a key picture every two seconds, like real songs.
  // Two pictures shown before each of those need the group before it.
  env.BILIKARA_TEST_CAST_VIDEO=path.join(home,'song.mp4');
  await run(['-f','lavfi','-i',`testsrc2=s=${song}:r=25`,'-t','30','-c:v','libx264','-preset','veryfast','-pix_fmt','yuv420p','-bf','2','-g','50','-keyint_min','50','-sc_threshold','0','-x264-params','open-gop=1',env.BILIKARA_TEST_CAST_VIDEO]);
  for(const [key,name,frequency,codec] of [['BILIKARA_TEST_CAST_AUDIO','tone.m4a',440,['-c:a','aac']],['BILIKARA_TEST_CAST_SECOND_AUDIO','second.mp4',660,['-c:a','flac','-strict','-2']]]){
    env[key]=path.join(home,name);
    await run(['-f','lavfi','-i',`sine=frequency=${frequency}:sample_rate=48000:duration=30`,'-ac','2',...codec,env[key]]);
  }
  env.BILIKARA_TEST_CAST_HOME=path.join(home,'cast-data');mkdirSync(env.BILIKARA_TEST_CAST_HOME);
  Object.assign(env,{BILIKARA_TEST_CAST_L1:'1',BILIKARA_TEST_CAST_COMPOSITED:'1',BILIKARA_TEST_CAST_PASSING:'1',BILIKARA_TEST_CAST_PASSING_BREAKS_US:'17000000',BILIKARA_TEST_CAST_X264:'1',BILIKARA_TEST_FIXTURE_FFMPEG:ffmpeg,
    BILIKARA_TEST_NODE:process.execPath,BILIKARA_CF_API_URL:'',BILIKARA_CATALOG_SHEETS_URL:''});
  if(typeof screen==='number')env.BILIKARA_TEST_CAST_HEIGHT=String(screen);else env.BILIKARA_TEST_CAST_SHOW_SIZE=screen;
  const cast=await runNative(binary,['--exact','native_host::node_receiver_tests::node_receiver_live_output_integration','--ignored','--nocapture'],env,120000,root);
  assert.equal(cast.status,0,cast.stdout+cast.stderr);assert.match(cast.stdout,/1 passed; 0 failed; 0 ignored/);
  // Every slice of a file, by content.
  const slices=async file=>{
    const raw=path.join(home,'pictures.h264');
    await run(['-i',file,'-map','0:v:0','-c','copy','-f','h264',raw]);
    const bytes=readFileSync(raw),starts=[];
    for(let i=0;i+3<bytes.length;i++)if(!bytes[i]&&!bytes[i+1]&&bytes[i+2]===1)starts.push(i+3);
    return starts.map((at,n)=>bytes.subarray(at,n+1<starts.length?starts[n+1]-3:bytes.length)).filter(nal=>[1,5].includes(nal[0]&31))
      .map(nal=>{let end=nal.length;while(end&&!nal[end-1])end--;return createHash('sha1').update(nal.subarray(0,end)).digest('hex');});
  };
  const own=new Set(await slices(env.BILIKARA_TEST_CAST_VIDEO));
  const report=JSON.parse(readFileSync(path.join(env.BILIKARA_TEST_CAST_HOME,'passing.json'),'utf8'));
  for(const [name,least] of [['transitions',100],['transitions-next',100],['composited',60]]){
    const file=path.join(env.BILIKARA_TEST_CAST_HOME,`${name}.ts`),stream=await observeFile(file),pictures=await slices(file);
    checkDecodingTimes(readFileSync(file),name);
    const passed=pictures.filter(slice=>own.has(slice)).length,facts=report[name];
    t.diagnostic(`${name}: ${JSON.stringify({passed,pictures:pictures.length,facts:[facts.passed_segments,facts.passed_pictures,facts.composed_parts,facts.composed_pictures],audio_gaps:stream.audio_gaps})}`);
    assert.deepEqual([stream.lost_sync,stream.continuity_errors,stream.audio_gaps.length,stream.pictures_ahead_of_audio],[0,0,0,0],name);
    assert.ok(stream.longest_picture_step_ms<250,`${name}: no hole: ${stream.longest_picture_step_ms} ms`);
    assert.ok(passed>=least&&pictures.length-passed>=30,`${name}: ${passed} of ${pictures.length} pictures are the song's own`);
    // In the order they are shown, no two are further apart than a picture lasts.
    const shown=(await run(['-i',file,'-map','0:v:0','-c','copy','-f','framecrc','-'])).stdout.split('\n').filter(line=>/^0,/.test(line)).map(line=>Number(line.split(',')[2])).sort((a,b)=>a-b);
    const steps=shown.slice(1).map((pts,i)=>(pts-shown[i])/90);
    assert.ok(steps.length>100&&Math.min(...steps)>10,`${name}: a picture came twice: ${Math.min(...steps)} ms`);
    // Screens join with a short step, and so does a song whose file broke off.
    assert.ok(Math.max(...steps)<=130,`${name}: pictures are missing: ${Math.max(...steps)} ms`);
    if(name==='composited')assert.ok(steps.filter(step=>step>41).length<=1,`${name}: a picture is missing: ${steps.filter(step=>step>41)}`);
    // The show goes on after the report was read.
    // A song from its beginning needs no composed part.
    assert.ok(facts.passed_segments>=1&&(name==='transitions-next'?facts.composed_pictures===0:facts.composed_pictures>=20),JSON.stringify(facts));
    // A decoder without any special care plays it to the end.
    const decoded=await run(['-i',file,'-map','0:v:0','-f','null','-']);
    assert.doesNotMatch(decoded.stderr,/error while decoding|non-existing|missing picture|concealing/i,name);
  }
  // A start between key pictures and nothing else; one notice.
  assert.equal(report.transitions.composed_parts,1,'the seek; the receiver itself stands still for the pause');
  assert.equal(report['transitions-next'].composed_parts,0,'a song from its beginning');
  assert.deepEqual([report.transitions.not_passed,report['transitions-next'].not_passed,report.composited.not_passed],[{},{},{broke:1}],'the broken song goes on composed');
  assert.ok(report.composited.composed_parts>=1&&report.composited.composed_parts<=3,JSON.stringify(report.composited));
});

// L2, the composited cast: the same receiver path with the video re-encoded
// under the Host's overlay. Linux packages no H.264 encoder, so this is the
// companion's software MPEG-2 transcode; platform hardware encoders share
// the muxer, overlay and session contract but need their own devices.
test('continuous composited cast (L2): a pause and the next song in one stream, a pitch, a seek and a chosen song in new ones',{timeout:300000},async t=>{
  const companion=process.env.BILIKARA_TEST_LIBAV_COMPANION;
  assert.ok(companion&&path.isAbsolute(companion)&&existsSync(companion),'actual L2 companion is required');
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-cast-l2-'));t.after(()=>rmSync(home,{recursive:true,force:true}));
  const binary=await buildNativeHostTests(),env=isolatedEnvironment(home);
  env.BILIKARA_TEST_LIBAV_COMPANION=companion;env.BILIKARA_LIBAV_COMPANION=companion;
  env.BILIKARA_TEST_L1_OUTPUT=path.join(home,'ts');
  env.BILIKARA_TEST_L2_RATE_INPUT=path.join(home,'rate.mp4');
  const avc=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG||'ffmpeg',[
    '-hide_banner','-loglevel','error','-y','-f','lavfi','-i','testsrc2=s=1920x1080:r=30',
    '-frames:v','600','-c:v','libx264','-preset','ultrafast','-threads','2','-g','30','-bf','0',
    '-b:v','8M','-minrate','8M','-maxrate','8M','-bufsize','2M','-x264-params','nal-hrd=cbr',
    env.BILIKARA_TEST_L2_RATE_INPUT,
  ],process.env,60000);
  assert.equal(avc.status,0,avc.stderr);
  const unit=await runNative(binary,['--exact','experimental_libav::live_audio::tests::real_l2_transcodes_with_the_overlay_and_muxes_external_units','--ignored','--nocapture'],env,60000,root);
  assert.equal(unit.status,0,unit.stdout+unit.stderr);assert.match(unit.stdout,/1 passed; 0 failed; 0 ignored/);
  const rates=['rate','hold','blank'].map(name=>{
    const bytes=readFileSync(path.join(env.BILIKARA_TEST_L1_OUTPUT,`composited-${name}.ts`));
    const budget=((name==='rate'?8_000_000:2_000_000)+192_000)*1.15;
    const stats=l2Transport(bytes,name==='rate'?20:1,budget);
    t.diagnostic(`L2 ${name} ${JSON.stringify(stats)}`);
    return stats;
  });
  // Allow 15% above video + AAC for transport framing and short-term
  // rate-control variation. The controlled AVC fixture has a 2 Mbit VBV.
  assert.ok(rates[0].video>7_500_000,'exercise the full 8 Mbps plan');
  assert.ok(rates[0].bps<=(8_000_000+192_000)*1.15,'20 s TS average exceeds plan + overhead');
  assert.ok(rates[0].peakBps!==null&&rates[0].peakBps<=(8_000_000+192_000+2_000_000)*1.15,'one-second TS burst exceeds VBV allowance');
  assert.ok(rates[0].maxQueuedBits<=2_000_000,'short-term TS bursts exceed the fixture buffer budget');
  for(const stats of rates){
    assert.equal(stats.nullBps,0,'L2 never publishes null packets');
    // Allow jitter around 20 ms, but catch frame-only PCR at 30 fps (33.3 ms).
    assert.ok(stats.maxPcrMs<=25,`PCR interval ${stats.maxPcrMs} ms`);
  }
  // The fitted picture: the 160x90 source sits in 320x240 with black bars.
  {
    const fitted=path.join(env.BILIKARA_TEST_L1_OUTPUT,'composited-fitted.ts'),raw=path.join(home,'fitted.rgb');
    const frames=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG||'ffmpeg',['-hide_banner','-loglevel','error','-y','-i',fitted,'-frames:v','1','-f','rawvideo','-pix_fmt','rgb24',raw],process.env,30000);
    assert.equal(frames.status,0,frames.stderr);
    const p=readFileSync(raw),at=(x,y)=>[...p.subarray((y*320+x)*3,(y*320+x)*3+3)];
    assert.deepEqual(p.length,320*240*3);
    for(const [x,y] of [[160,10],[160,229]])assert.ok(at(x,y).every(v=>v<8),`letterbox bar at ${x},${y}: ${at(x,y)}`);
  }
  env.BILIKARA_TEST_CAST_VIDEO=await makeVideo(home,'l2-video.mp4',720,true);
  for(const [key,name,frequency,codec] of [
    ['BILIKARA_TEST_CAST_AUDIO','tone.m4a',440,['-c:a','aac']],
    ['BILIKARA_TEST_CAST_SECOND_AUDIO','second.mp4',660,['-c:a','flac','-strict','-2']],
  ]){
    env[key]=path.join(home,name);
    const audio=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG||'ffmpeg',[
      '-hide_banner','-loglevel','error','-y','-f','lavfi','-i',`sine=frequency=${frequency}:sample_rate=48000:duration=30.1`,
      '-ac','2',...codec,env[key],
    ],process.env,30000);
    assert.equal(audio.status,0,audio.stderr);
  }
  env.BILIKARA_TEST_CAST_L1='1';env.BILIKARA_TEST_CAST_COMPOSITED='1';env.BILIKARA_TEST_CAST_SHOW_SIZE='320x180';
  if (process.platform === 'linux') env.BILIKARA_TEST_CAST_SHOW_H264_UNAVAILABLE = '1';
  env.BILIKARA_TEST_CAST_HOME=path.join(home,'cast-data');mkdirSync(env.BILIKARA_TEST_CAST_HOME);
  env.BILIKARA_TEST_NODE=process.execPath;env.BILIKARA_CF_API_URL='';env.BILIKARA_CATALOG_SHEETS_URL='';
  const cast=await runNative(binary,['--exact','native_host::node_receiver_tests::node_receiver_live_output_integration','--ignored','--nocapture'],env,180000,root);
  assert.equal(cast.status,0,cast.stdout+cast.stderr);assert.match(cast.stdout,/1 passed; 0 failed; 0 ignored/);
  // What the receiver read from one address, as it was shown and heard. `kinds`:
  // the video, the held picture and the cards that have to follow each other.
  const watch=async(name,kinds)=>{
    const ts=path.join(env.BILIKARA_TEST_CAST_HOME,`${name}.ts`);
    // Demux first, so an older muxer grouping several ADTS frames per PES
    // cannot produce a false positive for the actual cancellation gap.
    const packets=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFPROBE||'ffprobe',
      ['-v','error','-select_streams','a:0','-show_entries','packet=pts','-of','json',ts],process.env,30000);
    assert.equal(packets.status,0,packets.stderr);
    const aac=JSON.parse(packets.stdout).packets;
    const probe=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFPROBE||'ffprobe',['-v','error','-show_entries','stream=codec_name,width,height,start_time','-of','json',ts],process.env,30000);
    assert.equal(probe.status,0,probe.stderr);
    const streams=JSON.parse(probe.stdout).streams;
    assert.deepEqual(streams.map(s=>s.codec_name).sort(),['aac','mpeg2video']);
    assert.deepEqual(streams.filter(s=>s.width).map(s=>[s.width,s.height]),[[320,180]]);
    // One decodable stream: frame times only increase, without holes.
    // Read JSON, not CSV: MPEG-2 frames carry pan-scan and GOP timecode side
    // data, which ffprobe still emits as empty CSV fields ("1.041711,").
    const times=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFPROBE||'ffprobe',['-v','error','-select_streams','v:0','-show_entries','frame=best_effort_timestamp_time','-of','json',ts],process.env,60000);
    assert.equal(times.status,0,times.stderr);
    const pts=JSON.parse(times.stdout).frames.map(frame=>Number(frame.best_effort_timestamp_time));
    assert.ok(pts.length>0,'decoded video frames');
    pts.forEach((time,i)=>assert.ok(Number.isFinite(time),`frame ${i} has a timestamp: ${time}`));
    for(let i=1;i<pts.length;i++){
      assert.ok(pts[i]>pts[i-1],`frame ${i} time ${pts[i]} after ${pts[i-1]}`);
      assert.ok(pts[i]-pts[i-1]<0.2,`no hole at frame ${i}: ${pts[i-1]} -> ${pts[i]}`);
    }
    const rgb=path.join(home,`${name}.rgb`);
    const frames=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG||'ffmpeg',['-hide_banner','-loglevel','error','-y','-i',ts,'-map','0:v:0','-vsync','passthrough','-f','rawvideo','-pix_fmt','rgb24',rgb],process.env,60000);
    assert.equal(frames.status,0,frames.stderr);
    const pixels=readFileSync(rgb),size=320*180*3,count=pixels.length/size;
    assert.equal(count,pts.length,'every frame decodes');
    // Share of a region that is the source's blue.
    const blue=(frame,[x0,y0,x1,y1])=>{
      let shown=0;
      for(let y=y0;y<y1;y++)for(let x=x0;x<x1;x++){const i=frame*size+(y*320+x)*3;if(pixels[i+2]>150&&pixels[i]<100)shown++;}
      return shown/((x1-x0)*(y1-y0));
    };
    const corner=[8,150,40,172],toast=[6,8,60,16];
    // Where the moving mark is, or null under a card.
    const mark=frame=>{
      if(blue(frame,corner)<0.1)return null;
      let sum=0,shown=0;
      for(let y=42;y<46;y++)for(let x=60;x<284;x++)if(pixels[frame*size+(y*320+x)*3]>150){sum+=x;shown++;}
      return shown?sum/shown:null;
    };
    const marks=Array.from({length:count},(_,frame)=>mark(frame)),runs=[];
    for(let i=0;i<count;i++){
      const beside=marks[i-1]===undefined?marks[1]:marks[i-1];
      // A capture can begin with the one picture that its first screen fades in over.
      const still=marks[i]!==null&&(beside===null?i===0:Math.abs(marks[i]-beside)<1);
      const k=marks[i]===null?'card':still?'held':'video';
      if(runs.at(-1)?.kind===k)runs.at(-1).end=i;else runs.push({kind:k,start:i,end:i});
    }
    // The up-next screen fades in over the first picture of its song.
    for(let i=runs.length-1;i>0;i--)if(runs[i].kind==='card'&&runs[i-1].kind==='held'){runs[i].start=runs[i-1].start;runs.splice(i-1,1);}
    const seconds=run=>pts[run.end]-pts[run.start]+(pts[run.end+1]??pts[run.end]+1/30)-pts[run.end];
    assert.deepEqual(runs.map(r=>r.kind),kinds,JSON.stringify([name,...runs.map(r=>[r.kind,seconds(r).toFixed(2)])]));
    // It also fades out over the song that already plays, and a song goes on with
    // the picture it was held at. Every new AAC encoder emits one priming frame
    // before its first picture, which tells where Play starts.
    const silences=runs.filter(run=>run.kind!=='video');
    for(const silent of silences){
      const shown=silent.end;
      let first=shown+1;
      while(!aac.some(p=>Math.abs(p.pts-(Math.round(pts[first]*90000)-1920))<=1)){
        first--;assert.ok(first>shown-15,`no start of Play near ${pts[shown]} s`);
      }
      silent.end=first-1;
      if(silent.kind==='held')assert.ok(first>=shown,`held to the end: ${shown-first} pictures`);
      // Its eased exit lets the blue through after four or five; a cut, at once.
      else assert.ok(shown-first>=2,`the song plays under the leaving screen: ${shown-first+1} pictures`);
    }
    // Use the decoded pixels to identify each silent segment independently of
    // the producer. Compare in 90 kHz ticks. Each new AAC encoder emits one
    // priming frame before the first picture, including on the following Play.
    const failures=[];
    for(const silent of silences){
      const start=Math.round(pts[silent.start]*90000);
      // A held picture keeps its source's 24000/1001 cadence, also behind a card.
      const last=Math.round(pts[silent.end]*90000);
      const duration=last-Math.round(pts[silent.end-1]*90000);
      assert.ok(Math.abs(duration-90000*1001/24000)<=1,`${silent.kind} cadence ${duration}`);
      const videoEnd=last+duration;
      const nextAudio=Math.round(pts[silent.end+1]*90000)-1920;
      const boundary=aac.findIndex(p=>p.pts>=nextAudio-1);
      assert.ok(boundary>0&&Math.abs(aac[boundary].pts-nextAudio)<=1,'next Play priming AAC');
      const audioEnd=aac[boundary-1].pts+1920;
      const gap=aac[boundary].pts-audioEnd;
      const tail=audioEnd-videoEnd;
      t.diagnostic(`${name}: ${silent.kind} at ${start} ticks: AAC gap ${gap/90} ms, audio minus picture ${tail/90} ms`);
      if(gap!==0||tail< -1||tail>1920){
        failures.push({kind:silent.kind,start,gapMs:gap/90,audioMinusVideoMs:tail/90});
      }
    }
    assert.deepEqual(failures,[],'cancelled silent segments must cover the last picture and join without a gap');
    for(let i=1;i<aac.length;i++){
      const delta=aac[i].pts-aac[i-1].pts;
      assert.equal(delta,1920,`AAC frame ${i} at ${aac[i].pts}: ${(delta-1920)/90} ms gap`);
    }
    checkCompositedSplices(readFileSync(ts));
    const audioStart=Number(streams.find(s=>s.codec_name==='aac').start_time);
    const tone=await decodeTone(env.BILIKARA_TEST_CAST_HOME,name);
    const at=(frame,offset,length)=>{const start=pts[frame]+offset-audioStart;assert.ok(start>=0,'audio window inside the capture');return tone(start,start+length);};
    for(const run of silences){
      const quiet=at(run.start,0.3,Math.max(0.2,seconds(run)-0.6));
      assert.ok(quiet.rms<0.01,`${name}: ${run.kind} silence ${JSON.stringify(quiet)}`);
    }
    // Host notices ride on the video, also after the next song began.
    const last=runs.at(-1);
    assert.ok(blue(runs.find(run=>run.kind==='video').end,toast)<0.2&&blue(last.end,toast)<0.2,`${name}: request toast`);
    // A single card stands in the first slot, whose lower edge is above the middle.
    assert.ok(blue(last.end,[297,64,312,86])<0.2,`${name}: right-edge operation feedback`);
    assert.ok(blue(last.end,[120,120,200,170])>0.95,`${name}: video elsewhere`);
    return {runs,seconds,at};
  };
  // Audio on the same clock: 440 Hz, then +2 semitones under every address of
  // this song that follows. The next song starts at its own (neutral) key. Each new segment
  // fades its audio in over a few hundred milliseconds.
  const sounds=(name,{at},run,frequency)=>{
    const heard=at(run.start,0.8,0.5);
    assert.ok(heard.rms>0.05&&Math.abs(heard.frequency-frequency)<4,`${name} at ${frequency} Hz ${JSON.stringify(heard)}`);
  };
  const raised=440*2**(2/12);
  {
    const show=await watch('composited-opening',['video']),begin=show.at(show.runs[0].start,0.6,0.4);
    assert.ok(Math.abs(begin.frequency-440)<4,`opening 440 Hz ${JSON.stringify(begin)}`);
  }
  {
    const show=await watch('composited-tuned',['video','held','video']),[opening,held,resumed]=show.runs;
    assert.ok(show.seconds(held)>1.8&&show.seconds(held)<3.6,`held picture ${show.seconds(held)}`);
    sounds('the new pitch',show,opening,raised);
    sounds('after the pause',show,resumed,raised);
  }
  {
    // It begins at the target: the last 3 s of the song, not the rest of its
    // 30 s. The interval of 3 s and, as on the page, half a second on either side.
    const show=await watch('composited',['video','card','video']),[ending,card,next]=show.runs;
    assert.ok(show.seconds(ending)>2.5&&show.seconds(ending)<3.5,`seeked song ${show.seconds(ending)}`);
    assert.ok(Math.abs(show.seconds(card)-4)<0.2,`3 s card ${show.seconds(card)}`);
    assert.ok(show.seconds(next)>2,`next song ${show.seconds(next)}`);
    sounds('the seeked song',show,ending,raised);
    sounds('the next song',show,next,440);
  }
  {
    const show=await watch('composited-next',['card','video']),[card,chosen]=show.runs;
    assert.ok(Math.abs(show.seconds(card)-4)<0.2,`3 s manual Next card ${show.seconds(card)}`);
    sounds('the chosen song',show,chosen,440);
  }
});

test('L1 rejects actual decoded PCM timestamp holes instead of concealing them',{timeout:240000},async t=>{
  const companion=process.env.BILIKARA_TEST_LIBAV_COMPANION;
  assert.ok(companion&&path.isAbsolute(companion)&&existsSync(companion));
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-l1-gap-'));t.after(()=>rmSync(home,{recursive:true,force:true}));
  const video=path.join(home,'video.mp4'),audio=path.join(home,'audio.m4a');
  for(const [fixture,output,encoding] of [
    ['video-reordered-start.mp4',video,['-c','copy']],
    ['audio.m4a',audio,['-af','asetpts=N/SR/TB+floor(N/12000)*0.02/TB','-c:a','aac','-ar','48000']],
  ]){
    const result=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFMPEG||'ffmpeg',['-hide_banner','-loglevel','error','-y','-stream_loop','-1','-i',path.join(root,'tests/fixtures/bbdown',fixture),'-t','3',...encoding,'-movflags','+faststart',output],process.env,30000);
    assert.equal(result.status,0,result.stderr);
  }
  // Independent FFmpeg decoding proves this is a real sample-clock gap, not
  // a mocked error result or a malformed/unsupported container.
  const facts=await runNative(process.env.BILIKARA_TEST_FIXTURE_FFPROBE||'ffprobe',['-v','error','-select_streams','a:0','-show_frames','-show_streams','-show_entries','stream=time_base,sample_rate:frame=best_effort_timestamp,nb_samples','-of','json',audio],process.env,30000);
  assert.equal(facts.status,0,facts.stderr);
  const {frames,streams}=JSON.parse(facts.stdout);assert.equal(streams[0].time_base,'1/48000');assert.equal(streams[0].sample_rate,'48000');
  assert.ok(frames.some((f,i)=>i>0&&Number(f.best_effort_timestamp)-Number(frames[i-1].best_effort_timestamp)-frames[i-1].nb_samples>48),'the fixture must contain a decoded timestamp hole greater than quantization');
  const binary=await buildNativeHostTests(),env=isolatedEnvironment(home);
  env.BILIKARA_TEST_LIBAV_COMPANION=companion;env.BILIKARA_TEST_L1_GAP_VIDEO=video;env.BILIKARA_TEST_L1_GAP_AUDIO=audio;
  const result=await runNative(binary,['--exact','experimental_libav::live_audio::tests::real_l1_rejects_pcm_timestamp_holes','--ignored','--nocapture'],env,30000,root);
  assert.equal(result.status,0,result.stdout+result.stderr);assert.match(result.stdout,/1 passed; 0 failed; 0 ignored/);
});
