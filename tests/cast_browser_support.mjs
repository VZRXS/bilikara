// Scenarios for the production DOM and modules of the device dialog.
// HTTP and native-window boundaries are fixtures; no receiver qualification.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {chromium} from 'playwright';

export const read=name=>readFileSync(new URL(`../static/${name}`,import.meta.url),'utf8');
export const dictionary=JSON.parse(read('i18n.json')).languages;
const html=read('index.html');
const section=id=>html.slice(html.lastIndexOf('<section',html.indexOf(`id="${id}"`)),html.indexOf('</section>',html.indexOf(`id="${id}"`))+10);
const settings=section('cast-settings')+section('cast-preferences');
const modal=html.slice(html.indexOf('<div class="selection-modal hidden" id="cast-modal"'),html.indexOf('<script src="/part-selector.js"'));
export function appSection(start,end){const app=read('app.js'),a=app.indexOf(start),b=app.indexOf(end,a);assert.ok(a>=0&&b>a,start);return app.slice(a,b);}

// Camera APIs need a secure context; about:blank is not one, localhost is.
export async function secureFixtureOrigin(page){
  await page.route('http://localhost/fixture',route=>route.fulfill({contentType:'text/html',body:'<!doctype html><html></html>'}));
  await page.goto('http://localhost/fixture');
}

// Loads the bundled QR reader/generator and replaces getUserMedia with a canvas
// stream; fixtureQrFile(text) builds a PNG File for the import inputs.
export async function installCameraFixture(page,cameraQr=''){
  await page.addScriptTag({content:read('qr-decoder.js')});
  await page.addScriptTag({content:read('qrcode-generator.js')});
  await page.evaluate(cameraQr=>{
    const draw=text=>{
      const canvas=document.createElement('canvas'),scale=6;let n=21,code=null;
      if(text){code=qrcode(0,'M');code.addData(text);code.make();n=code.getModuleCount();}
      canvas.width=canvas.height=(n+8)*scale;const context=canvas.getContext('2d');
      context.fillStyle='#fff';context.fillRect(0,0,canvas.width,canvas.height);context.fillStyle='#000';
      if(code)for(let y=0;y<n;y++)for(let x=0;x<n;x++)if(code.isDark(y,x))context.fillRect((x+4)*scale,(y+4)*scale,scale,scale);
      return canvas;
    };
    window.fixtureQrFile=text=>new Promise(resolve=>draw(text).toBlob(blob=>resolve(new File([blob],'qr.png',{type:'image/png'}))));
    window.fixtureCameraCalls=0;
    navigator.mediaDevices.getUserMedia=async()=>{
      fixtureCameraCalls++;const canvas=draw(cameraQr),context=canvas.getContext('2d'),image=context.getImageData(0,0,canvas.width,canvas.height);
      const stream=canvas.captureStream(10);
      // Every stream handed out, for tests that count live cameras.
      (window.fixtureCameraStreams||=[]).push(stream);
      // Keep producing frames so the video element advances.
      const timer=setInterval(()=>context.putImageData(image,0,0),100);stream.getTracks()[0].addEventListener('ended',()=>clearInterval(timer));
      return stream;
    };
  },cameraQr);
}

export async function openManage(t,{engine=chromium,width=700,height=800,language='zh',platform='desktop',selfTest=false,hasTouch=true,realScanner=false,cameraQr='',view=realScanner||cameraQr?'scan':'devices'}={}){
  const browser=await engine.launch({headless:true,args:engine===chromium?['--autoplay-policy=no-user-gesture-required']:[]});
  t.after(()=>browser.close());
  const page=await browser.newPage({viewport:{width,height},hasTouch});
  if(realScanner)await secureFixtureOrigin(page);
  const errors=[];page.on('pageerror',error=>errors.push(error.message));t.after(()=>assert.deepEqual(errors,[]));
  await page.setContent(`<html data-host-platform="${platform}"><head><style>${['accent-palette.css','styles.css','request-tabs.css','song-detail.css','ui-surfaces.css','media-output.css','cast-ui.css'].map(read).join('\n')}
    body{margin:0;min-width:0;}#settings{padding:14px;max-width:440px;}#settings .cast-settings{display:block;}
    </style></head><body><main id="settings">${settings}</main>${modal}<div id="android-my-scroll"></div></body></html>`);
  await page.evaluate(({dictionary,language,selfTest})=>{
    window.dictionary=dictionary;window.language=language;
    const data={revision:5,state_revision:5,playback_generation:3,current_item:{id:'song'},
      cast_connection:{state_epoch:'fixture',revision:5,connected:false,room_name:null,busy:false},
      ktv_assistance:{host_epoch:'fixture',revision:5,devices:[],session:null},
      cast:{phase:'idle',operation_id:0,connected:false,owns_playback:false,renderers:[{device_key:'one',label:'Living room',preferences_persisted:false},{device_key:'two',label:'Other room',preferences_persisted:true}],devices:{one:{mode:'auto'}},...(selfTest?{self_test:{}}:{})},
      media_output:{target:'local',requested_target:'local',status:'stopped',available:true,authorized:false,can_manage:true,busy:false},player_settings:{key_shift:0}};
    window.state={data,translations:dictionary,recentDiagnosticErrors:[],presentationSession:{mode:'singleScreen',phase:'inactive',generation:0},presentationControlBusy:false};
    const calls=[],waiting=[],messages=[];let refreshes=0;
    const sync=()=>{BilikaraCast.sync(state.data.cast_connection);window.syncOutput();};
    window.t=(key,values={})=>Object.entries(values).reduce((text,[name,value])=>text.replaceAll(`{${name}}`,String(value)),dictionary[window.language][key]||key);
    window.setAppMessage=message=>messages.push(message);
    window.render=sync;window.closeCacheAdvancedInfo=()=>{};window.syncPresentationPanelVisibility=()=>{};
    window.setRemoteQrPinned=()=>{};window.bindHostContextualInfo=()=>{};window.renderPresentationHostSurface=()=>{};
    window.BilikaraKtvScanner={surface:({onDecode})=>(window.fixtureDecode=onDecode,{capture:document.createElement('button'),gallery:document.createElement('button'),stop(){},suspend(){},setDisabled(){},open:async()=>{window.fixtureScanOpens=(window.fixtureScanOpens||0)+1;},waitingForAndroidPermission:()=>false,video:{hidden:true}}),validOfficial:url=>/^https?:\/\/wx\.chunk\.cn(?::\d+)?\//i.test(url)};
    window.apiPost=(path,payload)=>{
      if(path==='/api/cast/classify-qr')return Promise.resolve({code:fixture.qrCodes[payload.origin]??null});
      calls.push({path,payload});return new Promise((resolve,reject)=>waiting.push({path,resolve,reject}));
    };
    window.acceptHostStateSnapshot=value=>{if(value.state_revision<state.data.state_revision)return false;state.data=value;return true;};
    window.fetch=async path=>{
      if(path==='/api/state'){
        refreshes++;state.data.revision++;state.data.state_revision++;state.data.cast_connection.revision=state.data.state_revision;
        state.data.ktv_assistance.revision=state.data.state_revision;
      }
      return {ok:true,json:async()=>({ok:true,data:path==='/api/ktv/host'?state.data.ktv_assistance:path.endsWith('/report')?{text:'Safe diagnostic summary',diagnostics:{cast_self_test:{schema_version:1,conclusion:{decision_row:2},cells:[]}}}:structuredClone(state.data)})};
    };
    window.tauriInvoke=()=>null;
    window.handlePresentationSession=async value=>{state.presentationSession=value;BilikaraCast.syncPresentation();};
    window.deactivateLocalPresentation=async()=>{calls.push({native:'closeExternalScreen'});state.presentationSession.phase='recovering';};
    window.saveTauriBackendDownload=()=>apiPost('/fixture/save',{});
    window.BilikaraDiagnosticsCopy={copyText:value=>apiPost('/fixture/copy',{text:value})};
    window.fixture={state,calls,messages,qrCodes:{},refreshes:()=>refreshes,
      update(patch){for(const key of ['cast','cast_connection','media_output'])if(patch[key])patch[key]={...state.data[key],...patch[key]};Object.assign(state.data,patch);sync();},
      resolve(value,path){const at=path?waiting.findIndex(p=>p.path===path):0;if(at<0||!waiting.length)throw Error('No pending request '+path);waiting.splice(at,1)[0].resolve(value);},
      reject(code,path){const at=path?waiting.findIndex(p=>p.path===path):0;waiting.splice(at,1)[0].reject({code});},
      language(value){window.language=value;document.documentElement.lang=value;document.querySelectorAll('[data-i18n]').forEach(n=>n.textContent=t(n.dataset.i18n));document.dispatchEvent(new Event('bilikara:i18n'));},
      finishPhysical(){state.presentationSession={mode:'singleScreen',phase:'inactive',generation:2};BilikaraCast.syncPresentation();},
      native(){window.tauriInvoke=()=>async(command,args)=>{calls.push({native:command,args});return {mode:args.active?'networkRenderer':'singleScreen',phase:args.active?'active':'inactive',generation:args.generation+1};};},
    };
  },{dictionary,language,selfTest});
  await page.addScriptTag({content:read('export-guard.js')});
  await page.addScriptTag({content:read('help-text.js')});
  await page.addScriptTag({content:read('media-output.js')});
  await page.addScriptTag({content:read('cast-self-test.js')});
  await page.addScriptTag({content:appSection('function syncMediaOutputComponents()', 'function holdLocalPlaybackForNetworkOutput()')+'\nwindow.syncOutput=syncMediaOutputComponents;'});
  await page.evaluate(()=>{window.fixtureScannerSurface=BilikaraKtvScanner.surface;});
  // realScanner: the production camera/import surface and QR reader; the
  // camera is a canvas stream showing cameraQr (blank when absent).
  if(realScanner)await installCameraFixture(page,cameraQr);
  await page.addScriptTag({content:read('ktv-scanner.js')});
  if(!realScanner)await page.evaluate(()=>{window.BilikaraKtvScanner={...BilikaraKtvScanner,surface:fixtureScannerSurface};});
  await page.addScriptTag({content:appSection('function recordHostDiagnosticError(', 'function setAppMessage(')});
  await page.addScriptTag({content:appSection('function syncCastPreferences()','function renderEarMonitorHostSetting()')});
  // This Host scanned a code last time, so the dialog opens at the scanner.
  await page.evaluate(()=>{const kept=new Map([['bilikara.cast.view','scan']]);Object.defineProperty(window,'localStorage',{configurable:true,value:{getItem:key=>kept.get(key)??null,setItem:(key,value)=>{kept.set(key,String(value));}}});});
  await page.addScriptTag({content:read('cast-ui.js')});
  await page.evaluate(language=>{fixture.language(language);render();},language);
  await page.locator('#cast-open').click();
  // The list with the first receiver's options open, or the scan view.
  if(view==='devices'){await page.locator('#cast-view-devices').click();await openOptions(page,'one');}
  await page.waitForFunction(()=>!document.getElementById('cast-open').hasAttribute('aria-busy'));
  await page.locator('#cast-modal').evaluate(async modal=>{
    await Promise.all(modal.getAnimations({subtree:true}).map(animation=>animation.finished.catch(()=>{})));
  });
  return page;
}

export async function openOptions(page,device){
  const toggle=page.locator(`[data-cast-device="${device}"] .cast-device-toggle`);
  if(await toggle.count()&&await toggle.getAttribute('aria-expanded')!=='true')await toggle.click();
}
export async function idle(page,selector){await page.waitForFunction(selector=>!document.querySelector(selector).hasAttribute('aria-busy'),selector);}
