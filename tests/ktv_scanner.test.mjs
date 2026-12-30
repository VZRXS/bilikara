import assert from 'node:assert/strict';
import {test} from 'node:test';
import {readFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import vm from 'node:vm';
import {sourceIndex} from './frontend_contract_support.mjs';
import {screenPhoto} from './qr_photo_fixture.mjs';
const require=createRequire(import.meta.url),qr=require('../static/qrcode-generator.js'),jsQR=require('../static/qr-decoder.js');
const source=readFileSync(new URL('../static/ktv-scanner.js',import.meta.url),'utf8');
function pixels(text,scale=5){const code=qr(0,'M');code.addData(text);code.make();const n=code.getModuleCount(),width=(n+8)*scale,data=new Uint8ClampedArray(width*width*4).fill(255);for(let y=0;y<n;y++)for(let x=0;x<n;x++)if(code.isDark(y,x))for(let dy=0;dy<scale;dy++)for(let dx=0;dx<scale;dx++){const p=(((y+4)*scale+dy)*width+(x+4)*scale+dx)*4;data[p]=data[p+1]=data[p+2]=0;}return{width,height:width,data};}
function canvas(image){return{width:image.width,height:image.height,getContext:()=>({getImageData:()=>({...image,data:new Uint8ClampedArray(image.data)})})};}
const homePrefix='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678&name=';
function bytePixels(bytes){const previous=qr.stringToBytes;try{qr.stringToBytes=()=>Array.from(bytes);return pixels('synthetic bytes');}finally{qr.stringToBytes=previous;}}
function environment({dataset={},userAgent='',BarcodeDetector,image=null,workerUrl='',TextDecoder:Decoder=TextDecoder}={}){
 const timers=new Set(),urls=new Set();let cameraResolve,cameraReject;
 const video={hidden:true,srcObject:null,pause(){},async play(){}},context={jsQR,BarcodeDetector,TextDecoder:Decoder,isSecureContext:true,navigator:{userAgent,mediaDevices:{getUserMedia:()=>new Promise((resolve,reject)=>{cameraResolve=resolve;cameraReject=reject;})}},
  document:{documentElement:{dataset},currentScript:{src:workerUrl},createElement:()=>image?{...canvas(image),getContext:()=>({fillRect(){},drawImage(){},getImageData:()=>({...image,data:new Uint8ClampedArray(image.data)})})}:{}},performance,requestAnimationFrame:()=>1,cancelAnimationFrame(){},
  URL:class extends URL{static createObjectURL(){urls.add('blob:owned');return'blob:owned';}static revokeObjectURL(url){urls.delete(url);}},
  Image:class{constructor(){this.naturalWidth=image?.width;this.naturalHeight=image?.height;}set src(value){this.value=value;if(value&&image)queueMicrotask(()=>this.onload?.());}},
  setTimeout(fn,ms){const id=setTimeout(fn,ms);timers.add(id);return id;},clearTimeout(id){timers.delete(id);clearTimeout(id);}};
 context.window=context;vm.runInNewContext(source,context);
 return{context,video,timers,urls,cameraResolve:value=>cameraResolve(value),cameraReject:error=>cameraReject(error),scanner:context.BilikaraKtvScanner};
}

test('Android Host permission hidden/visible preserves the pending request and starts its first preview',async()=>{
 const e=environment({dataset:{nativeHost:'true',hostPlatform:'android'}});
 let stopped=0;const stream={getTracks:()=>[{stop(){stopped++;}}]};
 const scanner=e.scanner.create({video:e.video,onDecode(){},onError:error=>assert.fail(error)});
 const opening=scanner.camera();e.context.document.hidden=true;
 assert.equal(scanner.waitingForAndroidPermission(),true);
 assert.equal(e.video.srcObject,null,'no camera is held while permission is pending');
 e.context.document.hidden=false;e.cameraResolve(stream);await opening;
 assert.equal(e.video.srcObject,stream);assert.equal(e.video.hidden,false);assert.equal(stopped,0);
 assert.equal(scanner.waitingForAndroidPermission(),false);assert.equal(e.timers.size,0);
 e.context.document.hidden=true;scanner.stop();
 assert.equal(stopped,1);assert.equal(e.video.srcObject,null);assert.equal(e.video.hidden,true);
});

test('Android Host permission rejection after hidden still reaches the original permission error owner',async()=>{
 const e=environment({dataset:{nativeHost:'true',hostPlatform:'android'}}),errors=[];
 const scanner=e.scanner.create({video:e.video,onDecode(){},onError:error=>assert.fail(error)});
 const opening=scanner.camera().catch(error=>errors.push(error.code));e.context.document.hidden=true;
 assert.equal(scanner.waitingForAndroidPermission(),true);
 e.cameraReject(new DOMException('Denied','NotAllowedError'));await opening;e.context.document.hidden=false;
 assert.deepEqual(errors,['camera_permission']);assert.equal(scanner.waitingForAndroidPermission(),false);
 assert.equal(e.video.srcObject,null);assert.equal(e.timers.size,0);
});

// Android Host's own permission bridge (BilikaraAndroidPlatform.requestCameraPermission).
// remote: the App's bundled public Remote page (BilikaraRemoteCamera, no Host marker).
// live: false models a WebView without getUserMedia (the system photo capture path).
function permissionHost({remote=false,live=true}={}){
 const e=environment({dataset:remote?{}:{nativeHost:'true',hostPlatform:'android'}});let requests=0,cameraCalls=0,answer;
 const listeners=new Set();
 e.context.document.addEventListener=(type,fn)=>{if(type==='visibilitychange')listeners.add(fn);};
 e.context.document.removeEventListener=(type,fn)=>{if(type==='visibilitychange')listeners.delete(fn);};
 const getUserMedia=e.context.navigator.mediaDevices.getUserMedia;
 e.context.navigator.mediaDevices=live?{getUserMedia:value=>{cameraCalls++;return getUserMedia(value);}}:undefined;
 const platform={settingsOpened:0,requestCameraPermission:()=>{requests++;return new Promise((resolve,reject)=>{answer={resolve,reject};});},
   openAppSettings:async()=>{platform.settingsOpened++;}};
 e.context[remote?'BilikaraRemoteCamera':'BilikaraAndroidPlatform']=platform;
 return{...e,platform,listeners,answer:()=>answer,counts:()=>({requests,cameraCalls}),
   show(){e.context.document.hidden=false;for(const fn of [...listeners])fn();}};
}

test('Android Host reports each refused camera state without opening the WebView camera',async()=>{
 for(const state of ['denied','blocked','unavailable']){
   const e=permissionHost(),scanner=e.scanner.create({video:e.video,onDecode(){},onError:assert.fail});
   const opening=scanner.camera();
   assert.equal(scanner.waitingForAndroidPermission(),true,'the system request keeps its pending state');
   e.answer().resolve({state});
   await assert.rejects(opening,error=>error.code===`camera_${state}`);
   assert.deepEqual(e.counts(),{requests:1,cameraCalls:0});
   assert.equal(scanner.waitingForAndroidPermission(),false);assert.equal(e.video.srcObject,null);assert.equal(e.timers.size,0);
 }
});

test('Android Host opens the camera after a granted permission and only once the page is visible again',async()=>{
 const e=permissionHost(),stream={getTracks:()=>[{stop(){}}]};
 const scanner=e.scanner.create({video:e.video,onDecode(){},onError:assert.fail});
 const opening=scanner.camera();e.context.document.hidden=true;
 e.answer().resolve({state:'granted'});await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(e.counts(),{requests:1,cameraCalls:0},'a hidden page waits instead of losing the result');
 assert.equal(scanner.waitingForAndroidPermission(),true);assert.equal(e.listeners.size,1);
 e.show();await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(e.counts(),{requests:1,cameraCalls:1});assert.equal(e.listeners.size,0);
 e.cameraResolve(stream);await opening;
 assert.equal(e.video.srcObject,stream);assert.equal(e.video.hidden,false);
 scanner.stop();assert.equal(e.timers.size,0);
});

test('closing during the Android permission request settles silently and never opens the camera',async()=>{
 for(const hidden of [false,true]){
   const e=permissionHost(),scanner=e.scanner.create({video:e.video,onDecode(){},onError:assert.fail});
   const opening=scanner.camera();
   if(hidden){e.context.document.hidden=true;e.answer().resolve({state:'granted'});await new Promise(resolve=>setImmediate(resolve));}
   scanner.stop();
   assert.equal(await opening,undefined);
   if(!hidden)e.answer().resolve({state:'granted'});
   await new Promise(resolve=>setImmediate(resolve));
   assert.deepEqual(e.counts(),{requests:1,cameraCalls:0});assert.equal(e.listeners.size,0);assert.equal(e.timers.size,0);
 }
});

test('an unavailable permission bridge leaves the decision to the WebView camera request',async()=>{
 const e=permissionHost(),scanner=e.scanner.create({video:e.video,onDecode(){},onError:assert.fail});
 const opening=scanner.camera();
 e.answer().reject(Object.assign(new Error('Unsupported platform action'),{code:'permission_unavailable'}));
 await new Promise(resolve=>setImmediate(resolve));
 assert.deepEqual(e.counts(),{requests:1,cameraCalls:1});
 e.cameraReject(new DOMException('Denied','NotAllowedError'));
 await assert.rejects(opening,error=>error.code==='camera_permission');
});

const tick=()=>new Promise(resolve=>setImmediate(resolve));

test('the App bundled public Remote asks the same way, keeps a late result while hidden and reports a busy request',async()=>{
 const e=permissionHost({remote:true}),stream={getTracks:()=>[{stop(){}}]};
 assert.equal(e.context.BilikaraAndroidPlatform,undefined,'the Remote never gets the Host bridge');
 const scanner=e.scanner.create({video:e.video,onDecode(){},onError:assert.fail});
 const opening=scanner.camera();e.context.document.hidden=true;
 assert.equal(scanner.waitingForAndroidPermission(),true,'the permission dialog hiding the Remote keeps this scan');
 e.answer().resolve({state:'granted'});await tick();
 assert.deepEqual(e.counts(),{requests:1,cameraCalls:0});
 e.show();await tick();
 assert.deepEqual(e.counts(),{requests:1,cameraCalls:1},'the late grant opens the camera once visible');
 e.cameraResolve(stream);await opening;
 assert.equal(e.video.srcObject,stream);scanner.stop();assert.equal(e.timers.size,0);
 for(const state of ['denied','blocked']){
   const refused=permissionHost({remote:true}),second=refused.scanner.create({video:refused.video,onDecode(){},onError:assert.fail});
   const asking=second.camera();refused.context.document.hidden=true;refused.answer().resolve({state});refused.context.document.hidden=false;
   await assert.rejects(asking,error=>error.code===`camera_${state}`,'a late refusal still reaches its owner');
   assert.deepEqual(refused.counts(),{requests:1,cameraCalls:0});
 }
 // A request still open from an earlier scan is reported, never doubled through the WebView.
 const busy=permissionHost({remote:true}),again=busy.scanner.create({video:busy.video,onDecode(){},onError:assert.fail});
 const pending=again.camera();
 busy.answer().reject(Object.assign(new Error('busy'),{code:'permission_request_busy'}));
 await assert.rejects(pending,error=>error.code==='camera_busy');
 assert.deepEqual(busy.counts(),{requests:1,cameraCalls:0});assert.equal(busy.timers.size,0);
});

test('without a live camera the photo capture asks first: refusals are reported, a granted tap opens the picker, a lapsed tap asks again',async()=>{
 const make=({activation,provider=true}={})=>{
   const e=provider?permissionHost({live:false}):environment({dataset:{nativeHost:'true',hostPlatform:'android'}});
   if(!provider)e.context.navigator.mediaDevices=undefined;
   if(activation!==undefined)e.context.navigator.userActivation={isActive:activation};
   const elements=new Map();
   const node=()=>({value:'',files:[],disabled:false,hidden:true,textContent:'',clicks:0,listeners:{},attributes:{},
     setAttribute(key,value){this.attributes[key]=value;},removeAttribute(key){delete this.attributes[key];},
     addEventListener(key,fn){this.listeners[key]=fn;},click(){this.clicks++;}});
   for(const key of ['.ktv-scan-gallery','.ktv-scan-capture','.ktv-scan-settings','.ktv-scan-zoom','.ktv-scan-expand','#shot-image-input','#shot-capture-input'])elements.set(key,node());
   elements.set('video',e.video);e.context.document.addEventListener??=()=>{};
   const root={classList:{add(){}},addEventListener(){},set innerHTML(value){},querySelector:key=>elements.get(key)};
   const surface=e.scanner.surface({root,prefix:'shot',translate:key=>key,onDecode(){},onError(){},onCamera(){},onFile(){}});
   assert.equal(surface.live(),false);
   return{e,surface,input:elements.get('#shot-capture-input'),settings:elements.get('.ktv-scan-settings')};
 };
 for(const state of ['denied','blocked','unavailable']){
   const s=make({activation:true}),opening=s.surface.open();s.e.answer().resolve({state});
   await assert.rejects(opening,error=>error.code===`camera_${state}`);
   assert.equal(s.input.clicks,0,`${state}: no picker after a refusal`);
   assert.equal(s.settings.hidden,state!=='blocked',`${state}: settings entry only when blocked`);
 }
 const granted=make({activation:true}),opening=granted.surface.open();granted.e.answer().resolve({state:'granted'});
 await opening;assert.equal(granted.input.clicks,1,'an already granted, still active tap opens the picker');
 const lapsed=make({activation:false}),later=lapsed.surface.open();lapsed.e.answer().resolve({state:'granted'});
 await assert.rejects(later,error=>error.code==='camera_granted');assert.equal(lapsed.input.clicks,0);
 // Without an App permission owner (browsers, iOS) the picker opens directly, as before.
 const plain=make({provider:false});await plain.surface.open();assert.equal(plain.input.clicks,1);
});

test('a blocked camera offers the App settings page with a busy guard; other outcomes do not',async()=>{
 const make=()=>{
   const e=permissionHost(),elements=new Map();
   const node=()=>({value:'',files:[],disabled:false,hidden:true,textContent:'',listeners:{},attributes:{},
     setAttribute(key,value){this.attributes[key]=value;},removeAttribute(key){delete this.attributes[key];},
     addEventListener(key,fn){this.listeners[key]=fn;},click(){if(!this.disabled)return this.listeners.click?.();}});
   for(const key of ['.ktv-scan-gallery','.ktv-scan-capture','.ktv-scan-settings','.ktv-scan-zoom','.ktv-scan-expand','#perm-image-input','#perm-capture-input'])elements.set(key,node());
   elements.set('video',e.video);let markup='';
   const root={classList:{add(){}},addEventListener(){},set innerHTML(value){markup=value;},querySelector:key=>elements.get(key)};
   const errors=[];
   const surface=e.scanner.surface({root,prefix:'perm',translate:key=>`t:${key}`,onDecode(){},onError:error=>errors.push(error.code),onCamera(){},onFile(){}});
   return{e,surface,settings:elements.get('.ktv-scan-settings'),markup:()=>markup,errors};
 };
 const blocked=make();
 assert.match(blocked.markup(),/<button type="button" id="perm-camera-settings" class="ktv-scan-settings" hidden><\/button>/);
 assert.equal(blocked.settings.textContent,'t:ktv.cameraSettings');
 let opening=blocked.surface.open();blocked.e.answer().resolve({state:'blocked'});
 await assert.rejects(opening,error=>error.code==='camera_blocked');
 assert.equal(blocked.settings.hidden,false,'a blocked camera shows the settings entry');
 let release;blocked.e.platform.openAppSettings=()=>{blocked.e.platform.settingsOpened++;return new Promise(resolve=>{release=resolve;});};
 const clicked=blocked.settings.click();
 assert.equal(blocked.settings.disabled,true);assert.equal(blocked.settings.attributes['aria-busy'],'true');
 blocked.settings.click();assert.equal(blocked.e.platform.settingsOpened,1,'duplicate activation is rejected while pending');
 release();await clicked;
 assert.equal(blocked.settings.disabled,false);assert.equal(blocked.settings.attributes['aria-busy'],undefined);
 blocked.e.platform.openAppSettings=async()=>{throw new Error('no settings');};
 await blocked.settings.click();assert.deepEqual(blocked.errors,['camera_settings']);
 blocked.surface.stop();assert.equal(blocked.settings.hidden,true,'closing the scanner hides the entry');
 opening=blocked.surface.open();assert.equal(blocked.settings.hidden,true,'a new attempt hides the earlier entry');
 blocked.e.answer().resolve({state:'denied'});await assert.rejects(opening,error=>error.code==='camera_denied');
 assert.equal(blocked.settings.hidden,true,'a refusal that can still be asked again keeps the system request path');
 const unsupported=make();delete unsupported.e.platform.openAppSettings;
 opening=unsupported.surface.open();unsupported.e.answer().resolve({state:'blocked'});
 await assert.rejects(opening,error=>error.code==='camera_blocked');
 assert.equal(unsupported.settings.hidden,true,'no entry without a settings bridge');
 const {languages}=JSON.parse(readFileSync(new URL('../static/i18n.json',import.meta.url),'utf8'));
 for(const lang of ['zh','en','ja'])for(const key of ['ktv.error.camera_denied','ktv.error.camera_blocked','ktv.error.camera_unavailable','ktv.error.camera_settings','ktv.cameraSettings']){
   assert.equal(typeof languages[lang][key],'string',`${lang} ${key}`);assert.ok(languages[lang][key].length>0);
 }
 const host=readFileSync(new URL('../static/cast-ui.js',import.meta.url),'utf8');
 for(const code of ['camera_denied','camera_blocked','camera_unavailable','camera_settings'])assert.match(host,new RegExp(`const errorKey=code=>\\[[^\\]]*"${code}"`));
});

test('missing camera with a numeric DOMException code keeps the image recovery hint',async()=>{
 const e=environment(),scanner=e.scanner.create({video:e.video,onDecode(){},onError:assert.fail});
 const opening=scanner.camera();
 e.cameraReject(new DOMException('No device','NotFoundError'));
 await assert.rejects(opening,error=>error.code==='camera_permission');
 assert.equal(e.video.srcObject,null);assert.equal(e.timers.size,0);
});

test('permission result while still backgrounded releases tracks without starting preview or auto-reopening',async()=>{
 const e=environment({dataset:{nativeHost:'true',hostPlatform:'android'}});let stopped=0,played=0;
 e.video.play=async()=>{played++;};
 const scanner=e.scanner.create({video:e.video,onDecode(){},onError:error=>assert.fail(error)});
 const opening=scanner.camera();e.context.document.hidden=true;
 assert.equal(scanner.waitingForAndroidPermission(),true);
 e.cameraResolve({getTracks:()=>[{stop(){stopped++;}}]});await opening;
 assert.equal(stopped,1);assert.equal(played,0);assert.equal(e.video.srcObject,null);assert.equal(e.video.hidden,true);
 e.context.document.hidden=false;assert.equal(e.video.srcObject,null);assert.equal(e.timers.size,0);
});

test('permission visibility exemption is restricted to an App camera owner; page retirement still cancels it',async()=>{
 for(const dataset of [{},{nativeHost:'true',hostPlatform:'ios'},{nativeHost:'true',hostPlatform:'desktop'}]){
   const e=environment({dataset}),scanner=e.scanner.create({video:e.video,onDecode(){},onError(){}});
   const opening=scanner.camera();assert.equal(scanner.waitingForAndroidPermission(),false);scanner.stop();await opening;
   let stopped=0;e.cameraResolve({getTracks:()=>[{stop(){stopped++;}}]});await new Promise(resolve=>setImmediate(resolve));assert.equal(stopped,1);
 }
 const host=readFileSync(new URL('../static/cast-ui.js',import.meta.url),'utf8');
 const remote=readFileSync(new URL('../static/ktv-remote.js',import.meta.url),'utf8');
 // A background exit pauses the camera (suspend keeps the return to the same view).
 assert.match(host,/if\(document.hidden&&!scanner.waitingForAndroidPermission\(\)\)\{localLife\+\+;scanner.suspend\(\);/);
 assert.match(host,/window.addEventListener\("pagehide",\(\)=>\{localLife\+\+;scanner.stop\(\)/);
 // Remote keeps only its own pending request (the exemption needs the App's bundled
 // page provider), and a scan that is no longer accepted releases it.
 assert.match(remote,/if\(document.hidden\)\{if\(!scanner.waitingForAndroidPermission\(\)\)scanner.suspend\(\);\}/);
 assert.match(remote,/if\(byId\("ktv-scanner"\).hidden&&\(scanner.waitingForAndroidPermission\(\)\|\|!scanner.video.hidden\)\)scanner.stop\(\);/);
});
test('the real bundled fallback reads QR pixels, rejects blank/multiple codes and tolerates unavailable native detection',async()=>{
 const e=environment(),text='https://wx.chunk.cn/projection/login?place_code=synthetic';
 assert.equal(await e.scanner.decode(canvas(pixels(text))),text);
 assert.equal(await e.scanner.decode(canvas(pixels(text)),{detect:async()=>{throw Error('unsupported native QR');}}),text);
 const image=pixels('one'),other=pixels('https://example.invalid/second-room',3),w=image.width+other.width+30,h=Math.max(image.height,other.height),data=new Uint8ClampedArray(w*h*4).fill(255);
 for(const [item,offset]of[[image,0],[other,image.width+30]])for(let y=0;y<item.height;y++)data.set(item.data.subarray(y*item.width*4,(y+1)*item.width*4),(y*w+offset)*4);
 assert.ok(jsQR(new Uint8ClampedArray(data),w,h),'the multi-code fixture must contain a readable first code');
 await assert.rejects(e.scanner.decode(canvas({width:w,height:h,data})),error=>error.code==='qr_multiple');
 assert.equal(await e.scanner.decode(canvas({width:64,height:64,data:new Uint8ClampedArray(64*64*4).fill(255)})),null);
});

test('Android Host and embedded Remote read real QR pixels without binding an unsafe native detector',async()=>{
 const text='http://192.168.1.8/description.xml';
 for(const options of [{dataset:{nativeHost:'true',hostPlatform:'android'}},{userAgent:'Mozilla/5.0 (Linux; Android 16; wv) AppleWebKit/537.36 Chrome/133.0.0.0 Mobile Safari/537.36'}]){
  let constructed=0,decoded='';
  const e=environment({...options,image:pixels(text),BarcodeDetector:class{constructor(){constructed++;throw Error('unsafe JNI provider');}}});
  const scanner=e.scanner.create({video:e.video,onDecode:raw=>{decoded=raw;},onError:error=>assert.fail(error)});
  assert.equal(constructed,0,'Opening a resident scanner surface never probes native code');
  await scanner.file({size:100,type:'image/png'});
  assert.equal(decoded,text);assert.equal(constructed,0,'Embedded Android uses the bundled decoder even when the native property exists');
  assert.equal(e.urls.size,0);assert.equal(e.timers.size,0);
 }
});

test('other browsers construct the optional detector only on decoding and reuse it across acquisitions',async()=>{
 let constructed=0,detected=0;const decoded=[];
 const e=environment({image:pixels('fallback'),BarcodeDetector:class{constructor(){constructed++;}async detect(){detected++;return[{rawValue:'fallback'}];}}});
 const scanner=e.scanner.create({video:e.video,onDecode:raw=>decoded.push(raw),onError:error=>assert.fail(error)});
 assert.equal(constructed,0);
 for(let i=0;i<2;i++)await scanner.file({size:100,type:'image/png'});
 assert.equal(constructed,1);assert.equal(detected,2);assert.deepEqual(decoded,['fallback','fallback'],'a native result is verified against the same pixels');
});
test('Host and Remote share the same narrow official authorization URL output validation',()=>{
  const {scanner}=environment();
  assert.equal(scanner.validOfficial('https://wx.chunk.cn/projection/login?place_code=synthetic'),true);
  for(const raw of ['https://wx.chunk.cn.evil.invalid/projection/login','https://wx.chunk.cn/other',
    'javascript:alert(1)','https://user@wx.chunk.cn/projection/login','https://wx.chunk.cn:8443/projection/login',
    'https://wx.chunk.cn/projection/login#fragment'])assert.equal(scanner.validOfficial(raw),false);
});
test('canceling pending camera permission clears its deadline and stops a stream arriving after retirement',async()=>{
 const e=environment(),scanner=e.scanner.create({video:e.video,onDecode(){assert.fail('no automatic decode');},onError(){assert.fail('no retired errors');}});
 const opening=scanner.camera();assert.equal(e.timers.size,1);scanner.stop();await opening;assert.equal(e.timers.size,0);
 let stopped=0;e.cameraResolve({getTracks:()=>[{stop(){stopped++;}}]});await new Promise(resolve=>setImmediate(resolve));
 assert.equal(stopped,1);assert.equal(e.video.srcObject,null);assert.equal(e.video.hidden,true);
});
test('insecure camera has an explicit photo fallback and canceling image input releases URL/read ownership',async()=>{
 const e=environment(),scanner=e.scanner.create({video:e.video,onDecode(){assert.fail('no retired decode');},onError(){}});
 e.context.isSecureContext=false;await assert.rejects(scanner.camera(),error=>error.code==='camera_secure');assert.equal(e.timers.size,0);
 const loading=scanner.file({size:100,type:'image/png'});assert.equal(e.urls.size,1);scanner.stop();await assert.rejects(loading,error=>error.name==='AbortError');assert.equal(e.urls.size,0);
});

test('Android camera denial retains the permission hint and the same surface can import a QR image',async()=>{
 const text='http://192.168.1.8/description.xml',e=environment({dataset:{nativeHost:'true',hostPlatform:'android'},image:pixels(text)});
 const elements=new Map(),decoded=[];let loading,markup='',constraints;
 const node=()=>({value:'',files:[],disabled:false,clicks:0,listeners:{},attributes:{},
   setAttribute(key,value){this.attributes[key]=value;},addEventListener(key,fn){this.listeners[key]=fn;},
   click(){this.clicks++;if(!this.disabled)this.listeners.click?.();}});
 for(const key of ['.ktv-scan-gallery','.ktv-scan-capture','.ktv-scan-settings','.ktv-scan-zoom','.ktv-scan-expand','#denied-image-input','#denied-capture-input'])elements.set(key,node());
 elements.set('video',e.video);
 const root={classList:{add(){}},addEventListener(){},set innerHTML(value){markup=value;},querySelector:key=>elements.get(key)};
 e.context.document.addEventListener=()=>{};
 e.context.navigator.mediaDevices.getUserMedia=async value=>{constraints=value;throw new DOMException('Permission denied','NotAllowedError');};
 const surface=e.scanner.surface({root,prefix:'denied',translate:key=>key,onDecode:raw=>decoded.push(raw),
   onError:error=>assert.fail(error),onCamera(){},onFile:file=>{loading=surface.file(file);}});
 await assert.rejects(surface.open(),error=>error.code==='camera_permission');
 assert.equal(constraints.audio,false);assert.equal(constraints.video.facingMode.ideal,'environment');
 assert.equal(e.timers.size,0);assert.equal(e.video.srcObject,null);assert.equal(e.video.hidden,true);
 const {languages}=JSON.parse(readFileSync(new URL('../static/i18n.json',import.meta.url),'utf8'));
 for(const [lang,hint]of [['zh','无法打开相机，请检查权限或改用图片。'],['en','Camera could not open; check permission or import an image.'],['ja','カメラを開けません。権限を確認するか画像を選択してください。']]){
   assert.equal(languages[lang]['ktv.error.camera_permission'],hint,'existing permission guidance still offers image import');
 }
 assert.match(markup,/type="file" accept="image\/\*" capture="environment"/,'system capture/photo picker remains available');
 assert.equal(surface.gallery.disabled,false);surface.gallery.click();
 assert.equal(surface.imageInput.clicks,1,'denial does not disable the gallery picker');
 surface.imageInput.files=[{size:100,type:'image/png'}];surface.imageInput.listeners.change();await loading;
 assert.deepEqual(decoded,[text]);assert.equal(e.urls.size,0);assert.equal(e.timers.size,0);
});

test('Android system picker retains image/* and imports a valid GIF QR through the existing decoder',async()=>{
 const text='http://192.168.1.8/description.xml',e=environment({dataset:{nativeHost:'true',hostPlatform:'android'},image:pixels(text)});
 const code=qr(0,'M');code.addData(text);code.make();
 const bytes=Buffer.from(code.createDataURL().split(',')[1],'base64');assert.equal(bytes.subarray(0,6).toString(),'GIF87a');
 const file=new File([bytes],'qr.gif',{type:'image/gif'});assert.ok(file.size>0);
 // Node supplies Image/canvas pixels; actual GIF container decoding and the
 // Android picker were verified by the emulator. This guards the UI/file path.
 const elements=new Map(),decoded=[];let markup='',loading;
 const node=()=>({value:'',files:[],listeners:{},clicks:0,setAttribute(){},addEventListener(key,fn){this.listeners[key]=fn;},click(){this.clicks++;this.listeners.click?.();}});
 for(const key of ['.ktv-scan-gallery','.ktv-scan-capture','.ktv-scan-settings','.ktv-scan-zoom','.ktv-scan-expand','#gif-image-input','#gif-capture-input'])elements.set(key,node());
 elements.set('video',e.video);e.context.document.addEventListener=()=>{};
 const root={classList:{add(){}},addEventListener(){},set innerHTML(value){markup=value;},querySelector:key=>elements.get(key)};
 const surface=e.scanner.surface({root,prefix:'gif',translate:key=>key,onCamera(){},onDecode:raw=>decoded.push(raw),onError:error=>assert.fail(error),
   onFile:selected=>{assert.equal(selected,file);loading=surface.file(selected);}});
 assert.equal((markup.match(/accept="image\/\*"/g)||[]).length,2,'gallery and capture keep all browser-supported image formats');
 surface.gallery.click();assert.equal(surface.imageInput.clicks,1);
 e.context.document.hidden=true;surface.stop();e.context.document.hidden=false;
 surface.imageInput.files=[file];surface.imageInput.listeners.change();await loading;
 assert.deepEqual(decoded,[text]);assert.equal(e.urls.size,0);assert.equal(e.timers.size,0);
});

test('the full visible frame is decoded, including a QR at each edge without a reticle crop',async()=>{
  const e=environment(),text='http://192.168.1.8/description.xml',image=pixels(text,3),width=640,height=480;
  for(const [left,top] of [[0,0],[width-image.width,0],[0,height-image.height],[width-image.width,height-image.height]]){
    const data=new Uint8ClampedArray(width*height*4).fill(255);
    for(let y=0;y<image.height;y++)data.set(image.data.subarray(y*image.width*4,(y+1)*image.width*4),((y+top)*width+left)*4);
    assert.equal(await e.scanner.decode(canvas({width,height,data})),text);
  }
});


test('V7 cover preview decodes exactly the visible centered region in both orientations', () => {
  const {scanner} = environment();
  const plain = value => JSON.parse(JSON.stringify(value));
  assert.deepEqual(plain(scanner.coverRegion(640, 480, 300, 300)), {x:80,y:0,width:480,height:480});
  assert.deepEqual(plain(scanner.coverRegion(480, 640, 300, 300)), {x:0,y:80,width:480,height:480});
  assert.deepEqual(plain(scanner.coverRegion(640, 480, 320, 240)), {x:0,y:0,width:640,height:480});
  assert.throws(() => scanner.coverRegion(0,480,300,300), error => error.code === 'qr_read');
});

test('Host routing isolates Pure K, web destinations, text and unsafe schemes', () => {
 const {classify}=environment().scanner;
 for(const value of ['https://wx.chunk.cn/projection/login?place_code=fixture', 'https://wx.chunk.cn./projection/login', 'https://wx.chunk.cn../projection/login', 'https://conn.dolphinstar.cn/Remote']) {
   assert.equal(classify(value).kind,'purek');
 }
 const link=classify('https://example.org/app?pair=fixture');
 assert.equal(link.kind,'web');assert.equal(link.preview,'https://example.org');
 assert.equal(classify('https://wx.chunk.cn.example.org/').kind,'web');
 // The system openers refuse these characters unencoded; an IPv6 host keeps its brackets.
 assert.equal(classify('https://example.org/a[1]?b={x}|y^z#c[2]|d').value,'https://example.org/a%5B1%5D?b=%7Bx%7D%7Cy%5Ez#c%5B2%5D%7Cd');
 assert.equal(classify('http://[2001:db8::1]:8080/a|b').value,'http://[2001:db8::1]:8080/a%7Cb');
 assert.equal(classify('unknowncast://pair/fixture').kind,'unsupported');
 assert.equal(classify('984623').kind,'text');
 for(const value of ['intent://host/#Intent;scheme=https;end','file:///tmp/a','content://provider/x','data:text/plain,x','javascript:alert(1)',
   'https://user:secret@example.org','https://@example.org','https:///example.org','https://example.org:0','https://example.org/%0A',
   'https://example.org/%5c','https://exam\tple.org/','https://example.org/'+ 'x'.repeat(4096),'https://example.org/'+ 'x'.repeat(12001)]) assert.equal(classify(value).kind,'invalid',value.slice(0,100));
});

test('GBK QR bytes reach real Host classification and prepare with the home authorization link retained',async()=>{
 const bytes=Buffer.concat([Buffer.from(homePrefix),Buffer.from([0xb2,0xe2,0xca,0xd4]),Buffer.from('-home')]);
 const image=bytePixels(bytes),result=jsQR(image.data,image.width,image.height);
 assert.equal(result.data,'','the bundled decoder must reproduce the GBK empty-text result');
 const e=environment(),raw=await e.scanner.decode(canvas(image));
 assert.equal(raw,homePrefix+'测试-home');assert.equal(e.scanner.classify(raw).kind,'purek');
 const calls=[],hostSource=readFileSync(new URL('../static/cast-ui.js',import.meta.url),'utf8');
 const host={window:{BilikaraKtvScanner:e.scanner},opened:true,mobile:true,snapshot:{connected:false},localLife:1,localPrepare:false,
  officialOwner:'',officialUrl:'',forgetConfirmation(){},active:()=>false,paint(){},apply(){},applyAssistance(){},byId:()=>({}),
  async request(route,body){calls.push({route,body});return{authorization_url:raw,room_kind:'home'};},
  async readState(){return{cast_connection:{room_kind:'home'},ktv_assistance:{}};}};
 vm.runInNewContext(hostSource.slice(hostSource.indexOf('  async function handleQr('),hostSource.indexOf('  function stale(')),host);
 await host.handleQr(raw);
 assert.equal(calls.length,1);assert.equal(calls[0].route,'/api/purek/prepare');assert.equal(calls[0].body.url,raw);
 assert.equal(host.officialUrl,raw,'Home prepare must retain the official link instead of stalling after scan');
});

test('Host routes schemeless and percent-encoded GBK home codes to Rust and classifies external origins privately',async()=>{
 const {scanner}=environment();
 const encoded=homePrefix.replace('http://','')+'%B2%E2%CA%D4';
 assert.equal(scanner.classify(encoded).kind,'purek');
 const input=readFileSync(new URL('../static/cast-ui.js',import.meta.url),'utf8');
 const requests=[],results=[];
 const host={window:{BilikaraKtvScanner:scanner},opened:true,mobile:true,localLife:1,
  request:async(path,body)=>{requests.push([path,body.origin]);return{code:'purek_qr_lebo'};},
  setQrResult:result=>results.push(result)};
 vm.runInNewContext(input.slice(input.indexOf('  async function handleQr('),input.indexOf('  function stopScan(')),host);
 // LeBo's H5 casting page is an ordinary web handoff, as before 8cc1099.
 const lebo='https://h5.hpplay.com.cn/webapps/h5/mapp/#/qrCode?L=1&from=lebo&wr=1&scene=fixtureScene0';
 assert.equal(scanner.classify(lebo).kind,'web');
 assert.equal(scanner.classify(lebo).vendor,'lebo');
 assert.equal(scanner.webHandoff(lebo).value,lebo);
 // Boundary: only LeBo's casting H5 route; other hpplay pages stay ordinary links.
 for(const same of ['http://h5.hpplay.com.cn/webapps/h5/mapp/#/qrCode?scene=fixture','https://H5.hpplay.com.cn./webapps/h5/mapp#/qrCode'])
  assert.equal(scanner.webHandoff(same)?.vendor,'lebo',same);
 for(const other of ['https://example.org/pair','https://wx.chunk.cn.example.com/projection/login','lelink://pair',homePrefix+'x','http://192.168.1.20:8200/description.xml',
  'https://www.hpplay.com.cn/help','https://hpplay.cn/','http://h5.hpplay.com.cn:8080/webapps/h5/mapp/#/qrCode?scene=fixture',
  'https://h5.hpplay.com.cn/webapps/h5/other/#/qrCode','https://h5.hpplay.com.cn/webapps/h5/mapp/#/home','https://h5.hpplay.com.cn/webapps/h5/mapp/?qrCode=1',
  'https://h5.hpplay.com.cn.evil.com/webapps/h5/mapp/#/qrCode','https://user@h5.hpplay.com.cn/webapps/h5/mapp/#/qrCode']){
  assert.equal(scanner.webHandoff(other),null,other);
  assert.equal(scanner.classify(other).vendor,undefined,other);
 }
 await host.handleQr(lebo);
 assert.deepEqual(requests,[]);
 assert.equal(results.length,1);assert.equal(results[0].kind,'web');assert.equal(results[0].value,lebo);
 results.length=0;
 await assert.rejects(host.handleQr('lelink://pair?token=private'),e=>e.code==='purek_qr_lebo');
 assert.deepEqual(requests,[['/api/cast/classify-qr','lelink:']]);
 assert.deepEqual(results,[null]);
});

test('byte fallback preserves UTF-8 and KTV text and gives an explicit legacy encoding limitation',async()=>{
 const text=homePrefix+'合成房间',e=environment(),image=bytePixels(Buffer.from(text));
 e.context.jsQR=(...args)=>{const result=jsQR(...args);if(result)result.data='';return result;};
 assert.equal(await e.scanner.decode(canvas(image)),text);
 const legacy=environment({TextDecoder:null});
 const plain='https://wx.chunk.cn/projection/login?place_code=synthetic';
 assert.equal(await legacy.scanner.decode(canvas(pixels(plain))),plain);
 legacy.context.jsQR=e.context.jsQR;
 assert.equal(await legacy.scanner.decode(canvas(image)),text,'missing TextDecoder still supports strict UTF-8');
 const gbk=bytePixels(Buffer.concat([Buffer.from(homePrefix),Buffer.from([0xb2,0xe2,0xca,0xd4])]));
 await assert.rejects(legacy.scanner.decode(canvas(gbk)),error=>error.code==='qr_encoding');
});

test('shared authorization link validation admits only the two official URL paths',()=>{
 const {scanner}=environment();
 assert.equal(scanner.validOfficial(homePrefix+'Synthetic'),true);
 for(const raw of [homePrefix.replace('conn.dolphinstar.cn','conn.dolphinstar.cn.evil.test'),homePrefix.replace('/Remote','/other'),
  homePrefix.replace('conn.dolphinstar.cn','user@conn.dolphinstar.cn'),homePrefix.replace('conn.dolphinstar.cn','conn.dolphinstar.cn:8443'),homePrefix+'Synthetic#fragment'])assert.equal(scanner.validOfficial(raw),false);
});

test('Host home guidance renders in all locales and returns to the KTV wording without replacing nodes',()=>{
 const input=readFileSync(new URL('../static/cast-ui.js',import.meta.url),'utf8');
 const strings=readFileSync(new URL('../static/i18n.json',import.meta.url),'utf8'),{languages}=JSON.parse(strings);
 for(const key of ['purek.homeReady','purek.homeHelp','purek.homeAuthorizationFailed','purek.continuePairing','ktv.error.qr_encoding']){
  assert.equal(strings.split(JSON.stringify(key)+':').length-1,3,`${key}: exactly one entry per locale`);
 }
 const nodes=new Map(),node=id=>{if(!nodes.has(id))nodes.set(id,{textContent:'',dataset:{},children:[],classList:{toggle(){}},setAttribute(){},hasAttribute(){return false;},querySelector:()=>({append(){},prepend(){}}),parentElement:{}});return nodes.get(id);};
 const {scanner}=environment();
 const context={window:{BilikaraKtvScanner:scanner,BilikaraExportGuard:require('../static/export-guard.js')},snapshot:{room_kind:'home',room_name:'Synthetic',connected:false},assistance:{devices:[],session:null},
  officialOwner:'',officialUrl:homePrefix+'fixture',pending:false,mobile:true,opened:true,localPrepare:false,actionError:'',storedShown:false,
  state:{data:{}},byId:node,document:{activeElement:null},fillHelp:(target,value)=>{target.textContent=value;},paintPipelineCheck(){},paintReceivers(){},placeError(){},candidateKey:()=>'',active:()=>false,
  scanner:{setDisabled(){}},modal:{classList:{toggle(){}},querySelectorAll:()=>[]},selfTest:null,view:'scan',actions:new Set()};
 const part=(source,first,next)=>{
  const start=sourceIndex(source,first);
  return source.slice(start,sourceIndex(source,next,start));
 };
 vm.runInNewContext(part(input,'  const cast=','  let selfTest='),context);
 vm.runInNewContext(part(input,'  function paint(){','  const errorKey='),context);
 vm.runInNewContext(part(input,'  const errorKey=','  let actionError=')+';globalThis.errorTextForTest=errorText;',context);
 const remoteInput=readFileSync(new URL('../static/ktv-remote.js',import.meta.url),'utf8'),remote={window:context.window,room:{room_kind:'home'}};
 vm.runInNewContext(part(remoteInput,'  function message(','  function showError('),remote);
 const help=node('cast-dialog-acquisition-help');
 for(const [language,labels]of Object.entries(languages)){
  context.t=key=>labels[key]||key;context.snapshot.room_kind='home';context.paint();
  remote.t=context.t;
  assert.equal(help.textContent,labels['purek.homeHelp'],language);
  assert.equal(node('ktv-host-room-status').textContent,labels['purek.homeReady']);
  assert.equal(node('ktv-host-authorization').hidden,true);
  assert.equal(node('cast-submit').textContent,labels['ktv.check']);
  assert.equal(context.errorTextForTest('purek_authorization'),labels['purek.homeAuthorizationFailed']);
  assert.equal(context.errorTextForTest('cast_purek_authorization_rejected'),labels['purek.homeAuthorizationFailed']);
  assert.equal(remote.message('purek_authorization'),labels['purek.homeAuthorizationFailed']);
  assert.equal(remote.message('qr_encoding'),labels['ktv.error.qr_encoding']);
  for(const vendor of ['lebo','youzi','dangbei']){
   const key='cast.receiverError.qr_'+vendor,code='purek_qr_'+vendor;
   assert.ok(labels[key],language);
   assert.equal(context.errorTextForTest(code),labels[key]);
   assert.equal(remote.message(code),labels[key]);
  }
  context.snapshot.room_kind='ktv';context.officialUrl='https://wx.chunk.cn/projection/login?projection_url=fixture';context.paint();
  assert.equal(help.textContent,labels['ktv.hostLocalHelp']);assert.equal(node('cast-dialog-acquisition-help'),help);
  assert.equal(node('ktv-host-authorization').hidden,false);
  assert.equal(node('cast-submit').textContent,labels['ktv.check']);
  context.officialUrl=homePrefix+'fixture';
 }
});
const photoText='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=0123abcd-4567-89ef-0123-456789abcdef&name=synthetic-receiver-0123456789-abcdefghijklmnopq';
test('a moiré screen photo fails the single camera-frame pass but decodes through the imported-image ladder',async()=>{
 const photo=screenPhoto({width:1200,height:1600,codes:[{text:photoText,center:[0.47,0.42],fraction:0.4}],moire:0.14,seed:1});
 assert.ok(photo.version>=9,'the fixture is a dense, high-version code');
 const e=environment();
 assert.equal(await e.scanner.decode(canvas(photo)),null,'fixture must defeat the former single 1024px pass');
 assert.equal(await e.scanner.decode(canvas(photo),null,{thorough:true}),photoText);
 // The real import path: a full-resolution capture above the former 12 MB cap.
 const imported=environment({image:photo}),decoded=[];
 const scanner=imported.scanner.create({video:imported.video,onDecode:raw=>decoded.push(raw),onError:error=>assert.fail(error)});
 await scanner.file({size:20*1024*1024,type:'image/jpeg'});
 assert.deepEqual(decoded,[photoText]);assert.equal(imported.urls.size,0);
 await assert.rejects(scanner.file({size:26*1024*1024,type:'image/jpeg'}),error=>error.code==='qr_too_large');
});
// View building (resampling, smoothing, focus cropping) dominated the serial
// ladder on slow CI runners (CI-10c timed out). The faster code must produce
// exactly what the straightforward per-pixel arithmetic produces.
test('view building matches the reference per-pixel arithmetic exactly',()=>{
 const context={document:{documentElement:{dataset:{}}},navigator:{userAgent:''},setTimeout,clearTimeout,performance,TextDecoder};context.window=context;
 vm.runInNewContext(source.replace('window.BilikaraKtvScanner=Object.freeze({','window.__views={resample,smooth,focusRegion,view};window.BilikaraKtvScanner=Object.freeze({'),context);
 const {resample,smooth,focusRegion,view}=context.__views;
 const referenceResample=(source,region,max)=>{
  const scale=Math.min(1,max/Math.max(region.width,region.height));
  if(scale===1&&!region.x&&!region.y&&region.width===source.width&&region.height===source.height)return source.data;
  const width=Math.max(1,Math.round(region.width*scale)),height=Math.max(1,Math.round(region.height*scale));
  if(scale===1){const data=new Uint8ClampedArray(width*height*4);for(let y=0;y<height;y++){const offset=((region.y+y)*source.width+region.x)*4;data.set(source.data.subarray(offset,offset+width*4),y*width*4);}return data;}
  const sums=new Float32Array(width*height*3),counts=new Uint32Array(width*height),data=new Uint8ClampedArray(width*height*4);
  for(let sy=region.y;sy<region.y+region.height;sy++){const ty=Math.min(height-1,Math.floor((sy-region.y)*height/region.height));
   for(let sx=region.x;sx<region.x+region.width;sx++){const tx=Math.min(width-1,Math.floor((sx-region.x)*width/region.width)),t=ty*width+tx,p=(sy*source.width+sx)*4;
    sums[t*3]+=source.data[p];sums[t*3+1]+=source.data[p+1];sums[t*3+2]+=source.data[p+2];counts[t]++;}}
  for(let t=0;t<counts.length;t++){const n=counts[t]||1;data[t*4]=sums[t*3]/n;data[t*4+1]=sums[t*3+1]/n;data[t*4+2]=sums[t*3+2]/n;data[t*4+3]=255;}
  return data;
 };
 const referenceSmooth=source=>{const {width,height}=source,data=new Uint8ClampedArray(source.data.length);
  for(let y=0;y<height;y++)for(let x=0;x<width;x++)for(let c=0;c<3;c++){let sum=0,count=0;
   for(let dy=-1;dy<=1;dy++)for(let dx=-1;dx<=1;dx++){const yy=y+dy,xx=x+dx;if(yy>=0&&xx>=0&&yy<height&&xx<width){sum+=source.data[(yy*width+xx)*4+c];count++;}}
   data[(y*width+x)*4+c]=sum/count;}
  for(let i=3;i<data.length;i+=4)data[i]=255;return data;};
 const referenceFocus=source=>{const grid=24,cellW=source.width/grid,cellH=source.height/grid,density=new Float64Array(grid*grid);
  const step=Math.max(1,Math.floor(Math.min(source.width,source.height)/400));
  const luma=(x,y)=>{const p=(y*source.width+x)*4;return source.data[p]*0.299+source.data[p+1]*0.587+source.data[p+2]*0.114;};
  for(let y=0;y+step<source.height;y+=step)for(let x=0;x+step<source.width;x+=step){const here=luma(x,y);
   if(Math.abs(here-luma(x+step,y))+Math.abs(here-luma(x,y+step))>48)density[Math.min(grid-1,Math.floor(y/cellH))*grid+Math.min(grid-1,Math.floor(x/cellW))]++;}
  let best=0;for(let i=1;i<density.length;i++)if(density[i]>density[best])best=i;
  if(!density[best])return null;
  const keep=density[best]*0.3,seen=new Uint8Array(grid*grid),stack=[best];seen[best]=1;let left=grid,top=grid,right=0,bottom=0;
  while(stack.length){const cell=stack.pop(),cx=cell%grid,cy=Math.floor(cell/grid);left=Math.min(left,cx);right=Math.max(right,cx);top=Math.min(top,cy);bottom=Math.max(bottom,cy);
   for(const [dx,dy] of [[1,0],[-1,0],[0,1],[0,-1]]){const nx=cx+dx,ny=cy+dy,next=ny*grid+nx;if(nx>=0&&ny>=0&&nx<grid&&ny<grid&&!seen[next]&&density[next]>=keep){seen[next]=1;stack.push(next);}}}
  const x=Math.max(0,Math.floor((left-1)*cellW)),y=Math.max(0,Math.floor((top-1)*cellH));
  const width=Math.min(source.width,Math.ceil((right+2)*cellW))-x,height=Math.min(source.height,Math.ceil((bottom+2)*cellH))-y;
  return width*height<source.width*source.height*0.8?{x,y,width,height}:null;};
 let state=11;const noise=(width,height)=>{const data=new Uint8ClampedArray(width*height*4);for(let i=0;i<data.length;i++){state=(Math.imul(state,1664525)+1013904223)>>>0;data[i]=state>>>24;}return {width,height,data};};
 const images=[noise(997,641),noise(1,9),noise(3,2),screenPhoto({width:1201,height:1603,codes:[{text:photoText,center:[0.4,0.4],fraction:0.4}],moire:0.5,seed:3}),screenPhoto({width:900,height:1800,codes:[{text:photoText,center:[0.5,0.3],fraction:0.3}],moire:0,seed:4})];
 for(const image of images){
  const frame=view(image);
  for(const region of [{x:0,y:0,width:image.width,height:image.height},{x:1,y:0,width:image.width-1,height:image.height},{x:Math.floor(image.width/5),y:Math.floor(image.height/7),width:Math.max(1,Math.round(image.width*0.6)),height:Math.max(1,Math.round(image.height*0.6))}])
   for(const max of [1024,768,333,7])assert.equal(Buffer.compare(Buffer.from(resample(frame,region,max).data),Buffer.from(referenceResample(image,region,max))),0,`resample ${image.width}x${image.height} ${JSON.stringify(region)} ${max}`);
  assert.equal(Buffer.compare(Buffer.from(smooth(frame).data),Buffer.from(referenceSmooth(image))),0,`smooth ${image.width}x${image.height}`);
  assert.equal(JSON.stringify(focusRegion(frame)),JSON.stringify(referenceFocus(image)),`focusRegion ${image.width}x${image.height}`);
 }
});
test('the ladder keeps uniqueness: different codes are ambiguous, the same payload twice is one code',async()=>{
 const e=environment(),other='https://example.invalid/second-room-0123456789-abcdefghijklmnopqrstuvwxyz';
 const two=screenPhoto({width:1200,height:1600,codes:[{text:photoText,center:[0.3,0.25],fraction:0.42},{text:other,center:[0.68,0.72],fraction:0.42}],moire:0,seed:2});
 assert.ok(jsQR(new Uint8ClampedArray(two.data),two.width,two.height),'the two-code fixture must contain a readable code');
 await assert.rejects(e.scanner.decode(canvas(two),null,{thorough:true}),error=>error.code==='qr_multiple');
 const twice=screenPhoto({width:1200,height:1600,codes:[{text:photoText,center:[0.3,0.25],fraction:0.42},{text:photoText,center:[0.68,0.72],fraction:0.42}],moire:0,seed:2});
 assert.equal(await e.scanner.decode(canvas(twice),null,{thorough:true}),photoText);
 const blank={width:900,height:1200,data:new Uint8ClampedArray(900*1200*4).fill(255)};
 assert.equal(await e.scanner.decode(canvas(blank),null,{thorough:true}),null);
});
test('native detector duplicates of one payload are accepted; different payloads stay ambiguous',async()=>{
 const e=environment(),blank=canvas({width:8,height:8,data:new Uint8ClampedArray(256).fill(255)});
 assert.equal(await e.scanner.decode(blank,{detect:async()=>[{rawValue:photoText},{rawValue:photoText}]}),photoText);
 await assert.rejects(e.scanner.decode(blank,{detect:async()=>[{rawValue:photoText},{rawValue:'https://example.invalid/other'}]}),error=>error.code==='qr_multiple');
});
// Review round 1: reviewer layouts (synthetic payloads, white ground, module
// grid origin at x,y with `scale` pixels per module).
function placed(width,height,codes,background=255){
 const data=new Uint8ClampedArray(width*height*4).fill(255);
 if(background!==255)for(let p=0;p<data.length;p+=4)data[p]=data[p+1]=data[p+2]=background;
 for(const {text,x,y,scale,ink=0}of codes){const code=qr(0,'M');code.addData(text);code.make();const n=code.getModuleCount();
  for(let my=0;my<n;my++)for(let mx=0;mx<n;mx++)if(code.isDark(my,mx))for(let dy=0;dy<scale;dy++)for(let dx=0;dx<scale;dx++){const p=((y+my*scale+dy)*width+x+mx*scale+dx)*4;data[p]=data[p+1]=data[p+2]=ink;}}
 return {width,height,data};
}
const codeA='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=aaaaaaaa';
const codeB='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.9:49152&token=bbbbbbbb';
// Sources above FINE_EDGE: regions re-read from the full-resolution source.
test('hotspots pick small isolated codes, not large readable ones or sensor noise, and are capped',()=>{
 const e=environment(),find=image=>e.scanner.hotspots(image);
 // A large code (8 px/module) and a small one (1 px/module) far apart.
 const both=placed(1024,1024,[{text:codeA,x:40,y:40,scale:8},{text:codeB,x:800,y:820,scale:1}]);
 const spots=find(both);
 assert.equal(spots.length,1,JSON.stringify(spots));
 const [spot]=spots;
 assert.ok(spot.x<=800&&spot.y<=820&&spot.x+spot.width>=833&&spot.y+spot.height>=853,'the region covers the small code');
 assert.ok(spot.width<=6*32&&spot.height<=6*32);
 assert.equal(find(placed(1024,1024,[{text:codeA,x:40,y:40,scale:8}])).length,0,'a large code is read in the fine view itself');
 // Bright sensor noise (spread 40) has no strong luma steps.
 const noise=placed(1024,1024,[]);let state=1;
 for(let p=0;p<noise.data.length;p+=4){state=(Math.imul(state,1664525)+1013904223)>>>0;noise.data[p]=noise.data[p+1]=noise.data[p+2]=196+Math.floor((state>>>24)*40/256);}
 assert.equal(find(noise).length,0,'sensor noise is not a candidate');
 // Low contrast (gray 188 on 230; steps of 42, below the former fixed 64) is
 // still a candidate on a clean picture: the threshold follows the noise.
 const faint=find(placed(1024,1024,[{text:codeA,x:40,y:40,scale:8},{text:codeB,x:800,y:820,scale:1,ink:188}],230));
 assert.equal(faint.length,1,JSON.stringify(faint));
 assert.ok(faint[0].x<=800&&faint[0].y<=820&&faint[0].x+faint[0].width>=833&&faint[0].y+faint[0].height>=853);
 const many=placed(1024,1024,[0,1,2,3,4,5].map(index=>({text:codeB,x:60+index*150,y:500,scale:1})));
 assert.equal(find(many).length,4,'at most four regions per import');
});
test('file() rejects a jsQR-readable low-contrast second code after the native hit is masked',async()=>{
 const a={text:codeA,x:320,y:320,scale:2},b={text:codeB,x:67,y:71,scale:6,ink:168};
 const image=placed(420,420,[a,b],230);
 const masked=new Uint8ClampedArray(image.data);
 for(let y=316;y<398;y++)masked.fill(255,(y*420+316)*4,(y*420+398)*4);
 assert.equal(jsQR(masked,420,420)?.data,codeB);
 const e=environment({image,BarcodeDetector:class{
  async detect(){return [{rawValue:codeA,boundingBox:{x:a.x,y:a.y,width:74,height:74}}];}
 }});
 e.context.performance={now:()=>0};
 const delivered=[];
 const scanner=e.scanner.create({video:e.video,onDecode:text=>delivered.push(text)});
 await assert.rejects(scanner.file({size:1024,type:'image/png'}),{code:'qr_multiple'});
 assert.deepEqual(delivered,[]);
});
test('a different small code beside a large one is ambiguous even when only the full frame can read it',async()=>{
 const e=environment(),frame=placed(2048,2048,[{text:codeA,x:97,y:125,scale:7},{text:codeB,x:1681,y:1703,scale:1}]);
 const alone=placed(2048,2048,[{text:codeB,x:1681,y:1703,scale:1}]);
 assert.equal(jsQR(new Uint8ClampedArray(alone.data),2048,2048)?.data,codeB,'the small code is readable on its own at frame scale');
 await assert.rejects(e.scanner.decode(canvas(frame),null,{thorough:true,budgetMs:30000}),error=>error.code==='qr_multiple');
});
test('copies of one payload are one code; a third, different code is still ambiguous in import and camera modes',async()=>{
 const e=environment();
 const three=placed(900,700,[{text:codeA,x:80,y:80,scale:5},{text:codeA,x:555,y:95,scale:5},{text:codeB,x:555,y:470,scale:4}]);
 await assert.rejects(e.scanner.decode(canvas(three),null,{thorough:true,budgetMs:30000}),error=>error.code==='qr_multiple');
 // The live camera reads one view per frame: it may see nothing (and keep
 // scanning) but must never settle on one of several different codes.
 assert.ok([null,'qr_multiple'].includes(await e.scanner.decode(canvas(three)).then(value=>value,error=>error.code)));
 const copies=placed(900,700,[{text:codeA,x:80,y:80,scale:5},{text:codeA,x:555,y:95,scale:5}]);
 assert.equal(await e.scanner.decode(canvas(copies),null,{thorough:true,budgetMs:30000}),codeA);
 assert.ok([null,codeA].includes(await e.scanner.decode(canvas(copies))),'the camera never reports copies of one code as ambiguous');
});
test('a single native result is verified: a different bundled-decoder code is ambiguous, the same pixels are not',async()=>{
 const e=environment(),both=placed(900,700,[{text:codeA,x:80,y:80,scale:5},{text:codeB,x:555,y:400,scale:4}]);
 const n=(()=>{const c=qr(0,'M');c.addData(codeA);c.make();return c.getModuleCount();})();
 const nativeA={detect:async()=>[{rawValue:codeA,boundingBox:{x:80,y:80,width:n*5,height:n*5}}]};
 await assert.rejects(e.scanner.decode(canvas(both),nativeA,{thorough:true,budgetMs:30000}),error=>error.code==='qr_multiple');
 await assert.rejects(e.scanner.decode(canvas(both),nativeA),error=>error.code==='qr_multiple');
 const only=placed(900,700,[{text:codeA,x:80,y:80,scale:5}]);
 assert.equal(await e.scanner.decode(canvas(only),nativeA,{thorough:true,budgetMs:30000}),codeA);
 // A detector that never settles cannot hold the scan.
 const hung={detect:()=>new Promise(()=>{})},started=Date.now();
 assert.equal(await e.scanner.decode(canvas(only),hung),codeA);assert.ok(Date.now()-started<4000);
});
test('the import ladder has a wall-clock budget and yields to the event loop between steps',async()=>{
 let calls=0;
 const slow=()=>{calls++;const until=Date.now()+150;while(Date.now()<until){/* simulated decoder cost */}return null;};
 const context={jsQR:slow,TextDecoder,setTimeout,clearTimeout,performance,document:{documentElement:{dataset:{}}},navigator:{userAgent:''}};
 context.window=context;vm.runInNewContext(source,context);
 // 400x300 (was 800x600): serial steps now reserve their worst-case estimate
 // (170 ms here), so this frame still leaves room for several 150 ms steps.
 const frame={width:400,height:300,data:new Uint8ClampedArray(400*300*4).fill(255),scale:1,x:0,y:0};
 let ticks=0;const interval=setInterval(()=>{ticks++;},1);
 const started=Date.now();
 await assert.rejects(context.BilikaraKtvScanner.search(frame,{thorough:true,budgetMs:1000}),error=>error.code==='qr_timeout');
 const elapsed=Date.now()-started;clearInterval(interval);
 // The ladder stops at 60% of the budget; one decoder step may overrun it.
 assert.ok(elapsed<1000*0.6+150+250,`budget enforced (${elapsed} ms)`);
 assert.ok(calls>=2&&ticks>=calls-1,`event loop ran between steps (calls ${calls}, ticks ${ticks})`);
 // FINE_EDGE 2048 (was 3200): its native-scale tiles dominated the import
 // checks on noisy photos (CI-7); the reviewed 2048px guard layouts are unchanged.
 assert.deepEqual({...context.BilikaraKtvScanner.limits},{MAX_IMAGE_BYTES:25*1024*1024,MAX_IMAGE_PIXELS:50000000,WORK_EDGE:1600,FINE_EDGE:2048,FULL_DECODE_PIXELS:24000000,BUDGET_MS:4000,IMPORT_MS:8000});
});
test('imports report too-large, unreadable and not-found images with separate codes',async()=>{
 const big=environment({image:{width:9000,height:6000,data:new Uint8ClampedArray(4)}});
 const huge=big.scanner.create({video:big.video,onDecode:()=>assert.fail('decoded'),onError:error=>assert.fail(error)});
 await assert.rejects(huge.file({size:1024,type:'image/jpeg'}),error=>error.code==='qr_too_large');assert.equal(big.urls.size,0);
 await assert.rejects(huge.file({size:1024,type:'text/plain'}),error=>error.code==='qr_read');
 const blank=environment({image:{width:640,height:480,data:new Uint8ClampedArray(640*480*4).fill(255)}});
 const none=blank.scanner.create({video:blank.video,onDecode:()=>assert.fail('decoded'),onError:error=>assert.fail(error)});
 await assert.rejects(none.file({size:1024,type:'image/png'}),error=>error.code==='qr_not_found');assert.equal(blank.urls.size,0);
});
test('without a worker no decoder step starts that cannot finish in the budget, and a late result is not returned',async()=>{
 const frame={...pixels('https://example.invalid/budget'),scale:1,x:0,y:0};
 for(const cost of [700,1500]){
  let time=0;const context={jsQR:(...args)=>{time+=cost;return jsQR(...args);},TextDecoder,setTimeout,clearTimeout,document:{documentElement:{dataset:{}}},navigator:{userAgent:''}};
  context.window=context;vm.runInNewContext(source,context);
  await assert.rejects(context.BilikaraKtvScanner.search(frame,{thorough:true,budgetMs:1000,now:()=>time}),error=>error.code==='qr_timeout',`decoder cost ${cost} ms`);
  assert.ok(time<=1000+cost,`stopped before overrunning by more than one started step (${time} ms)`);
 }
});
test('an empty final decoder call that crosses four seconds is a timeout',async()=>{
 const e=environment(),frame={...placed(64,64,[]),scale:1,x:0,y:0};
 let calls=0,time=0;
 const options={thorough:true,now:()=>time,pause:async()=>{}};
 e.context.jsQR=()=>{calls++;return null;};
 assert.equal(await e.scanner.search(frame,options),null);
 const lastCall=calls;
 calls=0;
 e.context.jsQR=()=>{if(++calls===lastCall)time=4100;return null;};
 await assert.rejects(e.scanner.search(frame,options),{code:'qr_timeout'});
 assert.equal(calls,lastCall);
});
// Import decoding may use the whole import deadline: one 8000 ms cutoff for
// every step and result (was a separate 4000 ms decode cap).
const DECODE_DEADLINE=8000;
for(const [start,received,reply] of [[0,DECODE_DEADLINE+50,{text:codeA}],[6000,8200,{text:codeA}],[0,DECODE_DEADLINE,{text:null}]]){
 test(`file() discards a Worker reply received at ${received} ms before the timer runs`,async()=>{
  let time=0,terminated=0,send;
  const e=environment({image:placed(64,64,[]),workerUrl:'ktv-scanner.js',BarcodeDetector:class{
   async detect(){time=start;return [];}
  }});
  e.context.performance={now:()=>time};
  e.context.Worker=class{
   postMessage(){
    send=this.onmessage.bind(this);
    queueMicrotask(()=>{time=received;send({data:reply});});
   }
   terminate(){terminated++;}
  };
  const delivered=[];
  const scanner=e.scanner.create({video:e.video,onDecode:text=>delivered.push(text)});
  await assert.rejects(scanner.file({size:1024,type:'image/png'}),{code:'qr_timeout'});
  assert.equal(terminated,1);
  send({data:{text:codeB}});
  await Promise.resolve();
  assert.deepEqual(delivered,[]);
  assert.equal(e.timers.size,0);
 });
}
test('the page terminates a silent Worker at the decode deadline and ignores its queued message',async()=>{
 const e=environment({image:placed(64,64,[]),workerUrl:'ktv-scanner.js'});
 const timers=new Map(),delivered=[];
 let time=0,instance,late,ready,terminated=0;
 const started=new Promise(resolve=>{ready=resolve;});
 e.context.performance={now:()=>time};
 e.context.setTimeout=(callback,ms)=>{timers.set(callback,ms);return callback;};
 e.context.clearTimeout=callback=>timers.delete(callback);
 e.context.Worker=class{
  postMessage(){instance=this;late=this.onmessage;ready();}
  terminate(){terminated++;}
 };
 const scanner=e.scanner.create({video:e.video,onDecode:text=>delivered.push(text)});
 const outcome=scanner.file({size:1024,type:'image/png'});
 await started;
 assert.deepEqual([...timers.values()],[DECODE_DEADLINE]);
 time=DECODE_DEADLINE;
 for(const fire of timers.keys())fire();
 await assert.rejects(outcome,{code:'qr_timeout'});
 assert.equal(terminated,1);
 assert.equal(instance.onmessage,null);
 late({data:{text:codeA}});
 await Promise.resolve();
 assert.deepEqual(delivered,[]);
 assert.equal(timers.size,0);
});
// Synchronous page steps cannot be interrupted, so after a Worker startup
// failure a step starts only if its conservative estimate fits before the
// deadline, and the import settles before it instead of after an overrunning
// step. Before any step is measured: 1 s per megapixel, at least 250 ms
// (786 ms for this 1024x768 frame; 250 ms for 64x64, which would otherwise
// start a 600 ms step with 200 ms left). With 1500 ms left the first step
// fits; afterwards 1.5x the measured rate no longer fits the 60% ladder.
for(const [size,remaining,steps] of [[1024,500,0],[1024,1500,1],[64,200,0]]){
 test(`a Worker startup failure with ${remaining} ms left runs only page steps that fit (${size}px)`,async()=>{
  const e=environment({image:placed(size,size*3/4,[]),workerUrl:'ktv-scanner.js'});
  let time=0,calls=0,terminated=0;
  e.context.performance={now:()=>time};
  e.context.Worker=class{
   postMessage(){time=DECODE_DEADLINE-remaining;this.onerror({preventDefault(){}});}
   terminate(){terminated++;}
  };
  e.context.jsQR=()=>{calls++;time+=600;return null;};
  const scanner=e.scanner.create({video:e.video,onDecode:()=>assert.fail('delivered a late result')});
  await assert.rejects(scanner.file({size:1024,type:'image/png'}),{code:'qr_timeout'});
  assert.equal(calls,steps);
  assert.ok(time<DECODE_DEADLINE,`settled before the deadline (${time} ms)`);
  assert.equal(terminated,1);
 });
}
test('a result arriving after the overall deadline during native detection is a timeout',async()=>{
 let time=0;
 const e=environment({image:placed(64,64,[]),BarcodeDetector:class{
  async detect(){time=8200;return [{rawValue:codeA},{rawValue:codeB}];}
 }});
 e.context.performance={now:()=>time};
 const scanner=e.scanner.create({video:e.video,onDecode:()=>assert.fail('delivered a late result')});
 await assert.rejects(scanner.file({size:1024,type:'image/png'}),{code:'qr_timeout'});
 assert.equal(e.urls.size,0);
});
test('closing the scanner settles a pending import and a stale import never delivers',async()=>{
 const loads=[];
 const context={jsQR,TextDecoder,setTimeout,clearTimeout,performance,
  document:{documentElement:{dataset:{}},createElement:()=>({getContext:()=>({fillRect(){},drawImage(){},getImageData:()=>({...code,data:new Uint8ClampedArray(code.data)})})})},
  navigator:{userAgent:''},URL:class extends URL{static createObjectURL(){return 'blob:owned';}static revokeObjectURL(){}},
  Image:class{constructor(){this.naturalWidth=code.width;this.naturalHeight=code.height;loads.push(this);}set src(value){this.value=value;}},requestAnimationFrame:()=>1,cancelAnimationFrame(){}};
 const code=pixels('https://example.invalid/second-import');
 context.window=context;vm.runInNewContext(source,context);
 const decoded=[],video={pause(){},hidden:true,srcObject:null};
 const scanner=context.BilikaraKtvScanner.create({video,onDecode:raw=>decoded.push(raw),onError:error=>assert.fail(error)});
 const first=scanner.file({size:1024,type:'image/png'});
 scanner.stop();
 await assert.rejects(first,error=>error.name==='AbortError','closing settles the pending load');
 const older=scanner.file({size:1024,type:'image/png'}),newer=scanner.file({size:1024,type:'image/png'});
 await assert.rejects(older,error=>error.name==='AbortError','a newer import retires the older one');
 loads[1].onload?.();loads[2].onload();
 await newer;
 assert.deepEqual(decoded,['https://example.invalid/second-import'],'only the newer import delivers');
});
test('the scanner scripts parse unchanged for the Android WebView 83 compatibility baseline',async()=>{
 const {transformSync}=await import('esbuild');
 const {readdirSync}=await import('node:fs');
 const scripts=readdirSync(new URL('../static/',import.meta.url)).filter(name=>/^ktv-scanner.*\.js$/.test(name));
 assert.ok(scripts.includes('ktv-scanner.js'));
 for(const name of scripts){
  const code=readFileSync(new URL(`../static/${name}`,import.meta.url),'utf8');
  // esbuild lowers any syntax newer than the target; identical output means
  // the file needs no lowering for Chromium 83.
  const lowered=transformSync(code,{loader:'js',target:'chrome83'}).code,modern=transformSync(code,{loader:'js',target:'esnext'}).code;
  assert.equal(lowered,modern,`${name} uses syntax newer than Chromium 83`);
 }
});

function remoteScanFixture(t, reply=(_request,view)=>({ok:true,data:view})) {
 const {context,scanner}=environment();
 const nodes=new Map(),requests=[],messages=[],deadlines=[],schedule=context.setTimeout;
 context.setTimeout=(run,ms)=>{if(ms===25000)deadlines.push(run);return schedule(run,ms);};
 const node=id=>{
  if(!nodes.has(id))nodes.set(id,{
   attrs:new Map(),dataset:{},children:[],classList:{add(){},remove(){},toggle(){}},
   hasAttribute(key){return this.attrs.has(key);},setAttribute(key,value){this.attrs.set(key,value);},
   removeAttribute(key){this.attrs.delete(key);},addEventListener(type,listener){this[`on${type}`]=listener;},querySelector:()=>node('footer'),querySelectorAll:()=>[],
  });
  return nodes.get(id);
 };
 const connectionId='c'.repeat(64),requestId='d'.repeat(64);
 const view={connection_id:connectionId,host_epoch:'fixture',revision:1,capabilities:{scan:true,submit:true},
  room:{status:'disconnected'},session:{connection_id:connectionId,request_id:requestId,status:'accepted',remaining_seconds:60}};
 let decode;
 context.BilikaraKtvScanner={...scanner,surface({onDecode}){decode=onDecode;return {capture:node("ktv-capture"),video:{hidden:true},live:()=>true,stop(){},setDisabled(){},waitingForAndroidPermission:()=>false};}};
 Object.assign(context.document,{getElementById:node,addEventListener(){}});
 context.document.documentElement.classList={remove(){}};
 Object.assign(context,{t:key=>key,addEventListener(){},MutationObserver:class{observe(){}},AbortController,TextEncoder,
  clientHeaders:value=>value,closeRemoteContextualInfo(){},setFormMessage:text=>messages.push(text),
  async fetch(path,{body,signal}){
   const request=JSON.parse(body).request;
   requests.push({path,...request});
   const payload=await reply(request,view,signal);
   return {ok:payload.ok,json:async()=>payload};
  }});
 context.BilikaraExportGuard=require('../static/export-guard.js');
 vm.runInNewContext(readFileSync(new URL('../static/ktv-remote.js',import.meta.url),'utf8'),context);
 context.BilikaraKtvRemote.presence(view);
 t.after(()=>context.BilikaraKtvRemote.disconnected());
 return {node,requests,decode,view,messages,deadlines,presence:context.BilikaraKtvRemote.presence};
}

test('Remote assistance that could not be ended stays on the phone, to be ended there',async t=>{
 const canceled=view=>({ok:true,data:{...view,revision:9,session:{...view.session,status:'canceled'}}});
 let answer='fail';
 const f=remoteScanFixture(t,(_request,view,signal)=>answer==='fail'?{ok:false,code:'ktv_http'}
  :answer==='hang'?new Promise((_resolve,reject)=>signal.addEventListener('abort',()=>reject(signal.reason))):canceled(view));
 const settle=()=>new Promise(resolve=>setTimeout(resolve,5)),cancel=f.node('ktv-cancel-session');
 const accepted=revision=>f.presence({...f.view,revision});
 cancel.onclick();await settle();
 assert.deepEqual(f.messages,['ktv.error.cancel']);
 f.presence({...f.view,revision:2,session:{...f.view.session,status:'approval_pending'}});
 assert.equal(f.node('ktv-session-status').textContent,'ktv.session.approval_pending','its later states are followed again');
 assert.equal(cancel.hidden,false);
 answer='hang';cancel.onclick();
 accepted(3);assert.equal(f.requests.length,2);
 f.deadlines.at(-1)();await settle();
 assert.deepEqual(f.messages,['ktv.error.cancel','ktv.error.cancel'],'a Host that never answers has not ended it either');
 answer='done';cancel.onclick();await settle();
 assert.equal(cancel.hidden,true);
 accepted(10);assert.equal(cancel.hidden,true,'late frames of an ended assistance stay ignored');
 assert.equal(f.messages.length,2);
});

test('Remote home pairing only offers a connection check',t=>{
 const f=remoteScanFixture(t);
 f.presence({...f.view,revision:2,candidate_owned:true,session:{...f.view.session,status:'authorization_pending'},
  room:{status:'authorization_pending',room_kind:'home',connection_type:'purek'}});
 assert.equal(f.node('ktv-authorization').hidden,true);
 assert.equal(f.node('ktv-check').hidden,false);
 assert.equal(f.node('ktv-check').textContent,'ktv.check');
 assert.equal(f.node('ktv-menu-scan').textContent,'purek.continuePairing');
});

test('Remote scan opens ordinary web links locally and passes LAN DLNA URLs to the Host',async t=>{
 const f=remoteScanFixture(t);
 const html=readFileSync(new URL('../static/remote.html',import.meta.url),'utf8');
 assert.ok(/id="ktv-qr-web-open"[^>]*target="_blank" rel="noopener noreferrer"/.test(html));
 for(const url of ['https://example.invalid/scan?q=example','http://192.168.1.8/control?ui=1','http://8.8.8.8:8080/description.xml','https://www.hpplay.cn/cast','http://169.254.1.2:8200/description.xml','http://100.64.0.2:8200/description.xml']){
  await f.decode(url);
  assert.equal(f.node('ktv-qr-web').hidden,false,url);
  assert.equal(f.node('ktv-qr-web-open').href,url);
  assert.equal(f.node('ktv-qr-web-hint').hidden,true,'ordinary pages do not show LeBo casting guidance');
 }
 assert.deepEqual(f.requests,[]);
 for(const url of ['http://192.168.1.8:80/description.xml','http://10.0.0.2:8080/description.xml','http://172.31.0.2:81/description.xml','http://192.168.1.8/description.xml','https://192.168.1.8:8443/description.xml',homePrefix+'fixture']){
  await f.decode(url);
  assert.equal(f.node('ktv-qr-web').hidden,true,url);
  assert.equal(f.requests.at(-1).operation,'ktv.scan.submit');
  assert.equal(f.requests.at(-1).url,url);
 }
});

test('Remote only retires a LeBo scan with Host confirmation and ignores a late LeBo scan in authorization',async t=>{
 const lebo='https://h5.hpplay.com.cn/webapps/h5/mapp/#/qrCode?scene=fixture';
 const home=view=>({...view,revision:3,candidate_owned:true,session:{...view.session,status:'authorization_pending'},
  room:{status:'authorization_pending',room_kind:'home',connection_type:'purek'}});
 const failed=remoteScanFixture(t,()=>({ok:false,code:'ktv_busy'}));
 await failed.decode(lebo);
 assert.deepEqual(failed.requests,[{path:'/api/ktv/remote',operation:'ktv.scan.cancel',request_id:failed.view.session.request_id,host_epoch:'fixture'}]);
 assert.equal(failed.node('ktv-qr-web-open').href,lebo);
 assert.equal(failed.node('ktv-qr-web-hint').hidden,false);
 assert.equal(failed.node('ktv-remote-error').textContent,'ktv.error.handoff_cancel');
 failed.presence(home(failed.view));
 assert.equal(failed.node('ktv-check').hidden,false,'failed cancellation keeps later authorization states');
 await failed.decode(lebo);
 assert.equal(failed.requests.length,1,'a late scan never cancels a staged authorization');
 assert.equal(failed.node('ktv-check').hidden,false);
 const confirmed=remoteScanFixture(t,(_request,view)=>({ok:true,data:{...view,revision:2,session:{...view.session,status:'canceled'}}}));
 await confirmed.decode(lebo);
 assert.equal(confirmed.node('ktv-qr-web-open').href,lebo);
 assert.equal(confirmed.node('ktv-cancel-session').hidden,true);
 confirmed.presence(home(confirmed.view));
 assert.equal(confirmed.node('ktv-check').hidden,true,'confirmed cancellation ignores late active frames');
});
