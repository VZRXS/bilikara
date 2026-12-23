// Whole native Host "Find devices" against a loopback receiver that answers
// like an unpaired DpsPlayer; the page is driven by cast_scan_gate_browser.mjs.
import assert from 'node:assert/strict';
import test,{before} from 'node:test';
import {mkdtempSync,mkdirSync,rmSync} from 'node:fs';
import {homedir,tmpdir} from 'node:os';
import path from 'node:path';
import {buildNativeHostTests} from './native_runtime_artifacts.mjs';
import {runNative,root} from './desktop_construction_support.mjs';
import {isolatedEnvironment} from './native_host_support.mjs';

// The isolated environment replaces LOCALAPPDATA/HOME; keep Playwright's browsers.
function playwrightBrowsers(){
  if(process.env.PLAYWRIGHT_BROWSERS_PATH)return process.env.PLAYWRIGHT_BROWSERS_PATH;
  if(process.platform==='win32')return path.join(process.env.LOCALAPPDATA||path.join(homedir(),'AppData','Local'),'ms-playwright');
  if(process.platform==='darwin')return path.join(homedir(),'Library','Caches','ms-playwright');
  return path.join(process.env.XDG_CACHE_HOME||path.join(homedir(),'.cache'),'ms-playwright');
}

let binary;
before(async()=>{binary=await buildNativeHostTests();},{timeout:300000});

test('Find devices lists an unpaired DpsPlayer (pupnp 204) for scan authorization and its scan action sends nothing',{timeout:180000},async t=>{
  const home=mkdtempSync(path.join(tmpdir(),'bilikara-cast-scan-'));t.after(()=>rmSync(home,{recursive:true,force:true}));
  const env=isolatedEnvironment(home);
  Object.assign(env,{BILIKARA_TEST_CAST_SCAN_HOME:path.join(home,'data'),BILIKARA_TEST_NODE:process.execPath,
    PLAYWRIGHT_BROWSERS_PATH:playwrightBrowsers(),BILIKARA_CF_API_URL:'',BILIKARA_CATALOG_SHEETS_URL:''});
  mkdirSync(env.BILIKARA_TEST_CAST_SCAN_HOME);
  const result=await runNative(binary,['--exact','native_host::cast_scan_gate_tests::host_find_devices_lists_unpaired_dpsplayer_for_scan_authorization','--ignored','--nocapture'],env,150000,root);
  assert.equal(result.status,0,result.stdout+result.stderr);
  assert.match(result.stdout,/1 passed; 0 failed; 0 ignored/);
});
