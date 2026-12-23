// Actual native libav + isolated Rust Host; Node is only a MediaRenderer and
// independent TS observer. No real room addresses, identities or credentials.
import assert from 'node:assert/strict';
import test,{before} from 'node:test';
import {existsSync,mkdtempSync,readFileSync,rmSync,mkdirSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {buildNativeHostTests} from './native_runtime_artifacts.mjs';
import {runNative,root} from './desktop_construction_support.mjs';
import {isolatedEnvironment} from './native_host_support.mjs';
import {inspectTs} from './cast_ts_observer.mjs';
import {testCompanionName} from './libav_prerequisite_support.mjs';

const standaloneReceiver=process.argv.includes('--receiver')||process.argv.includes('--receiver-l1');
let binary;
if(!standaloneReceiver)before(async()=>{binary=await buildNativeHostTests();},{timeout:300000});

if(standaloneReceiver){
  if(process.argv.includes('--receiver-l1'))await import(process.env.BILIKARA_TEST_L1_T4==='1'?'./cast_l1_receiver.mjs':'./native_output_receiver.mjs');
  else await import('./cast_output_receiver.mjs');
}else {
test('P1 real native pipeline and isolated Node MediaRenderer',{timeout:180000},async t=>{
  const companion=process.env.BILIKARA_TEST_LIBAV_COMPANION;assert.ok(companion&&path.isAbsolute(companion)&&existsSync(companion),'actual P1 companion is required');
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-cast-p1-'));t.after(()=>rmSync(home,{recursive:true,force:true}));
  const environment=isolatedEnvironment(home);
  environment.BILIKARA_TEST_CAST_COMPANION=process.env.BILIKARA_TEST_CAST_COMPANION||companion;environment.BILIKARA_TEST_LIBAV_COMPANION=companion;environment.BILIKARA_LIBAV_COMPANION=companion;
  environment.BILIKARA_TEST_CAST_TS=path.join(home,'live.ts');
  const pipeline=await runNative(binary,['--exact','experimental_libav::live_ts::tests::real_pipeline_copy_and_native_ts_inspection','--ignored','--nocapture'],environment,30000);
  assert.equal(pipeline.status,0,pipeline.stdout+pipeline.stderr);inspectTs(readFileSync(environment.BILIKARA_TEST_CAST_TS));
  // A file whose later keyframes open their GOP with earlier pictures: a seek must still be decodable.
  const encode=async(name,...options)=>{const file=path.join(home,name),made=await runNative('ffmpeg',['-hide_banner','-loglevel','error','-y','-f','lavfi',...options,file],process.env,60000);
    assert.equal(made.status,0,made.stderr);return file;};
  environment.BILIKARA_TEST_OPEN_GOP_VIDEO=await encode('open.mp4','-i','testsrc2=s=320x180:r=25','-t','6','-c:v','libx264','-pix_fmt','yuv420p',
    '-x264-params','open-gop=1:keyint=25:min-keyint=25:scenecut=0:bframes=3:b-pyramid=none');
  environment.BILIKARA_TEST_OPEN_GOP_AUDIO=await encode('open.m4a','-i','sine=r=48000','-t','6','-ac','2','-c:a','aac');
  const open=await runNative(binary,['--exact','experimental_libav::live_ts::tests::a_start_inside_an_open_gop_carries_the_parameter_sets','--ignored','--nocapture'],environment,30000);
  assert.equal(open.status,0,open.stdout+open.stderr);
  for(const [start,frames] of [[0,150],[2500000,100]]){
    const decoded=await runNative('ffmpeg',['-hide_banner','-loglevel','error','-i',path.join(home,`live.${start}.ts`),'-map','0:v','-f','framecrc','-'],process.env,30000);
    const shown=decoded.stdout.split(/\r?\n/).filter(line=>/^0,/.test(line)).length;
    assert.ok(shown>=frames-3&&shown<=frames,`${shown} pictures from ${start}: ${decoded.stderr}`);
  }
  const data=path.join(home,'data');mkdirSync(data);
  environment.BILIKARA_TEST_CAST_HOME=data;environment.BILIKARA_TEST_NODE=process.execPath;
  environment.BILIKARA_CF_API_URL='';environment.BILIKARA_CATALOG_SHEETS_URL='';
  const result=await runNative(binary,['--exact','native_host::node_receiver_tests::node_receiver_live_output_integration','--ignored','--nocapture'],environment,90000,root);
  assert.equal(result.status,0,result.stdout+result.stderr);assert.match(result.stdout,/1 passed/);
});

 test('R1 T4 Range, peer aliases, concurrent GETs, keyframe joins and 15-second write-stall contract',{timeout:300000},async()=>{
   // The existing --test build produces both libraries. Local invocations may
   // export only the product path, but T4 must load the sibling fixture exports.
   const product=process.env.BILIKARA_TEST_LIBAV_COMPANION;
   const companion=process.env.BILIKARA_TEST_CAST_COMPANION||(product&&testCompanionName&&path.join(path.dirname(product),testCompanionName));
   assert.ok(companion&&path.isAbsolute(companion)&&existsSync(companion),
     'T4 requires a native test companion: build with libav-companion --test and set BILIKARA_TEST_CAST_COMPANION, or keep the test library beside BILIKARA_TEST_LIBAV_COMPANION; this required suite cannot skip missing inputs');
   const env={...process.env,BILIKARA_TEST_CAST_COMPANION:companion};
   const result=await runNative(binary,['dlna::cast_http::','--include-ignored','--test-threads=1','--nocapture'],env,240000,root);
   assert.equal(result.status,0,result.stdout+result.stderr);
   for(const name of [
     'file_range_boundaries_head_and_common_headers',
     'lan_peer_alias_is_allowed_and_mismatch_is_structured',
     'fifth_get_closes_oldest_and_all_new_gets_return_200',
     'live_midstream_join_uses_playback_keyframe_and_ignores_every_range',
     'real_backpressure_pauses_three_and_ten_seconds_then_resumes',
     'real_backpressure_disconnects_only_after_fifteen_seconds_without_progress',
     'real_companion_file_ts_mp4_live_http_and_t3_lease_cleanup',
     'real_companion_default_burst_join_after_one_point_five_seconds_keeps_all_bytes',
   ])assert.match(result.stdout,new RegExp(name+' \\.\\.\\. ok'));
   assert.match(result.stdout,/0 failed; 0 ignored/,'the full T4 group must execute, including real companion fixtures');
 });
}
