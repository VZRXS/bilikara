import assert from 'node:assert/strict';
import {test} from 'node:test';
import {readFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import vm from 'node:vm';
const require=createRequire(import.meta.url),qr=require('../static/qrcode-generator.js'),jsQR=require('../static/qr-decoder.js');
const source=readFileSync(new URL('../static/ktv-scanner.js',import.meta.url),'utf8');
function pixels(text,scale=5){const code=qr(0,'M');code.addData(text);code.make();const n=code.getModuleCount(),width=(n+8)*scale,data=new Uint8ClampedArray(width*width*4).fill(255);for(let y=0;y<n;y++)for(let x=0;x<n;x++)if(code.isDark(y,x))for(let dy=0;dy<scale;dy++)for(let dx=0;dx<scale;dx++){const p=(((y+4)*scale+dy)*width+(x+4)*scale+dx)*4;data[p]=data[p+1]=data[p+2]=0;}return{width,height:width,data};}
function canvas(image){return{width:image.width,height:image.height,getContext:()=>({getImageData:()=>({...image,data:new Uint8ClampedArray(image.data)})})};}
const homePrefix='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678&name=';
function bytePixels(bytes){const previous=qr.stringToBytes;try{qr.stringToBytes=()=>Array.from(bytes);return pixels('synthetic bytes');}finally{qr.stringToBytes=previous;}}
function environment({dataset={},userAgent='',BarcodeDetector,image=null,TextDecoder:Decoder=TextDecoder}={}){
 const timers=new Set(),urls=new Set();let cameraResolve,cameraReject;
 const video={hidden:true,srcObject:null,pause(){},async play(){}},context={jsQR,BarcodeDetector,TextDecoder:Decoder,isSecureContext:true,navigator:{userAgent,mediaDevices:{getUserMedia:()=>new Promise((resolve,reject)=>{cameraResolve=resolve;cameraReject=reject;})}},
  document:{documentElement:{dataset},createElement:()=>image?{...canvas(image),getContext:()=>({fillRect(){},drawImage(){},getImageData:()=>({...image,data:new Uint8ClampedArray(image.data)})})}:{}},performance,requestAnimationFrame:()=>1,cancelAnimationFrame(){},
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

test('permission visibility exemption is restricted to Android Host; page retirement still cancels it',async()=>{
 for(const dataset of [{},{nativeHost:'true',hostPlatform:'ios'},{nativeHost:'true',hostPlatform:'desktop'}]){
   const e=environment({dataset}),scanner=e.scanner.create({video:e.video,onDecode(){},onError(){}});
   const opening=scanner.camera();assert.equal(scanner.waitingForAndroidPermission(),false);scanner.stop();await opening;
   let stopped=0;e.cameraResolve({getTracks:()=>[{stop(){stopped++;}}]});await new Promise(resolve=>setImmediate(resolve));assert.equal(stopped,1);
 }
 const host=readFileSync(new URL('../static/purek-room.js',import.meta.url),'utf8');
 const remote=readFileSync(new URL('../static/ktv-remote.js',import.meta.url),'utf8');
 assert.match(host,/if\(document.hidden&&!scanner.waitingForAndroidPermission\(\)\)stopScan\(\)/);
 assert.match(host,/window.addEventListener\("pagehide",\(\)=>\{localLife\+\+;scanner.stop\(\)/);
 assert.match(remote,/if\(document.hidden\)scanner.stop\(\)/,'Remote retains its existing lifecycle');
});
test('the real bundled fallback reads QR pixels, rejects blank/multiple codes and tolerates unavailable native detection',async()=>{
 const e=environment(),text='https://wx.chunk.cn/projection/login?place_code=synthetic';
 assert.equal(await e.scanner.decode(canvas(pixels(text))),text);
 assert.equal(await e.scanner.decode(canvas(pixels(text)),{detect:async()=>{throw Error('unsupported native QR');}}),text);
 const image=pixels('one'),other=pixels('https://example.invalid/second-room',3),w=image.width+other.width+30,h=Math.max(image.height,other.height),data=new Uint8ClampedArray(w*h*4).fill(255);
 for(const [item,offset]of[[image,0],[other,image.width+30]])for(let y=0;y<item.height;y++)data.set(item.data.subarray(y*item.width*4,(y+1)*item.width*4),(y*w+offset)*4);
 assert.ok(jsQR(new Uint8ClampedArray(data),w,h),'the multi-code fixture must contain a readable first code');
 await assert.rejects(e.scanner.decode(canvas({width:w,height:h,data})),error=>error.code==='qr_image');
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
 const e=environment({image:pixels('fallback'),BarcodeDetector:class{constructor(){constructed++;}async detect(){detected++;return[{rawValue:'native fixture result'}];}}});
 const scanner=e.scanner.create({video:e.video,onDecode:raw=>decoded.push(raw),onError:error=>assert.fail(error)});
 assert.equal(constructed,0);
 for(let i=0;i<2;i++)await scanner.file({size:100,type:'image/png'});
 assert.equal(constructed,1);assert.equal(detected,2);assert.deepEqual(decoded,['native fixture result','native fixture result']);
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
 for(const key of ['.ktv-scan-gallery','.ktv-scan-capture','#denied-image-input','#denied-capture-input'])elements.set(key,node());
 elements.set('video',e.video);
 const root={classList:{add(){}},set innerHTML(value){markup=value;},querySelector:key=>elements.get(key)};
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
 for(const key of ['.ktv-scan-gallery','.ktv-scan-capture','#gif-image-input','#gif-capture-input'])elements.set(key,node());
 elements.set('video',e.video);e.context.document.addEventListener=()=>{};
 const root={classList:{add(){}},set innerHTML(value){markup=value;},querySelector:key=>elements.get(key)};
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
  assert.throws(() => scanner.coverRegion(0,480,300,300), error => error.code === 'qr_image');
});

test('Host routing isolates Pure K, web destinations, text and unsafe schemes', () => {
 const {classify}=environment().scanner;
 for(const value of ['https://wx.chunk.cn/projection/login?place_code=fixture', 'https://wx.chunk.cn./projection/login', 'https://wx.chunk.cn../projection/login', 'https://conn.dolphinstar.cn/Remote']) {
   assert.equal(classify(value).kind,'purek');
 }
 const link=classify('https://example.org/app?pair=fixture');
 assert.equal(link.kind,'web');assert.equal(link.preview,'https://example.org');
 assert.equal(classify('https://wx.chunk.cn.example.org/').kind,'web');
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
 const calls=[],hostSource=readFileSync(new URL('../static/purek-room.js',import.meta.url),'utf8');
 const host={window:{BilikaraKtvScanner:e.scanner},opened:true,mobile:true,snapshot:{connected:false},localLife:1,localPrepare:false,
  officialOwner:'',officialUrl:'',active:()=>false,paint(){},apply(){},applyAssistance(){},
  async request(route,body){calls.push({route,body});return{authorization_url:raw,room_kind:'home'};},
  async readState(){return{purek:{room_kind:'home'},ktv_assistance:{}};}};
 vm.runInNewContext(hostSource.slice(hostSource.indexOf('  async function handleQr('),hostSource.indexOf('  function position(')),host);
 await host.handleQr(raw);
 assert.equal(calls.length,1);assert.equal(calls[0].route,'/api/purek/prepare');assert.equal(calls[0].body.url,raw);
 assert.equal(host.officialUrl,raw,'Home prepare must retain the official link instead of stalling after scan');
});

test('Host routes schemeless and percent-encoded GBK home codes to Rust and classifies external origins privately',async()=>{
 const {scanner}=environment();
 const encoded=homePrefix.replace('http://','')+'%B2%E2%CA%D4';
 assert.equal(scanner.classify(encoded).kind,'purek');
 const input=readFileSync(new URL('../static/purek-room.js',import.meta.url),'utf8');
 const requests=[],results=[];
 const host={window:{BilikaraKtvScanner:scanner},opened:true,mobile:true,localLife:1,
  request:async(path,body)=>{requests.push([path,body.origin]);return{code:'purek_qr_lebo'};},
  setQrResult:result=>results.push(result)};
 vm.runInNewContext(input.slice(input.indexOf('  async function handleQr('),input.indexOf('  function stopScan(')),host);
 await assert.rejects(host.handleQr('https://qr.hpplay.cn/pair?token=private'),e=>e.code==='purek_qr_lebo');
 assert.deepEqual(requests,[['/api/cast/classify-qr','https://qr.hpplay.cn']]);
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
 const input=readFileSync(new URL('../static/purek-room.js',import.meta.url),'utf8');
 const strings=readFileSync(new URL('../static/i18n.json',import.meta.url),'utf8'),{languages}=JSON.parse(strings);
 for(const key of ['purek.homeReady','purek.homeHelp','purek.homeAuthorizationFailed','ktv.error.qr_encoding']){
  assert.equal(strings.split(JSON.stringify(key)+':').length-1,3,`${key}: exactly one entry per locale`);
 }
 const nodes=new Map(),node=id=>{if(!nodes.has(id))nodes.set(id,{textContent:'',dataset:{},children:[],classList:{toggle(){}},setAttribute(){},hasAttribute(){return false;},parentElement:{}});return nodes.get(id);};
 const {scanner}=environment();
 const context={window:{BilikaraKtvScanner:scanner},snapshot:{room_kind:'home',room_name:'Synthetic',connected:false},assistance:{devices:[],session:null},
  officialOwner:'',officialUrl:'',pending:false,mobile:true,opened:true,localPrepare:false,actionError:'',storedShown:false,
  state:{data:{}},byId:node,cast:()=>({}),canReconnect:()=>false,paintPipelineCheck(){},paintReceivers(){},candidateKey:()=>'',active:()=>false,
  scanner:{setDisabled(){}},modal:{classList:{toggle(){}}},selfTest:null};
 vm.runInNewContext(input.slice(input.indexOf('  function paint(){'),input.indexOf('  const errorKey=')),context);
 vm.runInNewContext(input.slice(input.indexOf('  const errorKey='),input.indexOf('  let actionError='))+';globalThis.errorTextForTest=errorText;',context);
 const remoteInput=readFileSync(new URL('../static/ktv-remote.js',import.meta.url),'utf8'),remote={window:context.window,room:{room_kind:'home'}};
 vm.runInNewContext(remoteInput.slice(remoteInput.indexOf('  function message('),remoteInput.indexOf('  function showError(')),remote);
 const help=node('purek-dialog-acquisition-help');
 for(const [language,labels]of Object.entries(languages)){
  context.t=key=>labels[key]||key;context.snapshot.room_kind='home';context.paint();
  remote.t=context.t;
  assert.equal(help.textContent,labels['purek.homeHelp'],language);
  assert.equal(node('ktv-host-room-status').textContent,labels['purek.homeReady']);
  assert.equal(context.errorTextForTest('purek_authorization'),labels['purek.homeAuthorizationFailed']);
  assert.equal(context.errorTextForTest('cast_purek_authorization_rejected'),labels['purek.homeAuthorizationFailed']);
  assert.equal(remote.message('purek_authorization'),labels['purek.homeAuthorizationFailed']);
  assert.equal(remote.message('qr_encoding'),labels['ktv.error.qr_encoding']);
  for(const vendor of ['lebo','youzi','dangbei']){
   const key='purek.error.qr_'+vendor,code='purek_qr_'+vendor;
   assert.ok(labels[key],language);
   assert.equal(context.errorTextForTest(code),labels[key]);
   assert.equal(remote.message(code),labels[key]);
  }
  context.snapshot.room_kind='ktv';context.paint();
  assert.equal(help.textContent,labels['ktv.hostLocalHelp']);assert.equal(node('purek-dialog-acquisition-help'),help);
 }
});
