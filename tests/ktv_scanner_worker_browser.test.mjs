// Imported photos decode in a same-origin worker with a hard deadline; the page
// stays responsive. Real Chromium, synthetic codes, static files over loopback.
import assert from 'node:assert/strict';
import test from 'node:test';
import {open} from './ktv_scanner_page_support.mjs';
import {distantPhoto} from './qr_photo_fixture.mjs';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {connect} from 'node:net';
import {tmpdir} from 'node:os';
import path from 'node:path';

// Every test fails instead of waiting forever (teardown is bounded in
// ktv_scanner_page_support.mjs). The slowest takes about 8 s on four vCPUs;
// this leaves room for one vCPU.
const TEST_TIMEOUT=120000;

// Draws one code on a large noisy photo and imports it while a 10 ms interval
// measures the longest main-thread stall: of the whole import in maxGap, and in
// waitingGap only since the photo was last handed to a decoder. Decoding the
// picture and painting it come before that and are the page's own work.
async function importPhoto(page,text,{spread=128,base=96}={}){
  return page.evaluate(async({text,spread,base})=>{
    const width=3000,height=2200,canvas=document.createElement('canvas');canvas.width=width;canvas.height=height;
    const context=canvas.getContext('2d'),image=context.createImageData(width,height);
    let state=1;for(let i=0;i<image.data.length;i+=4){state=(Math.imul(state,1664525)+1013904223)>>>0;const v=base+Math.floor((state>>>24)*spread/256);image.data[i]=image.data[i+1]=image.data[i+2]=v;image.data[i+3]=255;}
    context.putImageData(image,0,0);
    const code=qrcode(0,'M');code.addData(text);code.make();const n=code.getModuleCount(),scale=18,x=900,y=500;
    context.fillStyle='#fff';context.fillRect(x-4*scale,y-4*scale,(n+8)*scale,(n+8)*scale);context.fillStyle='#000';
    for(let my=0;my<n;my++)for(let mx=0;mx<n;mx++)if(code.isDark(my,mx))context.fillRect(x+mx*scale,y+my*scale,scale,scale);
    const blob=await new Promise(resolve=>canvas.toBlob(resolve,'image/jpeg',0.9));
    const file=new File([blob],'photo.jpg',{type:'image/jpeg'});
    let decoded=null,last=performance.now(),maxGap=0;
    let waitingGap=null,handed=0;
    const stall=now=>{maxGap=Math.max(maxGap,now-last);if(handed)waitingGap=Math.max(waitingGap??0,now-Math.max(last,handed));last=now;};
    const post=Worker.prototype.postMessage;Worker.prototype.postMessage=function(...message){post.apply(this,message);handed=performance.now();waitingGap=0;};
    const interval=setInterval(()=>stall(performance.now()),10);
    const scanner=BilikaraKtvScanner.create({video:document.createElement('video'),onDecode:value=>{decoded=value;},onError:()=>{}});
    const started=performance.now();let failed=null;
    try{await scanner.file(file);}catch(error){failed=error.code||String(error);}
    // Include the stretch from the last tick to settlement.
    clearInterval(interval);stall(performance.now());Worker.prototype.postMessage=post;
    return {decoded,code:failed,elapsed:performance.now()-started,maxGap,waitingGap,waited:performance.now()-handed,workers:window.__workers,deadline:BilikaraKtvScanner.limits.IMPORT_MS};
  },{text,spread,base});
}

for(const reader of [false,true])
test(`an imported photo decodes in a worker while the page keeps running (${reader?'WebAssembly':'jsQR'})`,{timeout:TEST_TIMEOUT},async t=>{
  const {page}=await open(t,{reader}),text='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=0123abcd-4567-89ef-0123-456789abcdef&name=worker';
  // A light screen-like background with sensor noise, as in a real capture.
  const result=await importPhoto(page,text,{base:200,spread:40});
  assert.equal(result.code,null);assert.equal(result.decoded,text);
  assert.ok(result.workers>=1,'decoding ran in a worker');
  // Imports no longer have a separate 4 s decode cap (CI-7: a 4 vCPU runner
  // could not finish the uniqueness checks in it); the import deadline is
  // their single cutoff, measured here from the import call.
  assert.ok(result.elapsed<result.deadline,`within the budget (${Math.round(result.elapsed)} ms)`);
  // Image decode and canvas painting remain on the page; jsQR does not.
  assert.ok(result.maxGap<400,`main thread stayed responsive (longest stall ${Math.round(result.maxGap)} ms)`);
});

for(const reader of [false,true])
test(`a pure-noise worst case settles by the import deadline without blocking the page (${reader?'WebAssembly':'jsQR'})`,{timeout:TEST_TIMEOUT},async t=>{
  const {page}=await open(t,{reader});
  const result=await importPhoto(page,'http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=noise');
  assert.ok(result.code===null||result.code==='qr_timeout',String(result.code));
  assert.ok(result.workers>=1);
  assert.ok(result.elapsed<result.deadline+500,`settled by the deadline (${Math.round(result.elapsed)} ms)`);
  assert.ok(result.maxGap<400,`main thread stayed responsive (longest stall ${Math.round(result.maxGap)} ms)`);
});

for(const reader of [false,true])
test(`a decoder that never returns is terminated at the hard deadline with an explicit timeout (${reader?'WebAssembly':'jsQR'})`,{timeout:TEST_TIMEOUT},async t=>{
  const {page,server}=await open(t,{reader});server.hang=true;
  const result=await importPhoto(page,'https://example.invalid/never-decoded');
  assert.equal(result.decoded,null);assert.equal(result.code,'qr_timeout');
  assert.ok(result.workers>=1);
  // Import decoding now ends at the import deadline rather than a separate
  // 4 s cap, so the hung worker is terminated there (500 ms for scheduling).
  assert.ok(result.elapsed<result.deadline+500,`terminated on time (${Math.round(result.elapsed)} ms)`);
  assert.ok(result.waited>2000,`the decoder had the photo while it hung (${Math.round(result.waited)} ms)`);
  assert.ok(result.waitingGap!==null&&result.waitingGap<400,`page never blocked by the hung decoder (longest stall ${Math.round(result.waitingGap)} ms)`);
});

// Production entry: real image Blobs through scanner.file(). Codes are drawn
// at `scale` px per module with their grid origin at x,y on white.
async function importDrawn(page,{width,height,codes,type='image/png',background='#fff'}){
  return page.evaluate(async({width,height,codes,type,background})=>{
    const canvas=document.createElement('canvas');canvas.width=width;canvas.height=height;
    const context=canvas.getContext('2d');context.fillStyle=background;context.fillRect(0,0,width,height);
    for(const {text,x,y,scale,ink='#000'}of codes){const code=qrcode(0,'M');code.addData(text);code.make();const n=code.getModuleCount();
      context.fillStyle=ink;
      for(let my=0;my<n;my++)for(let mx=0;mx<n;mx++)if(code.isDark(my,mx))context.fillRect(x+mx*scale,y+my*scale,scale,scale);}
    const blob=await new Promise(resolve=>canvas.toBlob(resolve,type,0.95));
    let decoded=null;const scanner=BilikaraKtvScanner.create({video:document.createElement('video'),onDecode:value=>{decoded=value;},onError:()=>{}});
    try{await scanner.file(new File([blob],'photo',{type}));return {decoded};}catch(error){return {decoded,code:error.code||error.name};}
  },{width,height,codes,type,background});
}
const A='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=aaaaaaaa';
const B='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.9:49152&token=bbbbbbbb';

for(const reader of [false,true])
test(`through file(), a small second code that the working frame cannot resolve is still ambiguous (${reader?'WebAssembly':'jsQR'})`,{timeout:TEST_TIMEOUT},async t=>{
  const {page}=await open(t,{reader});
  assert.deepEqual(await importDrawn(page,{width:2048,height:2048,codes:[{text:A,x:97,y:125,scale:7},{text:B,x:1681,y:1703,scale:1}]}),{decoded:null,code:'qr_multiple'});
  assert.deepEqual(await importDrawn(page,{width:2048,height:2048,codes:[{text:A,x:97,y:125,scale:7}]}),{decoded:A},'the large code alone still decodes');
  assert.deepEqual(await importDrawn(page,{width:900,height:700,codes:[{text:A,x:80,y:80,scale:5},{text:A,x:555,y:95,scale:5},{text:B,x:555,y:470,scale:4}]}),{decoded:null,code:'qr_multiple'});
  assert.deepEqual(await importDrawn(page,{width:900,height:700,codes:[{text:A,x:80,y:80,scale:5},{text:A,x:555,y:95,scale:5}]}),{decoded:A});
});

// Codes as long as a venue's, photographed with a phone from across the room.
const venue=place=>`http://wx.chunk.cn/projection/login?bill_id=00000000-0000-4000-8000-000000000000&place_code=${place}&projection_url=${'QWxs'.repeat(46)}`;
async function importDistant(page,photo){
  return page.evaluate(`(async()=>{
    const file=await (${distantPhoto})(${JSON.stringify(photo)});let decoded=null;
    const scanner=window.lastScanner=BilikaraKtvScanner.create({video:document.createElement('video'),onDecode:value=>{decoded=value;},onError:()=>{}}),at=performance.now();
    try{await scanner.file(file);return {decoded,elapsed:performance.now()-at};}catch(error){return {decoded,code:error.code||error.name,elapsed:performance.now()-at};}
  })()`);
}
const middle=(module,place=101)=>({text:venue(place),x:.5,y:.42,module});

test('a small and soft code in a 12-megapixel photo is read, with the reader from this origin only',{timeout:TEST_TIMEOUT},async t=>{
  const {page,server}=await open(t,{reader:true}),foreign=[];
  page.on('request',request=>{if(!request.url().startsWith(`http://127.0.0.1:${server.port}/`)&&!request.url().startsWith('blob:'))foreign.push(request.url());});
  // Small, out of focus, so small that only an enlarged part shows it, and then only sharpened.
  for(const photo of [{codes:[middle(3)],blur:1.2},{codes:[middle(5)],blur:2.5},{codes:[middle(2.6)],blur:1},{codes:[middle(2.2)],blur:1}]){
    const {decoded,code,elapsed}=await importDistant(page,photo);
    assert.deepEqual([decoded,code],[venue(101),undefined],JSON.stringify(photo.codes[0].module));
    assert.ok(elapsed<8000,`${Math.round(elapsed)} ms`);
  }
  assert.ok(server.requests.includes('/zxing-reader.wasm'));assert.deepEqual(foreign,[]);
  // Two rooms in one photo stay a question, also when both are small; the same code twice is one room.
  const pair=place=>({codes:[{...middle(2.6),x:.35},{...middle(2.6,place),x:.65}],blur:1});
  assert.equal((await importDistant(page,pair(102))).code,'qr_multiple');
  assert.equal((await importDistant(page,pair(101))).decoded,venue(101));
  assert.equal((await importDistant(page,{codes:[]})).code,'qr_not_found');
});

test('jsQR misses that photo and still reads an ordinary one where a policy refuses WebAssembly',{timeout:TEST_TIMEOUT},async t=>{
  const {page,server}=await open(t,{reader:'refused'});
  assert.equal((await importDistant(page,{codes:[middle(3)],blur:1.2})).code,'qr_not_found');
  assert.equal((await importDistant(page,{codes:[middle(8)],blur:1.2})).decoded,venue(101));
  assert.equal(server.requests.filter(path=>path==='/zxing-reader.js').length,1,'refused once, not asked again');
});

test('a reader that does not arrive leaves time for jsQR; closing meanwhile ends the import',{timeout:TEST_TIMEOUT},async t=>{
  const {page,server}=await open(t,{reader:true});server.stall=true;
  const {decoded,elapsed}=await importDistant(page,{codes:[middle(8)],blur:1.2});
  assert.equal(decoded,venue(101));assert.ok(elapsed>=3000&&elapsed<8000,`${Math.round(elapsed)} ms`);
  const asked=server.requests.filter(path=>path==='/zxing-reader.wasm').length,closing=importDistant(page,{codes:[middle(8)],blur:1.2});
  while(server.requests.filter(path=>path==='/zxing-reader.wasm').length===asked)await new Promise(resolve=>setTimeout(resolve,20));
  await page.evaluate(()=>window.lastScanner.stop());
  assert.equal((await closing).code,'AbortError');
});

// The fine view is capped at 2048px, where a 1 px/module code in a 3200px
// photo is no longer readable. Small isolated regions are re-read from the
// source at full resolution, so that code alone decodes and beside another is
// ambiguous (review round 1 of the CI-7 fix).
// Review round 2 adds a low-contrast variant. The bundled jsQR reads a 1
// px/module code in gray 120 on 230 at native scale but not after the 2048px
// downscale; gray 188 on 230 it reads at no scale (candidate selection for
// that case is covered in ktv_scanner.test.mjs), so 120 is the variant where
// a second code could otherwise go unnoticed.
for(const [variant,background,ink] of [['black on white','#fff','#000'],['low contrast','#e6e6e6','#787878']])
for(const reader of [false,true])
test(`a 3200px photo keeps a 1 px/module code that the 2048px fine view cannot resolve (${variant}, ${reader?'WebAssembly':'jsQR'})`,{timeout:TEST_TIMEOUT},async t=>{
  const {page}=await open(t,{reader});
  const large={text:A,x:100,y:125,scale:9},small={text:B,x:2798,y:2788,scale:1,ink},photo={width:3200,height:3200,background};
  // Positive control: at native scale the small code is readable on its own.
  assert.equal(await page.evaluate(({text,background,ink})=>{
    const code=qrcode(0,'M');code.addData(text);code.make();const n=code.getModuleCount(),size=n+2*8;
    const canvas=document.createElement('canvas');canvas.width=canvas.height=size;const context=canvas.getContext('2d');
    context.fillStyle=background;context.fillRect(0,0,size,size);context.fillStyle=ink;
    for(let my=0;my<n;my++)for(let mx=0;mx<n;mx++)if(code.isDark(my,mx))context.fillRect(8+mx,8+my,1,1);
    return jsQR(context.getImageData(0,0,size,size).data,size,size)?.data??null;
  },{text:B,background,ink}),B);
  assert.deepEqual(await importDrawn(page,{...photo,codes:[large,small]}),{decoded:null,code:'qr_multiple'});
  assert.deepEqual(await importDrawn(page,{...photo,codes:[large]}),{decoded:A});
  if(ink==='#000')assert.deepEqual(await importDrawn(page,{...photo,codes:[small]}),{decoded:B},'the small code decodes on its own');
});

for(const reader of [false,true])
test(`large photos keep identical copies and reject a low-contrast small third code (${reader?'WebAssembly':'jsQR'})`,{timeout:TEST_TIMEOUT},async t=>{
  const {page}=await open(t,{reader});
  const copies=[{text:A,x:97,y:125,scale:7},{text:A,x:1150,y:240,scale:6}];
  const photo={width:2048,height:2048,background:'#e6e6e6'};
  assert.deepEqual(await importDrawn(page,{...photo,codes:copies}),{decoded:A});
  // Bundled jsQR reads these gray modules at native scale in the bottom-right
  // 1024px tile. The 1px/module black-on-white layout is covered above.
  const weak={text:B,x:1685,y:1703,scale:4,ink:'#a8a8a8'};
  assert.deepEqual(await importDrawn(page,{...photo,codes:[...copies,weak]}),{decoded:null,code:'qr_multiple'});
});

test('a newer import or closing retires a pending bitmap step and its late result',{timeout:TEST_TIMEOUT},async t=>{
  const {page}=await open(t);
  const result=await page.evaluate(async({A,B})=>{
    // Sources above FINE_EDGE take the resizing bitmap path.
    const photo=async text=>{const canvas=document.createElement('canvas');canvas.width=4000;canvas.height=3000;const context=canvas.getContext('2d');
      context.fillStyle='#fff';context.fillRect(0,0,4000,3000);context.fillStyle='#000';const code=qrcode(0,'M');code.addData(text);code.make();const n=code.getModuleCount();
      for(let my=0;my<n;my++)for(let mx=0;mx<n;mx++)if(code.isDark(my,mx))context.fillRect(800+mx*24,600+my*24,24,24);
      return new File([await new Promise(resolve=>canvas.toBlob(resolve,'image/jpeg',0.9))],'photo.jpg',{type:'image/jpeg'});};
    const [fileA,fileB]=[await photo(A),await photo(B)];
    const real=window.createImageBitmap.bind(window),held=[];let closed=0;
    // The first bitmap request of each round is held until released.
    window.createImageBitmap=(...args)=>{if(held.length&&held.every(h=>h.released))return real(...args);
      return new Promise(resolve=>held.push({released:false,release:async()=>{const bitmap=await real(...args);const close=bitmap.close.bind(bitmap);bitmap.close=()=>{closed++;close();};resolve(bitmap);}}));};
    const delivered=[];const scanner=BilikaraKtvScanner.create({video:document.createElement('video'),onDecode:value=>{delivered.push(value);},onError:()=>{}});
    const outcome=promise=>promise.then(()=>'ok',error=>error.name||error.code);
    const first=outcome(scanner.file(fileA));
    await new Promise(resolve=>{const wait=()=>held.length?resolve():setTimeout(wait,10);wait();});
    held[0].released=true;
    const second=outcome(scanner.file(fileB));
    const firstResult=await first;
    const secondResult=await second;
    await held[0].release();await new Promise(resolve=>setTimeout(resolve,200));
    // Closing while the bitmap step is pending settles at once.
    held.length=0;
    const third=outcome(scanner.file(fileA));
    await new Promise(resolve=>{const wait=()=>held.length?resolve():setTimeout(wait,10);wait();});
    const closedAt=performance.now();scanner.stop();
    const thirdResult=await third,settle=performance.now()-closedAt;
    await held[0].release();await new Promise(resolve=>setTimeout(resolve,200));
    return {firstResult,secondResult,thirdResult,settle,delivered,closed};
  },{A,B});
  assert.equal(result.firstResult,'AbortError','the older import is retired');
  assert.equal(result.secondResult,'ok');
  assert.equal(result.thirdResult,'AbortError');
  assert.ok(result.settle<100,`closing settles the pending import (${Math.round(result.settle)} ms)`);
  assert.deepEqual(result.delivered,[B],'only the newer import delivers; late bitmaps never do');
  assert.equal(result.closed,2,'both late bitmaps are closed');
});

// Teardown itself is bounded (review of the CI hang fix): a browser.close()
// that never settles must not keep the file alive or skip closing the server.
test('teardown stays bounded and still closes the server when browser.close() never settles',{timeout:TEST_TIMEOUT},async()=>{
  const directory=mkdtempSync(path.join(tmpdir(),'bilikara scanner teardown 中文 ')),record=path.join(directory,'record.json');
  try{
    writeFileSync(path.join(directory,'stuck_close.test.mjs'),[
      "import test from 'node:test';",
      "import {writeFileSync} from 'node:fs';",
      `import {open} from ${JSON.stringify(new URL('./ktv_scanner_page_support.mjs',import.meta.url).href)};`,
      "test('browser.close never settles',async t=>{",
      "  const {browser,server,browserPid}=await open(t,{closeMs:2000});",
      `  writeFileSync(${JSON.stringify(record)},JSON.stringify({port:server.port,browserPid}));`,
      "  browser.close=()=>new Promise(()=>{});",
      "});",
    ].join('\n'));
    const env={...process.env};delete env.NODE_TEST_CONTEXT;
    const started=performance.now();
    const result=spawnSync(process.execPath,['--test','stuck_close.test.mjs'],{cwd:directory,env,encoding:'utf8',timeout:60000});
    const elapsed=performance.now()-started,out=result.stdout+result.stderr;
    assert.equal(result.signal,null,`the file ends on its own (${Math.round(elapsed)} ms)\n${out}`);
    assert.equal(result.status,1,out);
    assert.ok(elapsed<30000,`bounded teardown (${Math.round(elapsed)} ms)`);
    assert.match(out,/browser\.close never settles: browser\.close\(\) did not settle within 2000 ms; killing the browser process tree\./);
    // The original failure is reported, not swallowed.
    assert.match(out,/✖ browser\.close never settles[\s\S]*browser\.close\(\) did not settle within 2000 ms/);
    const {port,browserPid}=JSON.parse(readFileSync(record,'utf8'));
    await assert.rejects(new Promise((resolve,reject)=>{const socket=connect(port,'127.0.0.1',()=>{socket.destroy();resolve();});socket.on('error',reject);}),{code:'ECONNREFUSED'},'the HTTP server was closed');
    assert.throws(()=>process.kill(browserPid,0),{code:'ESRCH'},'the browser process was killed');
  }finally{
    rmSync(directory,{recursive:true,force:true});
  }
});
