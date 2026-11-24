// Imported photos decode in a same-origin worker with a hard deadline; the page
// stays responsive. Real Chromium, synthetic codes, static files over loopback.
import assert from 'node:assert/strict';
import test from 'node:test';
import {createServer} from 'node:http';
import {readFileSync} from 'node:fs';
import {chromium} from 'playwright';

const asset=name=>readFileSync(new URL(`../static/${name}`,import.meta.url));
// A decoder that never returns, served only after the page has loaded the real
// one, so the worker's importScripts receives it.
const hangingDecoder='self.jsQR=function(){for(;;){}};';

async function open(t){
  const server={hang:false};
  const http=createServer((request,response)=>{
    const path=new URL(request.url,'http://localhost').pathname;
    const body=path==='/'?'<!doctype html><meta charset="utf-8"><body><script src="/qrcode-generator.js"></script><script src="/qr-decoder.js"></script><script src="/ktv-scanner.js"></script></body>'
      :path==='/qr-decoder.js'&&server.hang?hangingDecoder
      :['/qr-decoder.js','/ktv-scanner.js','/qrcode-generator.js'].includes(path)?asset(path.slice(1)):null;
    if(body===null){response.writeHead(404).end();return;}
    response.writeHead(200,{'content-type':path==='/'?'text/html':'text/javascript','cache-control':'no-store'}).end(body);
  });
  await new Promise(resolve=>http.listen(0,'127.0.0.1',resolve));
  t.after(()=>new Promise(resolve=>http.close(resolve)));
  const browser=await chromium.launch({headless:true});t.after(()=>browser.close());
  const page=await browser.newPage();const errors=[];page.on('pageerror',error=>errors.push(error.message));
  t.after(()=>assert.deepEqual(errors,[]));
  await page.addInitScript(()=>{const Native=window.Worker;window.__workers=0;window.Worker=class extends Native{constructor(...args){super(...args);window.__workers++;}};});
  await page.goto(`http://127.0.0.1:${http.address().port}/`);
  await page.waitForFunction(()=>window.BilikaraKtvScanner&&window.jsQR&&window.qrcode);
  return {page,server};
}

// Draws one code on a large noisy photo and imports it while a 10 ms interval
// measures the longest main-thread stall.
async function importPhoto(page,text){
  return page.evaluate(async text=>{
    const width=3000,height=2200,canvas=document.createElement('canvas');canvas.width=width;canvas.height=height;
    const context=canvas.getContext('2d'),image=context.createImageData(width,height);
    let state=1;for(let i=0;i<image.data.length;i+=4){state=(Math.imul(state,1664525)+1013904223)>>>0;const v=96+(state>>>25);image.data[i]=image.data[i+1]=image.data[i+2]=v;image.data[i+3]=255;}
    context.putImageData(image,0,0);
    const code=qrcode(0,'M');code.addData(text);code.make();const n=code.getModuleCount(),scale=18,x=900,y=500;
    context.fillStyle='#fff';context.fillRect(x-4*scale,y-4*scale,(n+8)*scale,(n+8)*scale);context.fillStyle='#000';
    for(let my=0;my<n;my++)for(let mx=0;mx<n;mx++)if(code.isDark(my,mx))context.fillRect(x+mx*scale,y+my*scale,scale,scale);
    const blob=await new Promise(resolve=>canvas.toBlob(resolve,'image/jpeg',0.9));
    const file=new File([blob],'photo.jpg',{type:'image/jpeg'});
    let decoded=null,last=performance.now(),maxGap=0;
    const interval=setInterval(()=>{const now=performance.now();maxGap=Math.max(maxGap,now-last);last=now;},10);
    const scanner=BilikaraKtvScanner.create({video:document.createElement('video'),onDecode:value=>{decoded=value;},onError:()=>{}});
    const started=performance.now();let failed=null;
    try{await scanner.file(file);}catch(error){failed=error.code||String(error);}
    clearInterval(interval);
    return {decoded,code:failed,elapsed:performance.now()-started,maxGap,workers:window.__workers,budget:BilikaraKtvScanner.limits.BUDGET_MS};
  },text);
}

test('an imported photo decodes in a worker while the page keeps running',async t=>{
  const {page}=await open(t),text='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=0123abcd-4567-89ef-0123-456789abcdef&name=worker';
  const result=await importPhoto(page,text);
  assert.equal(result.code,null);assert.equal(result.decoded,text);
  assert.ok(result.workers>=1,'decoding ran in a worker');
  assert.ok(result.elapsed<result.budget+1500,`within the budget (${Math.round(result.elapsed)} ms)`);
  // Image decode and canvas painting remain on the page; jsQR does not.
  assert.ok(result.maxGap<400,`main thread stayed responsive (longest stall ${Math.round(result.maxGap)} ms)`);
});

test('a decoder that never returns is terminated at the hard deadline with an explicit timeout',async t=>{
  const {page,server}=await open(t);server.hang=true;
  const result=await importPhoto(page,'https://example.invalid/never-decoded');
  assert.equal(result.decoded,null);assert.equal(result.code,'qr_timeout');
  assert.ok(result.workers>=1);
  assert.ok(result.elapsed<result.budget+1000+1500,`terminated on time (${Math.round(result.elapsed)} ms)`);
  assert.ok(result.maxGap<400,`page never blocked by the hung decoder (longest stall ${Math.round(result.maxGap)} ms)`);
});
