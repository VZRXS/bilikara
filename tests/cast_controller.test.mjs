// Required real companion and isolated native Host. No device qualification.
import assert from 'node:assert/strict';
import test,{before} from 'node:test';
import {existsSync,mkdtempSync,mkdirSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import path from 'node:path';
import {buildNativeHostTests} from './native_runtime_artifacts.mjs';
import {runNative,root} from './desktop_construction_support.mjs';
import {isolatedEnvironment} from './native_host_support.mjs';

let binary;
// Current compiler-artifact selection has its own preparation deadline. The
// playback deadline must not include a queued rebuild on a shared HDD.
before(async()=>{binary=await buildNativeHostTests();},{timeout:300000});

for(const dlna of [false,true])test(`${dlna?'ordinary DLNA':'Pure K'} R1 real controller, Pause/Seek, next, receiver EOF and local recovery`,{timeout:240000},async t=>{
  const companion=process.env.BILIKARA_TEST_LIBAV_COMPANION;
  assert.ok(companion&&path.isAbsolute(companion)&&existsSync(companion),'actual L1 companion is required');
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-cast-controller-'));t.after(()=>rmSync(home,{recursive:true,force:true}));
  const env=isolatedEnvironment(home);
  Object.assign(env,{BILIKARA_TEST_CAST_COMPANION:companion,BILIKARA_TEST_LIBAV_COMPANION:companion,BILIKARA_LIBAV_COMPANION:companion,
    BILIKARA_TEST_CAST_CONTROLLER:'1',BILIKARA_TEST_CAST_HOME:path.join(home,'data'),
    BILIKARA_TEST_NODE:process.execPath,BILIKARA_TEST_CAST_DLNA:dlna?'1':'0',
    BILIKARA_TEST_CAST_REPORT:path.join(home,'receiver-report.json'),BILIKARA_CF_API_URL:'',BILIKARA_CATALOG_SHEETS_URL:''});
  mkdirSync(env.BILIKARA_TEST_CAST_HOME);
  const result=await runNative(binary,['--exact','native_host::node_receiver_tests::node_receiver_live_output_integration','--ignored','--nocapture'],env,90000,root);
  assert.equal(result.status,0,result.stdout+result.stderr);assert.match(result.stdout,/1 passed; 0 failed; 0 ignored/);
  const report=JSON.parse(readFileSync(env.BILIKARA_TEST_CAST_REPORT,'utf8'));
  assert.equal(report.connection_type,dlna?'dlna':'purek');assert.equal(report.qualified,false);
  assert.ok(report.stream_bytes>0);assert.equal(report.video_frames,24);
  for(const action of ['GetProtocolInfo','Stop','SetAVTransportURI','Play','GetTransportInfo'])assert.ok(report.actions[action]>0,action);
  assert.ok(report.actions.Pause>0);assert.ok(report.actions.Seek>0);
  assert.equal(report.actions.SetDeviceAuthorization===undefined,dlna);
  assert.equal(report.empty_metadata_retry,dlna);
  if(dlna&&process.env.BILIKARA_TEST_DLNA_EVIDENCE){
    assert.ok(path.isAbsolute(process.env.BILIKARA_TEST_DLNA_EVIDENCE));
    writeFileSync(process.env.BILIKARA_TEST_DLNA_EVIDENCE,JSON.stringify(report,null,2)+'\n','utf8');
  }
});
