import assert from 'node:assert/strict';
import {existsSync} from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import {createServer} from 'node:http';
import {createReadStream} from 'node:fs';
import {chromium,webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';

for (const engine of [chromium,webkit]) test(engine.name()+' foreground recovery replaces a silent LAN stream once, preserving the page',
  {skip:engine===webkit && process.platform!=='linux'}, async t => {
  const assets=path.join(root,'static');
  const snapshot={state_revision:1,playlist:[],remote_session_id:'fixture',session_users:['Singer']};
  let streams=0, reads=0, stalled=false, hangReads=false, cancelledReads=0, deliver;
  const server=createServer((request,response)=>{
    const url=new URL(request.url,'http://localhost');
    if(url.pathname.startsWith('/api/') && request.headers.cookie!=='bilikara_native=fixture'){
      response.writeHead(403).end(); return;
    }
    if(url.pathname==='/api/events'){
      streams++;
      response.writeHead(200,{'content-type':'text/event-stream'});
      response.flushHeaders();
      deliver=()=>response.write('event: state\ndata: '+JSON.stringify(snapshot)+'\n\n');
      if(!stalled) deliver();
    } else if(url.pathname.startsWith('/api/')){
      if(url.pathname==='/api/state') reads++;
      if(url.pathname==='/api/state' && hangReads){
        response.on('close',()=>{cancelledReads++;});
        return;
      }
      response.writeHead(200,{'content-type':'application/json'}).end(JSON.stringify({ok:true,
        data:url.pathname==='/api/remote-identity'?{registered:true,name:'Singer',session_id:'fixture'}:snapshot}));
    } else {
      const file=path.resolve(assets,'.'+url.pathname);
      if(!file.startsWith(assets+path.sep)||!existsSync(file)) return response.writeHead(404).end();
      if(url.pathname==='/remote.html') response.setHeader('Set-Cookie','bilikara_native=fixture; Path=/; HttpOnly; SameSite=Strict');
      response.setHeader('content-type',({'.html':'text/html','.css':'text/css','.js':'text/javascript'})[path.extname(file)]||'application/octet-stream');
      createReadStream(file).pipe(response);
    }
  });
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  t.after(()=>{server.closeAllConnections();server.close();});
  const browser=await engine.launch();
  t.after(()=>browser.close());
  const page=await browser.newPage({viewport:{width:360,height:740}});
  await page.goto('http://127.0.0.1:'+server.address().port+'/remote.html',{waitUntil:'domcontentloaded'});
  await page.waitForFunction(()=>state.eventStreamHealthy);
  await page.evaluate(()=>{window.originalDock=document.querySelector('#playback-dock');});
  if(engine===chromium){
    const cdp=await page.context().newCDPSession(page);
    await cdp.send('Page.setWebLifecycleState',{state:'frozen'});
    await new Promise(resolve=>setTimeout(resolve,700));
    await cdp.send('Page.setWebLifecycleState',{state:'active'});
  } else {
    await page.evaluate(()=>{
      Object.defineProperty(document,'hidden',{value:true,configurable:true});
      document.dispatchEvent(new Event('visibilitychange'));
      delete document.hidden;
    });
  }
  // Advance the frozen wall clock while keeping the server-side socket open.
  await page.clock.install({time:Date.now()+20_000});
  const before=reads;
  stalled=true;
  await page.evaluate(()=>{
    document.dispatchEvent(new Event('visibilitychange'));
    dispatchEvent(new Event('focus')); dispatchEvent(new Event('online')); document.dispatchEvent(new Event('resume'));
  });
  await page.waitForFunction(()=>!state.eventStreamHealthy,null,{timeout:3500});
  // The page gives the old stream up before its new requests reach this server.
  for(const deadline=Date.now()+3500;(streams<2||reads<before+1)&&Date.now()<deadline;)await new Promise(resolve=>setTimeout(resolve,10));
  assert.equal(streams,2);
  assert.equal(reads,before+1);
  deliver();
  await page.waitForFunction(()=>state.eventStreamHealthy);
  assert.deepEqual([streams,reads],[2,before+1],'one replacement, also after it has answered');
  assert.equal(await page.evaluate(()=>state.remoteIdentity.name==='Singer' && originalDock===document.querySelector('#playback-dock')),true);
  // Keep background timers running, as browsers may do before freezing a tab.
  const indicator = page.locator('#remote-connection-indicator');
  const connected = await indicator.getAttribute('data-connection-phase');
  hangReads = true;
  await page.evaluate(() => {
    Object.defineProperty(document,'hidden',{value:true,configurable:true});
    document.dispatchEvent(new Event('visibilitychange'));
    state.eventSource.dispatchEvent(new Event('error'));
  });
  for (const ms of [1500, 8100, 3000, 8100, engine === chromium ? 14500 : 34500]) {
    await page.clock.fastForward(ms);
    assert.equal(await indicator.getAttribute('data-connection-phase'), connected);
    assert.equal(await page.locator('#remote-issue-rescan').isVisible(), false);
    assert.equal(await page.locator('#remote-issue-reconnect').isVisible(), false);
  }
  // The last retry in the background can still be on its way to this server.
  await page.waitForFunction(()=>state.eventSource?.readyState!==0);
  const hiddenStreams = streams;
  const started = await page.evaluate(() => {
    delete document.hidden;
    document.dispatchEvent(new Event('visibilitychange'));
    dispatchEvent(new Event('focus'));
    return Date.now();
  });
  await page.waitForFunction(()=>state.foregroundProbe);
  await page.clock.fastForward(4001);
  await page.waitForFunction(()=>!state.foregroundProbe);
  await page.waitForFunction(()=>state.eventSource?.readyState===1);
  assert.equal(streams, hiddenStreams + 1);
  await page.clock.fastForward(7000);
  deliver();
  await page.waitForFunction(()=>state.eventStreamHealthy);
  assert.ok(await page.evaluate(started=>Date.now()-started<=12000, started));
  assert.equal(await indicator.getAttribute('data-connection-phase'), connected);
  // Now neither the snapshot body nor the new stream returns a frame.
  hangReads=true;
  await page.clock.fastForward(16000);
  await page.evaluate(()=>dispatchEvent(new Event('focus')));
  await page.waitForFunction(()=>state.foregroundProbe);
  await page.clock.fastForward(4001);
  await page.waitForFunction(()=>!state.foregroundProbe);
  assert.ok(cancelledReads>0);
  const silent=await page.evaluateHandle(()=>state.eventSource);
  await page.clock.fastForward(8001);
  assert.equal(await silent.evaluate(source=>source.readyState),2);
  // A visible failure deadline controls the message only. A later online
  // event must probe immediately, even though the first deadline is pending.
  const failureTimer = await page.evaluate(() => state.foregroundWindow);
  assert.ok(failureTimer);
  await page.evaluate(() => dispatchEvent(new Event('online')));
  await page.waitForFunction(()=>state.foregroundProbe);
  await page.clock.fastForward(4001);
  await page.waitForFunction(()=>!state.foregroundProbe);
  assert.equal(await page.evaluate(() => state.foregroundWindow), failureTimer);
  assert.equal(await page.locator('#remote-issue-rescan').isVisible(), false);
  await page.clock.fastForward(23000);
  const rescan=page.locator('#remote-issue-rescan');
  await rescan.waitFor({state:'visible'});
  for(const language of ['zh','en','ja']){
    await page.evaluate(language=>setLanguage(language),language);
    assert.equal(await rescan.innerText(),await page.evaluate(()=>t('remoteMode.rescan')));
    // The control opens the scan sheet (camera or photo), so its visible label is its name.
    assert.equal(await rescan.getAttribute('aria-label'),null);
    const toast=page.locator('#app-toast');
    assert.ok((await toast.innerText()).includes(await page.evaluate(()=>t('remote.resumeLanFailed'))));
    for(const node of [toast,rescan,page.locator('#remote-issue-reconnect')]){
      const box=await node.boundingBox();
      assert.ok(box && box.x>=0 && box.x+box.width<=360,language);
    }
  }
  // A LAN stream that recovers while the scan sheet is open wins: the sheet
  // closes without navigating and the page keeps its document.
  await rescan.click();
  const sheet=page.locator('#remote-rescan-dialog');
  await sheet.waitFor({state:'visible'});
  const url=page.url();
  hangReads=false; stalled=false;
  await page.evaluate(()=>dispatchEvent(new Event('online')));
  await page.waitForFunction(()=>state.eventStreamHealthy);
  await sheet.waitFor({state:'hidden'});
  assert.equal(page.url(),url);
  assert.equal(await page.evaluate(()=>originalDock===document.querySelector('#playback-dock')),true);
  assert.equal(await page.locator('#remote-issue-rescan').isVisible(),false);
});

test('Remote reconnect controls wait for a live LAN snapshot and fit a 360px menu', {timeout:45000}, async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:360,height:740}, serviceWorkers:'block'});
  const origin = 'http://remote.test';
  const assets = path.join(root, 'static');
  const snapshot = {state_revision:5, remote_session_id:'fixture', session_users:['Singer'], playlist:[]};
  let hostAvailable = true;
  await page.route('**/*', route => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    if (url.pathname.startsWith('/api/')) {
      if (!hostAvailable) return route.fulfill({status:503, json:{ok:false}});
      const data = url.pathname === '/api/remote-identity'
        ? {registered:true, name:'Singer', session_id:'fixture'} : snapshot;
      return route.fulfill({json:{ok:true, data}});
    }
    const asset = path.resolve(assets, '.' + (url.pathname === '/remote' ? '/remote.html' : url.pathname));
    return asset.startsWith(assets + path.sep) && existsSync(asset) ? route.fulfill({path:asset}) : route.abort();
  });
  await page.addInitScript(() => {
    window.streams = [];
    window.EventSource = class extends EventTarget {
      constructor() { super(); streams.push(this); this.readyState = 1; }
      close() { this.readyState = 2; }
    };
  });
  const emit = (type, data) => page.evaluate(([type,data]) => {
    streams[streams.length-1].dispatchEvent(new MessageEvent(type,{data:JSON.stringify(data)}));
  }, [type,data]);
  await page.goto(origin + '/remote');
  await page.waitForFunction(() => streams.length > 0);
  await emit('state',snapshot);
  const menu = page.locator('#remote-menu-reconnect');
  const issue = page.locator('#remote-issue-reconnect');
  await page.locator('#remote-menu-toggle').click();
  assert.equal(await menu.boundingBox(),null);
  assert.equal(await issue.boundingBox(),null);
  hostAvailable = false;
  await emit('error');
  await issue.waitFor({state:'visible'});
  await page.locator('#remote-menu-toggle').click();
  const hits = await issue.evaluate(button => {
    const toast = button.closest('.app-toast').getBoundingClientRect();
    const dock = document.getElementById('playback-dock');
    const bar = dock.getBoundingClientRect();
    const action = button.getBoundingClientRect();
    return {
      // The message leaves the song in the dock readable.
      gap:Math.round(bar.top - toast.bottom),
      playback:dock.contains(document.elementFromPoint(bar.left + bar.width/2,bar.top + bar.height/2)),
      reconnect:button.contains(document.elementFromPoint(action.x+action.width/2,action.y+action.height/2)),
    };
  });
  assert.deepEqual(hits,{gap:12, playback:true, reconnect:true});
  await page.locator('#remote-menu-toggle').click();
  for (const language of ['en','zh','ja']) {
    await page.evaluate(language => setLanguage(language), language);
    const label = await page.evaluate(() => t('remote.reconnect'));
    assert.notEqual(label,'remote.reconnect');
    for (const button of [issue,menu]) {
      assert.equal(await button.innerText(),label);
      const bounds = await button.boundingBox();
      assert.equal(bounds.height,32,language + ' ' + label);
      assert.ok(bounds.x >= 0 && bounds.x + bounds.width <= 360);
    }
  }
  const previous = await page.evaluate(() => streams.length);
  await menu.click();
  assert.equal(await page.evaluate(() => streams.length),previous+1);
  assert.equal(await page.evaluate(() => streams[streams.length-2].readyState),2);
  for (const button of [menu,issue]) {
    assert.equal(await button.getAttribute('aria-busy'),'true');
    assert.equal(await button.isDisabled(),true);
    assert.equal(await button.innerText(),await page.evaluate(() => t('remote.reconnecting')));
    await button.evaluate(node => node.click());
  }
  assert.equal(await page.evaluate(() => streams.length),previous+1);
  await emit('state',{...snapshot,state_revision:4});
  assert.equal(await menu.isDisabled(),true);
  await emit('error');
  await page.waitForFunction(() => !document.querySelector('#remote-issue-reconnect').disabled);
  await issue.click();
  await emit('state',snapshot);
  await issue.waitFor({state:'hidden'});
  assert.equal(await menu.getAttribute('aria-busy'),null);
  assert.equal(await menu.boundingBox(),null);
  assert.equal(await issue.boundingBox(),null);
});
