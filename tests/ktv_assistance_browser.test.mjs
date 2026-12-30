import {openCastMenu,openHostSettingControl} from './browser/host_tool_navigation.mjs';
// Real Rust Host, real browser DOM/QR reader, and authenticated real WebRTC.
// SDP routing and receiver XML are independent local fixtures, not TV/WeChat
// qualification. Browser-only iOS markers never qualify UIKit or physical Safari.
import assert from 'node:assert/strict';
import {test,before} from 'node:test';
import {createRequire} from 'node:module';
import {readFileSync,mkdirSync} from 'node:fs';
import path from 'node:path';
import {chromium,webkit} from 'playwright';
import {root} from './desktop_construction_support.mjs';
import {buildNativeAlpha,buildNativeHost} from './native_runtime_artifacts.mjs';
import {startHost,HttpClient,waitFor,roomQr,receiver,stream} from './ktv_assistance_support.mjs';
import {historySettled} from './remote_history_support.mjs';
const qrcode=createRequire(import.meta.url)('../static/qrcode-generator.js');
const read=name=>readFileSync(path.join(root,'static',name),'utf8');
let desktop=process.env.BILIKARA_TEST_NATIVE_HOST_BINARY,alpha;
before(async()=>{if(process.platform!=='linux')return;desktop||=await buildNativeHost();alpha=process.env.BILIKARA_TEST_NATIVE_ALPHA_BINARY||await buildNativeAlpha();},{timeout:300000});
const evidence=process.env.BILIKARA_KTV_EVIDENCE;
const roomState=async server=>(await server.api('/api/state')).cast_connection;
async function disconnect(server){
  await server.api('/api/cast/disconnect',{});
  return waitFor(async()=>{const s=await server.api('/api/state');return s.cast.phase==='idle'&&!s.cast.busy&&s.cast_connection;},'awaited receiver cleanup');
}
async function settleLayout(page,scope='#cast-modal'){
  await page.evaluate(async scope=>{
    await document.fonts.ready;
    const root=document.querySelector(scope);
    // WebKit can retain unresolved transitions inside collapsed details. Only
    // rendered targets in the surface under measurement can affect its bounds.
    const relevant=()=>document.getAnimations().filter(a=>{
      const target=a.effect?.target;
      return a.playState!=='finished'&&a.effect?.getTiming().iterations!==Infinity&&target&&root?.contains(target)
        &&target.checkVisibility?.({contentVisibilityAuto:true})!==false;
    });
    // An inherited color starts its own transition when its parent's has ended.
    for(let running=relevant();running.length;running=relevant()){
      await Promise.allSettled(running.map(a=>a.finished));
      await new Promise(resolve=>requestAnimationFrame(resolve));
    }
    await new Promise(resolve=>requestAnimationFrame(resolve));
  },scope);
}
async function shot(page,name,scope='#cast-modal'){if(evidence){
  await settleLayout(page,scope);
  mkdirSync(evidence,{recursive:true});await page.screenshot({path:path.join(evidence,name+'.png')});
}}
async function checkScannerGeometry(page) {
  await settleLayout(page);
  const g=await page.locator('#cast-modal').evaluate(modal=>{
    const card=modal.querySelector('.cast-card'),body=card.querySelector('.cast-body'),view=card.querySelector('.ktv-scan-view');
    const c=card.getBoundingClientRect(),b=body.getBoundingClientRect(),v=view.getBoundingClientRect(),h=card.querySelector('.selection-modal-head').getBoundingClientRect();
    const cs=getComputedStyle(card),ms=getComputedStyle(modal),vs=getComputedStyle(view),bs=getComputedStyle(body);
    const number=(style,key)=>parseFloat(style[key])||0;
    return {padding:['paddingTop','paddingRight','paddingBottom','paddingLeft'].map(k=>number(cs,k)),
      inner:number(vs,'borderTopLeftRadius'),
      axes:[b.left-c.left-number(cs,'borderLeftWidth')+number(bs,'paddingLeft'),c.right-b.right-number(cs,'borderRightWidth')+number(bs,'paddingRight')],
      gutter:number(bs,'paddingRight'),outer:cs.overflowY,
      scanWidth:v.width,bodyWidth:body.clientWidth-number(bs,'paddingLeft')-number(bs,'paddingRight'),headerGap:b.top-h.bottom,minHeight:number(vs,'minHeight'),height:v.height,
      overflow:bs.overflowY,top:c.top-number(ms,'paddingTop'),bottom:innerHeight-number(ms,'paddingBottom')-c.bottom,
      viewport:c.left>=0&&c.right<=innerWidth+1&&c.top>=0&&c.bottom<=innerHeight+1,
      targets:[...view.querySelectorAll('button')].filter(n=>n.getClientRects().length).map(n=>{const r=n.getBoundingClientRect();return [r.width,r.height];})};
  });
  assert.deepEqual(g.padding,[20,20,20,20],'IOS-09-04 shared content axis');
  assert.ok(g.axes.every(n=>Math.abs(n-20)<1),JSON.stringify(g));
  assert.equal(g.inner,14,'IOS-09-04 scanner retains its approved role radius independently of the dialog corners');
  assert.ok(Math.abs(g.scanWidth-g.bodyWidth)<1&&g.headerGap>=11&&g.height>=g.minHeight-1,JSON.stringify(g));
  assert.equal(g.outer,'hidden');assert.equal(g.gutter,10,'the lane of the scroll indicator');assert.equal(g.overflow,'auto');assert.equal(g.viewport,true);
  assert.ok(g.top>=-1&&g.bottom>=-1&&Math.abs(g.top-g.bottom)<2,'IOS-09-04 centers in the usable viewport after dock/safe-area/IME insets: '+JSON.stringify(g));
  assert.ok(g.targets.length&&g.targets.every(([w,h])=>w>=44&&h>=44),'scanner touch targets stay full size');
}
async function browserContext(t,engine,server,{host=false,ios=false,phone=false}={}){
  const browser=await engine.launch();t.after(()=>browser.close());const context=await browser.newContext({viewport:{width:host&&!phone?700:393,height:host&&!phone?700:844},hasTouch:true});
  if(host)await context.addCookies([...server.cookies].map(([name,value])=>({name,value,url:server.base})));
  await context.addInitScript(()=>{localStorage.setItem('bilikara.update.automatic','false');localStorage.setItem('bilikara.cast.view','scan');window.__ktvCameraCalls=0;if(navigator.mediaDevices?.getUserMedia){const get=navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);navigator.mediaDevices.getUserMedia=(...args)=>{__ktvCameraCalls++;return get(...args);};}});
  if(host&&phone&&!ios)await context.addInitScript(()=>{
    window.__unsafeDetectorCalls=0;
    window.BarcodeDetector=class{constructor(){window.__unsafeDetectorCalls++;throw Error('Unsafe embedded native QR provider');}};
  });
  await context.route('**/*',async route=>{
    const u=new URL(route.request().url());if(u.origin!==server.base)return route.abort();
    if(ios&&u.pathname==='/'){const response=await route.fetch();return route.fulfill({response,body:(await response.text()).replace('data-host-platform="android"','data-host-platform="ios"')});}
    return route.continue();
  });return context;
}
for(const engine of [chromium,webkit])for(const platform of ['desktop','android','ios'])test(`${engine.name()} ${platform} Host shows supported scan routes and admits approved LAN invitations`,{skip:process.platform!=='linux',timeout:90000},async t=>{
  const {server}=await startHost(t,platform==='desktop'?desktop:alpha,platform!=='desktop');
  const context=await browserContext(t,engine,server,{host:true,ios:platform==='ios',phone:platform!=='desktop'}),host=await context.newPage(),errors=[];
  const assistanceReads=[];host.on('request',r=>{if(new URL(r.url()).pathname==='/api/ktv/host')assistanceReads.push(r.method());});
  host.on('pageerror',e=>errors.push(e.message));await host.goto(server.base);await host.waitForFunction(()=>state.hasValidStateResponse&&window.BilikaraCast);
  await openCastMenu(host);
  if(platform==='desktop'){
    await settleLayout(host,'#host-workspace-region');
  }else await host.setViewportSize({width:320,height:844});
  const toolStyle=node=>{const s=getComputedStyle(node);return [s.height,s.minHeight,s.fontSize,s.fontWeight,s.borderRadius,s.paddingLeft,s.paddingRight,s.backgroundColor,s.color];};
  for(const [language,theme] of [['zh','light'],['en','dark'],['ja','blue']]){
    await host.evaluate(({language,theme})=>{setLanguage(language);applyTheme(theme);},{language,theme});
    await settleLayout(host,'#cast-settings');
    const scan=await host.locator('#cast-open').evaluate(toolStyle);
    await openHostSettingControl(host,'diagnostic-copy-button');
    await host.locator('#diagnostic-copy-button').scrollIntoViewIfNeeded();
    const reference=await host.locator('#diagnostic-copy-button').evaluate(toolStyle);
    await openCastMenu(host);
    const styles={scan,reference};
    // Pills keep 32px visuals everywhere; touch input extends the
    // target to 44px without changing the shape.
    assert.deepEqual(styles.scan.slice(2),styles.reference.slice(2),'Scan entry reuses the settings-tool type, shape and palette');
    assert.deepEqual(styles.reference.slice(0,2),['32px','32px'],'Settings maintenance tool height');
    assert.deepEqual(styles.scan.slice(0,7),['32px','32px','12px','700','999px','12px','12px']);
    const size=await host.locator('.cast-scan-tool').boundingBox();// CI-1 diagnostics: when the 44 px hit area is not met, report what was measured (count, computed box, transforms,
    // workspace transition classes and running animations). The assertion itself is unchanged.
    const scanDiag=size.height>=44?null:await host.evaluate(()=>{const nodes=[...document.querySelectorAll('.cast-scan-tool')];const n=nodes[0];const cs=getComputedStyle(n);const chain=[];for(let a=n;a;a=a.parentElement){const t=getComputedStyle(a).transform;if(t&&t!=='none')chain.push((a.id||a.className||a.tagName)+':'+t);}const fragment=document.querySelector('.host-workspace-fragment');return {count:nodes.length,display:cs.display,minHeight:cs.minHeight,height:cs.height,transform:cs.transform,rect:n.getBoundingClientRect().toJSON(),chain,fragment:fragment&&fragment.className,animations:document.getAnimations().map(a=>(a.animationName||a.transitionProperty||'anim')+'@'+((a.effect&&a.effect.target&&(a.effect.target.id||a.effect.target.className))||'')).slice(0,12),settingsHidden:document.getElementById('cast-settings')?.hidden};});
    assert.ok(size.height>=44,`scan tool ${JSON.stringify(size)} ${JSON.stringify(scanDiag)}`);
    if(await host.evaluate(()=>matchMedia('(pointer:coarse)').matches))assert.equal(await host.locator('#cast-open').evaluate(n=>getComputedStyle(n,'::after').height),'44px','theme borders must not shrink the hit region');
    {
      // Heading and action share the panel's inset, as the external screen's switch does.
      const geometry=await host.locator('#cast-settings').evaluate(section=>{
        const box=selector=>section.querySelector(selector).getBoundingClientRect(),panel=section.closest('#presentation-settings-panel').getBoundingClientRect();
        const icon=box('.presentation-output-icon'),title=box('#cast-title'),scan=box('#cast-open'),own=box('.cache-preview-switch'),external=section.parentElement.querySelector('#presentation-output-button').getBoundingClientRect();
        return {left:icon.left-panel.left,right:panel.right-own.right,external:external.right-own.right,separate:title.right<=scan.left&&scan.right<own.left,level:scan.top+scan.height/2-icon.top-icon.height/2};
      });
      assert.ok(Math.abs(geometry.left-geometry.right)<=1&&Math.abs(geometry.level)<=1&&Math.abs(geometry.external)<=1&&geometry.separate,JSON.stringify(geometry));
    }
  }
  await host.evaluate(()=>{setLanguage('zh');applyTheme('light');});
  await host.locator('#cast-settings').scrollIntoViewIfNeeded();
  await shot(host,`settings-pill-${platform}-${engine.name()}`,'#cast-settings');
  const pill=await host.locator('#cast-open').boundingBox();
  await host.touchscreen.tap(pill.x+pill.width/2,platform==='desktop'?pill.y-4:pill.y+pill.height/2);
  await host.locator(platform==='desktop'?'#ktv-host-empty':'#ktv-host-local-scan').waitFor({state:'visible'});
  assert.equal(await host.title(),'bilikara host');assert.equal(new URL(host.url()).origin,server.base);assert.equal(await host.locator('.app-shell').isVisible(),true);
  assert.equal(await host.locator('#ktv-host-local-scan').isVisible(),platform!=='desktop');
  assert.equal(await host.locator('#cast-url,#cast-camera,#cast-import,#cast-authorize').count(),0,'retired legacy acquisition is not reintroduced');
  assert.equal(await host.locator('.cast-remote-guide').count(),0);assert.equal(await host.locator('#presentation-settings-panel').isVisible(),false,'the dialog takes the place of the menu');
  assert.equal(await host.locator('#cast-dialog-title').textContent(),await host.evaluate(()=>t('cast.title')));
  assert.equal(await host.locator('#cast-view-scan').getAttribute('aria-selected'),'true','Scan opens the scan view');assert.equal(await host.locator('#cast-device-list').isVisible(),false);
  assert.deepEqual(assistanceReads,platform==='desktop'?['GET']:[]);
  await host.locator('#cast-dialog-help').click();await host.locator('#cast-dialog-info').waitFor({state:'visible'});
  if(platform!=='desktop')assert.doesNotMatch(await host.locator('#cast-dialog-acquisition-help').innerText(),/Remote|招待|邀请/);
  await host.keyboard.press('Escape');assert.equal(await host.locator('#cast-modal').isVisible(),true);
  const client=new HttpClient(server.base);await client.request('/remote');await client.api('/api/remote-identity/register',{name:'Phone'});
  const rc=await browserContext(t,engine,server);await rc.addCookies([...client.cookies].map(([name,value])=>({name,value,url:server.base})));
  const remote=await rc.newPage();remote.on('pageerror',e=>errors.push(e.message));await remote.goto(server.base+'/remote');await remote.waitForFunction(()=>state.data&&state.eventSource&&window.BilikaraKtvRemote);
  if(platform==='desktop'){
    await host.locator('#ktv-host-devices button').waitFor();assert.match(await host.locator('#ktv-host-devices button').innerText(),/^Phone · (?:Local connection|本地连接|ローカル接続) · (?:Request help|请求协助|依頼)$/);
    assert.equal(await host.locator('#ktv-host-devices button').isDisabled(),false);assert.equal(await host.locator('#ktv-host-empty').isVisible(),false);
  }else{
    assert.equal(await host.locator('#ktv-host-devices').isVisible(),false);
    assert.equal(await host.locator('#ktv-host-devices button').count(),0);
    assert.equal(await host.locator('#ktv-host-empty').isVisible(),false);
    assert.equal(await host.locator('#ktv-host-pair').isVisible(),false);
  }
  await shot(host,`chooser-lan-${platform}-${engine.name()}`);
  if(platform==='android')assert.equal(await host.evaluate(()=>__unsafeDetectorCalls),0,'Android startup never enters an optional JNI barcode provider');
  // An EventSource object on Remote is not the Host's registration receipt.
  const oldConnection=await waitFor(async()=>{
    const devices=(await server.api('/api/ktv/host')).devices;
    return devices.length===1&&devices[0].connection_id;
  },'the isolated Remote connection registered with the authoritative Host');
  if(platform==='desktop')await host.locator('#ktv-host-devices button').click();
  else await server.api('/api/ktv/host',{operation:'invite',connection_id:oldConnection});
  await remote.locator('#ktv-invitation').waitFor({state:'visible'});
  assert.equal(await remote.evaluate(()=>__ktvCameraCalls),0);
  await remote.locator('#ktv-accept').click();await remote.locator('#ktv-scanner').waitFor({state:'visible'});
  if(platform!=='desktop'){
    const radius=n=>getComputedStyle(n).borderTopLeftRadius;
    assert.deepEqual(await Promise.all([host.locator('#ktv-host-scan-view').evaluate(radius),remote.locator('#ktv-scan-view').evaluate(radius)]),['14px','14px'],'IOS-09-04 Host and Remote share the approved scanner radius');
  }
  assert.equal(await remote.evaluate(()=>__ktvCameraCalls),0,'an invitation/acceptance never starts the camera');
  assert.equal(await remote.locator('#ktv-session-status').isVisible(),false,'Host invitations need no redundant approval status');
  await remote.locator('#ktv-cancel-session').click();await remote.locator('#ktv-remote-modal').waitFor({state:'hidden'});
  await remote.evaluate(()=>{window.__returnNode=document.querySelector('#remote-menu-toggle');});
  await remote.evaluate(()=>window.dispatchEvent(new PageTransitionEvent('pagehide',{persisted:true})));
  await remote.evaluate(()=>window.dispatchEvent(new PageTransitionEvent('pageshow',{persisted:true})));
  await waitFor(async()=>(await server.api('/api/ktv/host')).devices.some(d=>d.connection_id===oldConnection),'valid LAN SSE survives a cached page return');
  assert.equal(await remote.evaluate(()=>window.__returnNode===document.querySelector('#remote-menu-toggle')),true);
  for(const language of['zh','en','ja']){
    await remote.evaluate(l=>setLanguage(l),language);await remote.setViewportSize({width:320,height:740});
    await remote.locator('#remote-menu-toggle').click();await remote.locator('#ktv-menu-toggle').click();
    assert.deepEqual(await remote.locator('#remote-menu-panel .remote-menu-section-toggle').evaluateAll(nodes=>nodes.map(n=>n.id)),['remote-qr-toggle','ktv-menu-toggle','remote-settings-toggle']);
    assert.equal(await remote.locator('#ktv-menu-scan').isDisabled(),false);assert.doesNotMatch(await remote.locator('#ktv-menu-guidance').textContent(),/HTTPS/);
    assert.equal(await remote.locator('#remote-menu-panel').evaluate(n=>n.scrollWidth<=n.clientWidth+1),true);
    await remote.keyboard.press('Escape');assert.equal(await remote.locator('#remote-menu-toggle').evaluate(n=>n===document.activeElement),true);
  }
  for(const size of[{width:393,height:844},{width:844,height:393}]){
    await remote.setViewportSize(size);await remote.locator('#remote-menu-toggle').click();await remote.locator('#ktv-menu-toggle').click();
    assert.equal(await remote.locator('#remote-menu-panel').evaluate(n=>{const r=n.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth+1&&r.top>=0&&r.bottom<=innerHeight+1&&n.scrollWidth<=n.clientWidth+1;}),true);
    await shot(remote,`menu-${size.width}-${platform}-${engine.name()}`,'#remote-menu-panel');await remote.keyboard.press('Escape');
  }
  await host.locator('#cast-close').click();assert.equal(await host.locator('#cast-open').evaluate(n=>n===document.activeElement),true);
  if(platform==='desktop'){
    await rc.close();
    await waitFor(async()=>(await server.api('/api/ktv/host')).devices.length===0,'the last Remote left');
    await host.locator('#cast-open').click();await host.locator('#ktv-host-pair').click();await host.locator('#cast-modal').waitFor({state:'hidden'});assert.equal(await host.locator('#cast-modal').isVisible(),false);
    assert.equal(await host.locator('#remote-mini-control').evaluate(n=>n?.classList.contains('is-qr-pinned')),true,'pairing uses the existing Host phone access menu');
  }
  assert.deepEqual(errors,[]);
});

for(const engine of [chromium,webkit])for(const platform of ['android','ios'])test(`${engine.name()} ${platform} Host scans local QR images without a Remote and retains official authorization checks`,
  {skip:process.platform!=='linux',timeout:90000},async t=>{
    const {server}=await startHost(t,alpha,true),tv=await receiver(t);
    const context=await browserContext(t,engine,server,{host:true,ios:platform==='ios',phone:true});
    const host=await context.newPage(),errors=[];host.on('pageerror',e=>errors.push(e.message));
    let pickerCalls=0;host.on('filechooser',async chooser=>{pickerCalls++;await chooser.setFiles([]);});
    await host.goto(server.base);await host.waitForFunction(()=>state.hasValidStateResponse&&window.BilikaraCast);
    await host.evaluate(()=>setLanguage('zh'));
    const live=await host.evaluate(track=>{
      if(!isSecureContext||typeof navigator.mediaDevices?.getUserMedia!=='function')return false;
      if(track)navigator.mediaDevices.getUserMedia=async()=>{__ktvCameraCalls++;throw new DOMException('denied','NotAllowedError');};
      return true;
    },engine===chromium);
    await openCastMenu(host);await host.locator('#cast-open').click();
    await host.waitForFunction(()=>!document.querySelector('#cast-close').disabled);
    assert.equal(await host.locator('#ktv-host-local-scan').isVisible(),true);
    assert.equal(await host.locator('#ktv-host-photo,#ktv-host-photo-input').count(),0);
    assert.equal(await host.locator('#ktv-host-local-scan > .cast-assistance-actions').count(),0);
    assert.equal(await host.locator('#ktv-host-scan-view #ktv-host-import').getAttribute('aria-label'),'导入图片');
    assert.equal(await host.locator('#cast-remove').isVisible(),false,'no orphan footer');
    assert.equal(await host.locator('#cast-settings [aria-describedby="cast-info"]').count(),1);
    assert.equal(await host.locator('#cast-settings .media-output-help:not(.media-output-mode-help)').count(),0);
    for(const size of [{width:393,height:844},{width:393,height:520},{width:844,height:393},{width:1024,height:768}]){
      await host.setViewportSize(size);await checkScannerGeometry(host);
    }
    await host.setViewportSize({width:393,height:844});
    if(live){
      // Observe WebKit's actual native denial, without relying on a replaced
      // WebIDL method surviving between browser tasks. Chromium also counts calls.
      await host.locator('#cast-error:not([hidden])').waitFor();
      assert.equal(await host.locator('#cast-error').innerText(),await host.evaluate(()=>t('ktv.error.camera_permission')));
      await checkScannerGeometry(host);
      assert.equal(pickerCalls,0);
      if(engine===chromium)assert.equal(await host.evaluate(()=>__ktvCameraCalls),1,'the outer Scan button opens the camera directly');
    }else assert.equal(pickerCalls,1,'the outer Scan button opens the system picker without live camera');
    await host.mouse.click(2,2);await host.locator('#cast-modal').waitFor({state:'hidden'});
    await host.locator('#cast-open').click();await host.waitForFunction(()=>!document.querySelector('#cast-close').disabled);
    await host.locator('#ktv-host-capture').click();if(live)await host.locator('#cast-error:not([hidden])').waitFor();else assert.ok(pickerCalls>=2);
    assert.equal(await host.locator('#ktv-host-import').isEnabled(),true,'permission denial retains image fallback');
    const image=raw=>{const code=qrcode(0,'M');code.addData(raw);code.make();return{name:'device.svg',mimeType:'image/svg+xml',buffer:Buffer.from(code.createSvgTag({cellSize:4,margin:24,scalable:false}))};};
    let release,entered;
    const held=new Promise(resolve=>{entered=resolve;}),gate=new Promise(resolve=>{release=resolve;});
    const hold=async route=>{const response=await route.fetch();entered();await gate;await route.fulfill({response});};
    await host.route('**/api/purek/prepare',hold);
    await host.locator('#ktv-host-image-input').setInputFiles(image(roomQr(tv.base)));await held;
    await host.mouse.click(2,2);
    assert.equal(await host.locator('#cast-modal').isVisible(),true,'outside click cannot discard an in-flight prepare');
    assert.equal(await host.locator('#cast-close').isDisabled(),true);
    release();await host.locator('#ktv-host-authorization:not([hidden])').waitFor();await host.unroute('**/api/purek/prepare',hold);
    assert.equal(await host.locator('#ktv-host-authorization-url').inputValue(),roomQr(tv.base));
    assert.equal((await roomState(server)).connected,false,'decoding is not authorization');
    tv.state.deny=true;await host.locator('#cast-submit').click();await host.locator('#cast-error:not([hidden])').waitFor();
    assert.equal((await roomState(server)).connected,false,'official authorization denial cannot be bypassed');
    tv.state.deny=false;await host.locator('#cast-submit').click();await waitFor(async()=>(await roomState(server)).connected,'authorized fixture connected');
    await host.waitForFunction(()=>document.querySelector('#ktv-host-authorization-url').value==='');
    assert.equal(await host.locator('#cast-open').textContent(),await host.evaluate(()=>t('cast.menuManage')));
    assert.equal(await host.locator('#cast-device-list').isVisible(),true,'a connected device is managed in the list');
    assert.equal(await host.locator('#cast-view-scan').isEnabled(),true,'connected device management retains the universal scanner');
    await host.locator('#cast-close').click();
    await host.locator('#cast-open').click();
    assert.equal(await host.locator('#cast-modal').isVisible(),true,'mobile management stays separate from the output switch');
    assert.equal(await host.locator('#cast-submit').isVisible(),false,'a listed device disconnects from its own row');
    await host.locator('#cast-modal [data-cast-connect]').click();
    // A manual disconnect revokes receiver registration but retains the room
    // already authorized by this Host for an explicit reconnect. Wait for the
    // authoritative terminal state, not the intermediate disconnected frame.
    const retainedRoom=await waitFor(async()=>{
      const s=await server.api('/api/state');
      return s.cast.phase==='idle'&&!s.cast.busy&&!s.cast_connection.connected&&s.cast_connection;
    },'Host management disconnect released the receiver');
    assert.equal(retainedRoom.room_name,'Fixture room','disconnect keeps the Host-authorized room');
    assert.equal(retainedRoom.connection_type,'purek');
    assert.equal(tv.state.authorized,false,'the receiver registration is revoked before disconnect settles');
    await host.locator('#cast-close').click();
    await host.locator('#cast-open').click();await host.waitForFunction(()=>!document.querySelector('#cast-close').disabled);
    await host.waitForFunction(()=>state.data.cast.phase==='idle'&&!state.data.cast.busy&&!state.data.cast_connection.connected
      &&document.querySelector('#cast-open').textContent===t('cast.menuManage'));
    assert.equal(await host.locator('#cast-dialog-title').textContent(),await host.evaluate(()=>t('cast.manage')));
    assert.equal(await host.locator('#ktv-host-local-scan').isVisible(),false);
    await host.locator('#cast-view-scan').click();
    assert.equal(await host.locator('#ktv-host-local-scan').isVisible(),true,'retained-room management still admits a new scan');
    const authorizations=tv.state.actions.filter(a=>a==='SetDeviceAuthorization').length;
    const unexpectedPrepares=[];
    host.on('request',request=>{if(new URL(request.url()).pathname==='/api/purek/prepare')unexpectedPrepares.push(request.url());});
    await host.locator('#ktv-host-image-input').setInputFiles(image(tv.description));
    await host.locator('#ktv-host-qr-open').waitFor();
    assert.deepEqual(unexpectedPrepares,[],'ordinary web links are never sent to receiver preparation');
    assert.equal(await host.locator('#ktv-host-authorization').isVisible(),false);
    await host.locator('#cast-dlna-entry summary').click();
    await host.locator('#cast-dlna-url').fill(tv.description);
    await host.locator('#cast-dlna-connect').click();
    await waitFor(async()=>(await roomState(server)).connected,'explicit manual DLNA fixture connected');
    assert.equal(tv.state.actions.filter(a=>a==='SetDeviceAuthorization').length,authorizations,'DLNA does not perform Pure K registration');
    const lan=new HttpClient(server.base);await lan.request('/remote');
    assert.equal((await lan.request('/api/purek/prepare',{url:roomQr(tv.base)})).status,403);
    await shot(host,`local-host-scan-${platform}-${engine.name()}`);
    if(platform==='android')assert.equal(await host.evaluate(()=>__unsafeDetectorCalls),0,'Real image acquisition uses the bundled decoder without entering native JNI');
    assert.deepEqual(errors,[]);
  });

// Messages actually handed to RTCDataChannel.send: each raw __chunk frame as
// sent (so a transfer abandoned before its last chunk is still inspected) and
// every message with its chunks reassembled (a marker may straddle two).
async function channelMessages(page){
  const frames=await page.evaluate(()=>window.__channelFrames.slice());
  const messages=[],chunks=new Map();
  for(const {label,data}of frames){
    const frame=JSON.parse(data);
    if(frame?.type!=='__chunk'){messages.push({label,message:frame,text:data});continue;}
    messages.push({label,message:{type:'__chunk'},text:data});
    const parts=chunks.get(frame.transfer_id)||[];parts[frame.index]=frame.data;chunks.set(frame.transfer_id,parts);
    if(parts.filter(part=>part!==undefined).length===frame.total){const text=parts.join('');messages.push({label,message:JSON.parse(text),text});}
  }
  return messages;
}
test('actual authenticated encrypted DataChannels carry local QR results, never photos or signaling credentials', {skip:process.platform!=='linux'&&!(process.platform==='win32'&&desktop),timeout:360000},async t=>{
  const {server}=await startHost(t,desktop),tv=await receiver(t);
  let releaseHostRead;
  const browser=await chromium.launch({args:['--use-fake-device-for-media-stream','--use-fake-ui-for-media-stream']});t.after(async()=>{releaseHostRead?.();for(const context of browser.contexts())for(const page of context.pages())await page.unrouteAll({behavior:'ignoreErrors'});await browser.close();});
  const hc=await browser.newContext({viewport:{width:700,height:700}}),rc=await browser.newContext({viewport:{width:393,height:844},hasTouch:true});
  await hc.addCookies([...server.cookies].map(([name,value])=>({name,value,url:server.base})));
  const errors=[],wire=[],httpBodies=[];
  for(const [context,host]of[[hc,true],[rc,false]]){
    await context.addInitScript(()=>{localStorage.setItem('bilikara.update.automatic','false');localStorage.setItem('bilikara.cast.view','scan');});
    // Observe every frame either side actually sends over any DataChannel.
    await context.addInitScript(()=>{window.__channelFrames=[];const send=RTCDataChannel.prototype.send;
      RTCDataChannel.prototype.send=function(data){window.__channelFrames.push({label:this.label,data:String(data)});return send.call(this,data);};});
    await context.route('**/*',async route=>{
      const u=new URL(route.request().url());if(u.origin!==server.base){if(route.request().method()==='DELETE')return route.fulfill({status:204});return route.abort();}
      if(host&&u.pathname==='/internet-remote-host.js')return route.fulfill({contentType:'text/javascript',body:read('internet-remote-host.js').replace(/\}\)\(\);\s*$/,'window.__ktvHost={state,peers,createPeer,publishState};})();')});
      if(!host&&u.pathname==='/remote-transport-client.js')return route.fulfill({contentType:'text/javascript',body:read('remote-transport-client.js').replace(/\}\)\(globalThis\);\s*$/,'global.__ktvPeer={state,peerId,acceptOffer,request,resetPeer};})(globalThis);')});
      if(!host&&route.request().postData())httpBodies.push(route.request().postData());
      return route.continue();
    });
  }
  const host=await hc.newPage(),remote=await rc.newPage();for(const page of[host,remote])page.on('pageerror',e=>errors.push(e.message));
  await host.goto(server.base);await host.waitForFunction(()=>state.hasValidStateResponse&&window.__ktvHost);
  await host.evaluate(()=>{window.__ktvOriginalMedia=[...document.querySelectorAll('audio,video')];});
  await rc.request.get(server.base+'/remote');
  await rc.addInitScript(()=>{Object.defineProperty(window,'BarcodeDetector',{configurable:true,value:undefined});});
  await remote.goto(server.base+'/remote#room='+'R'.repeat(27)+'&join='+'J'.repeat(43));await remote.waitForFunction(()=>window.__ktvPeer&&window.BilikaraKtvRemote);
  const pagesByPeer=new Map(),peerByPage=new Map(),signalBound=new Set();
  await host.exposeFunction('ktvSignal',async m=>{wire.push(m);const page=pagesByPeer.get(m.to);assert.ok(page,'exact SDP target');if(m.type==='offer')await page.evaluate(sdp=>__ktvPeer.acceptOffer(sdp),m.payload);if(m.type==='candidate')await page.evaluate(ice=>__ktvPeer.state.ice.addCandidate(ice),m.payload);});
  await host.evaluate(()=>{BilikaraInternetTransport.iceConfiguration={iceServers:[]};Object.assign(__ktvHost.state,{mode:'internet',stopped:false,roomId:'R'.repeat(27),hostToken:'H'.repeat(43),password:'fixture-password',socket:{readyState:1,close(){},send:wire=>void ktvSignal(JSON.parse(wire))}});});
  async function connect(page){
    const id=await page.evaluate(()=>__ktvPeer.peerId);pagesByPeer.set(id,page);peerByPage.set(page,id);
    if(!signalBound.has(page)){await page.exposeFunction('ktvSignal',async m=>{wire.push(m);const id=peerByPage.get(page);if(m.type==='answer')await host.evaluate(({id,payload})=>__ktvHost.peers.get(id).ice.setRemoteDescription(payload),{id,payload:m.payload});if(m.type==='candidate')await host.evaluate(({id,payload})=>__ktvHost.peers.get(id).ice.addCandidate(payload),{id,payload:m.payload});});signalBound.add(page);}
    await page.evaluate(()=>{BilikaraInternetTransport.iceConfiguration={iceServers:[]};Object.assign(__ktvPeer.state,{identity:'RTC phone',password:'fixture-password',socket:{readyState:1,close(){},send:wire=>void ktvSignal(JSON.parse(wire))}});});
    await host.evaluate(id=>__ktvHost.createPeer(id),id);
    try{await page.waitForFunction(()=>__ktvPeer.state.sessionReady&&state.data);}
    catch(error){
      // CI transport failures need stage/enum evidence, never SDP, ICE
      // addresses, room credentials or the authorization URL.
      const remoteStatus=await page.evaluate(()=>({ready:__ktvPeer.state.sessionReady,
        diagnostic:__ktvPeer.state.diagnostic?.snapshot(),last:__ktvPeer.state.lastDiagnostic}));
      const hostStatus=await host.evaluate(id=>{const peer=__ktvHost.peers.get(id);return{exists:!!peer,
        authorized:peer?.authorized,diagnostic:peer?.diagnostic.snapshot()};},id);
      throw new Error('Encrypted DataChannel handshake failed: '+JSON.stringify({remoteStatus,hostStatus,signals:wire.slice(-12).map(m=>m.type)}),{cause:error});
    }
    assert.equal(await page.evaluate(()=>__ktvPeer.state.peer.connectionState),'connected');return id;
  }
  const firstId=await connect(remote);
  const currentPresence=()=>remote.evaluate(async()=>{
    const response=await fetch('/api/ktv/remote',{method:'POST',body:JSON.stringify({request:{operation:'ktv.status.get'}})});
    return (await response.json()).data;
  });
  const idle=await currentPresence();assert.equal(idle.session,null);
  const oldEpoch=await remote.evaluate(()=>__ktvPeer.state.epoch);
  const conflicts=[];
  const observe=response=>{if(response.status()>=400)conflicts.push([new URL(response.url()).pathname,response.status()]);};
  host.on('response',observe);
  await remote.evaluate(()=>__ktvPeer.resetPeer());
  await connect(remote);
  const fresh=await currentPresence();
  host.off('response',observe);
  assert.notEqual(await remote.evaluate(()=>__ktvPeer.state.epoch),oldEpoch);
  assert.notEqual(fresh.connection_id,idle.connection_id);assert.equal(fresh.session,null);
  assert.deepEqual(conflicts,[],'an idle reconnect should bind without an HTTP conflict');
  const other=await rc.newPage();other.on('pageerror',e=>errors.push(e.message));
  await other.goto(remote.url());await other.waitForFunction(()=>window.__ktvPeer&&window.BilikaraKtvRemote);const otherId=await connect(other);
  assert.notEqual(firstId,otherId,'two same-origin tabs must not share the old localStorage endpoint');
  await remote.evaluate(()=>{
    window.__ktvRealFetch=window.fetch;let release;const gate=new Promise(resolve=>{release=resolve;});window.__releaseKtvReply=release;
    window.fetch=async(...args)=>{const response=await __ktvRealFetch(...args);let operation;try{operation=JSON.parse(args[1]?.body||'{}').request?.operation;}catch{}
      if(operation==='ktv.scan.request'){window.__ktvReplyHeld=true;await gate;}return response;};
  });
  await remote.locator('#remote-menu-toggle').click();await remote.locator('#ktv-menu-toggle').click();await remote.locator('#ktv-menu-scan').click();
  await remote.waitForFunction(()=>window.__ktvReplyHeld);assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),false);
  await remote.evaluate(()=>{
    // Authentication and the KTV identity/capability projection are separate
    // messages. Delay only actual capable frames to verify both phases.
    const ktv=BilikaraKtvRemote,held=[];window.__heldKtvPresence=held;
    window.BilikaraKtvRemote={...ktv,presence(next){if(next.capabilities?.scan===true)held.push(next);else ktv.presence(next);}};
    window.__releaseKtvPresence=()=>{window.BilikaraKtvRemote=ktv;for(const next of held.splice(0))ktv.presence(next);};
    __ktvPeer.resetPeer();
  });
  assert.equal(await remote.locator('#ktv-menu-scan').getAttribute('aria-busy'),null,'disconnect clears the pending action before reconnecting');
  await connect(remote);
  await remote.waitForFunction(()=>__heldKtvPresence.length>0);
  assert.equal(await remote.locator('#ktv-menu-scan').isEnabled(),false,'a live connection must not bypass pending identity capabilities');
  assert.equal(await remote.locator('#ktv-menu-scan').getAttribute('aria-busy'),null);
  await remote.evaluate(()=>__releaseKtvPresence());
  await remote.waitForFunction(()=>document.querySelector('#ktv-room-status').textContent.includes(t('ktv.internet'))&&!document.querySelector('#ktv-menu-scan').disabled);
  assert.equal(await remote.locator('#ktv-menu-scan').isEnabled(),true,'disconnect before the dialog opens must release its busy guard');
  assert.equal(await remote.locator('#ktv-menu-scan').getAttribute('aria-busy'),null);
  await remote.evaluate(async()=>{__releaseKtvReply();await new Promise(requestAnimationFrame);await new Promise(requestAnimationFrame);window.fetch=__ktvRealFetch;});
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),false,'a retired request reply cannot reopen the replacement connection dialog');
  const resumedPending=await server.api('/api/ktv/host');
  assert.equal(resumedPending.session.status,'approval_pending');
  await server.api('/api/ktv/host',{operation:'cancel',request_id:resumedPending.session.request_id,host_epoch:resumedPending.host_epoch});
  if(await remote.locator('#remote-menu-panel').isVisible())await remote.keyboard.press('Escape');
  if(await host.locator('#cast-modal').isVisible()){await host.locator('#cast-close').click();await host.locator('#cast-modal').waitFor({state:'hidden'});}
  const privateEvents=await server.api('/api/ktv/internet-events'),target=privateEvents.find(e=>e.peer_id===otherId).data;
  assert.equal((await server.api('/api/ktv/host')).devices.filter(d=>d.transport==='internet'&&d.name==='RTC phone').length,2);
  await other.evaluate(()=>openRemoteIdentityRename());await other.locator('#remote-identity-input').focus();
  await server.api('/api/ktv/host',{operation:'invite',connection_id:target.connection_id});await other.locator('#ktv-invitation:not([hidden])').waitFor();
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),false,'another same-name Internet tab receives no invitation');
  await other.locator('#ktv-remote-close').focus();await other.keyboard.press('Shift+Tab');
  assert.equal(await other.locator('#ktv-remote-modal .remote-info-button').evaluate(n=>n===document.activeElement),true);
  await other.keyboard.press('Shift+Tab');assert.equal(await other.locator('#ktv-accept').evaluate(n=>n===document.activeElement),true,'the older identity modal cannot steal the top dialog focus trap');
  await other.locator('#ktv-decline').click();await waitFor(async()=>(await server.api('/api/ktv/host')).session.status==='declined','targeted Internet decline');
  assert.equal(await other.locator('#remote-identity-input').evaluate(n=>n===document.activeElement),true);await other.locator('#remote-identity-cancel').click();
  await server.api('/api/ktv/host',{operation:'invite',connection_id:target.connection_id});await other.locator('#ktv-invitation:not([hidden])').waitFor();
  await other.locator('#ktv-remote-close').click();await waitFor(async()=>(await server.api('/api/ktv/host')).session.status==='declined','closing an invitation explicitly declines it');
  await server.api('/api/ktv/host',{operation:'invite',connection_id:target.connection_id});await other.locator('#ktv-invitation:not([hidden])').waitFor();
  await other.locator('#ktv-accept').click();await other.locator('#ktv-scanner:not([hidden])').waitFor();assert.equal(await other.locator('#ktv-camera-preview').evaluate(n=>n.srcObject),null,'accept opens the shared scanner without automatically activating the camera');
  const acceptedInvite=await server.api('/api/ktv/host');
  await other.evaluate(()=>{
    window.__ktvMessages=[];const report=setFormMessage;
    setFormMessage=(text,...args)=>{__ktvMessages.push(text);return report(text,...args);};
    __ktvPeer.resetPeer();
  });
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.remote_presence==='away','accepted invite is away');
  await server.api('/api/ktv/host',{operation:'cancel',request_id:acceptedInvite.session.request_id,host_epoch:acceptedInvite.host_epoch});
  await connect(other);
  await other.waitForFunction(()=>__ktvMessages.includes(t('ktv.error.host_cancelled')));
  assert.equal(await other.evaluate(()=>__ktvMessages.includes(t('ktv.error.away_expired'))),false);
  assert.equal(await remote.title(),'bilikara remote');
  // A GET captured before the Remote request must not overwrite its newer SSE.
  const hostReadGate=new Promise(resolve=>{releaseHostRead=resolve;});let hostReadHeld=false,hostReadDelivered=false;
  await host.route('**/api/ktv/host',async route=>{if(route.request().method()!=='GET')return route.continue();const response=await route.fetch();hostReadHeld=true;await hostReadGate;await route.fulfill({response});hostReadDelivered=true;});
  await openCastMenu(host);await host.locator('#cast-open').click();await waitFor(()=>hostReadHeld,'old Host read captured');
  await remote.locator('#remote-menu-toggle').click();await remote.locator('#ktv-menu-toggle').click();await remote.locator('#ktv-menu-scan').click();
  await host.locator('#ktv-host-approve:not([hidden])').waitFor();releaseHostRead();await waitFor(()=>hostReadDelivered,'old Host read delivered');await host.unroute('**/api/ktv/host');assert.equal(await host.locator('#ktv-host-approve').isVisible(),true);await host.locator('#ktv-host-approve').click();await remote.locator('#ktv-scanner:not([hidden])').waitFor();
  for(const language of['zh','en','ja']){
    await remote.evaluate(l=>setLanguage(l),language);await remote.setViewportSize({width:320,height:740});
    assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>{const r=n.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth+1&&r.top>=0&&r.bottom<=innerHeight+1&&n.scrollWidth<=n.clientWidth+1;}),true,`${language} scanner fits a 320px viewport`);
  }
  await remote.evaluate(()=>setLanguage('zh'));await remote.setViewportSize({width:393,height:844});
  await remote.evaluate(()=>{window.__originalGum=navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);navigator.mediaDevices.getUserMedia=()=>Promise.reject(new DOMException('Denied by test','NotAllowedError'));});
  await remote.locator('#ktv-capture').click();await remote.locator('#ktv-remote-error:not([hidden])').waitFor();assert.equal(await remote.locator('#ktv-import').isEnabled(),true);assert.equal(await remote.locator('#ktv-photo').count(),0);
  await remote.evaluate(()=>{navigator.mediaDevices.getUserMedia=__originalGum;});
  await remote.locator('#ktv-capture').click();await remote.waitForFunction(()=>document.querySelector('#ktv-camera-preview').srcObject?.getVideoTracks().length===1);
  await remote.waitForFunction(()=>!document.querySelector('#ktv-capture').hasAttribute('aria-busy')&&!document.querySelector('#ktv-import').disabled);
  await shot(remote,'scanner-live-camera','#ktv-remote-modal');
  await remote.evaluate(()=>{window.__cameraTrack=document.querySelector('#ktv-camera-preview').srcObject.getVideoTracks()[0];});
  const acceptedBeforeBackground=(await server.api('/api/ktv/host')).session.request_id;
  // Count camera requests from here on (this page has its own scripted camera).
  await remote.evaluate(()=>{window.__resumeCalls=0;const get=navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);navigator.mediaDevices.getUserMedia=(...args)=>{__resumeCalls++;return get(...args);};});
  const callsBeforeBackground=0;
  await remote.evaluate(()=>{Object.defineProperty(document,'hidden',{configurable:true,value:true});document.dispatchEvent(new Event('visibilitychange'));});
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.remote_presence==='away','Host sees the hidden Remote with the channel still open');
  assert.equal(await remote.evaluate(()=>__cameraTrack.readyState),'ended');
  assert.equal(await remote.locator('#ktv-camera-preview').evaluate(n=>n.srcObject),null,'the background never holds the camera');
  assert.equal(await remote.evaluate(()=>__resumeCalls),callsBeforeBackground,'no camera request while in the background');
  await remote.evaluate(()=>{Object.defineProperty(document,'hidden',{configurable:true,value:false});document.dispatchEvent(new Event('visibilitychange'));delete document.hidden;});
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.remote_presence==='connected','foreground presence restored');
  // The paused scan returns with the visible scan view: exactly one new
  // request, its new live track in the preview, the same accepted session.
  await remote.waitForFunction(()=>{const track=document.querySelector('#ktv-camera-preview').srcObject?.getVideoTracks()[0];return Boolean(track)&&track!==__cameraTrack&&track.readyState==='live';});
  assert.equal(await remote.evaluate(()=>__resumeCalls),callsBeforeBackground+1,'returning resumes the scan exactly once');
  assert.equal((await server.api('/api/ktv/host')).session.request_id,acceptedBeforeBackground);assert.equal((await server.api('/api/ktv/host')).session.status,'accepted');
  await remote.waitForFunction(()=>!document.querySelector('#ktv-capture').hasAttribute('aria-busy')&&!document.querySelector('#ktv-import').disabled);
  await remote.evaluate(()=>{window.__cameraTrack=document.querySelector('#ktv-camera-preview').srcObject.getVideoTracks()[0];});
  const code=qrcode(0,'M');code.addData(roomQr(tv.base));code.make();const svg=Buffer.from(code.createSvgTag({cellSize:4,margin:24,scalable:false}));
  // No BarcodeDetector: the actual pinned fallback must decode these pixels.
  // Imports decode in a worker running ktv-scanner.js with the pinned decoder,
  // so count that worker's decoded replies rather than page-level jsQR calls.
  await remote.evaluate(()=>{window.__qrReads=0;const Native=window.Worker;window.Worker=class extends Native{constructor(url,...rest){super(url,...rest);
    if(new URL(String(url),location.href).pathname.endsWith('/ktv-scanner.js'))this.addEventListener('message',({data})=>{if(typeof data?.text==='string'&&data.text)__qrReads++;});}};});
  await remote.locator('#ktv-image-input').setInputFiles({name:'room.svg',mimeType:'image/svg+xml',buffer:svg});
  await remote.waitForFunction(()=>!document.querySelector('#ktv-authorization').hidden||!document.querySelector('#ktv-remote-error').hidden);
  assert.equal(await remote.locator('#ktv-remote-error').isVisible(),false,await remote.locator('#ktv-remote-error').textContent());
  await remote.locator('#ktv-authorization:not([hidden])').waitFor();assert.equal(await remote.locator('#ktv-authorization-url').inputValue(),roomQr(tv.base));
  assert.ok(await remote.evaluate(()=>__qrReads)>=1);
  // What actually crossed the channels: the Remote submits only the binding and
  // the decoded text; no side sends the photo or a signaling credential, and
  // the shared password appears only in the channel's own authentication.
  const remoteSent=await channelMessages(remote),hostSent=await channelMessages(host);
  const pageProof=remoteSent.find(({message})=>message.envelope?.kind==='ktv.presence')?.message.envelope.body.page_key;
  assert.ok(typeof pageProof==='string'&&pageProof.length===43,'the document enrolls on its private control channel');
  assert.ok(!JSON.stringify(wire).includes(pageProof),'signaling carries no same-page credential');
  assert.ok(hostSent.every(({text})=>!text.includes(pageProof)),'the Host never projects the document credential');
  assert.equal(await remote.evaluate(key=>[localStorage,sessionStorage].some(store=>
    Object.values(store).some(value=>value.includes(key))),pageProof),false);
  const submits=remoteSent.filter(({message})=>message?.type==='request'&&message.envelope?.kind==='ktv.scan.submit');
  assert.equal(submits.length,1,'one scan submission crossed the DataChannel');
  assert.deepEqual(Object.keys(submits[0].message.envelope.body).sort(),['host_epoch','request_id','url']);
  assert.equal(submits[0].message.envelope.body.url,roomQr(tv.base));
  const photoMarkers=['room.svg','<svg','image/svg','data:image','blob:','"pixels"',svg.toString('base64').slice(0,48)];
  const credentials=['J'.repeat(43),'H'.repeat(43)];
  for(const {label,message,text}of[...remoteSent,...hostSent]){
    for(const marker of[...photoMarkers,...credentials])assert.ok(!text.includes(marker),`${label} DataChannel message carries ${marker.slice(0,24)}`);
    if(text.includes('fixture-password'))assert.equal(message?.type,'auth',`${label} DataChannel password outside authentication`);
  }
  assert.ok(remoteSent.some(({message})=>message?.type==='auth'),'the observed channel is the authenticated one');
  assert.equal(await remote.evaluate(()=>__cameraTrack.readyState),'ended','image import stops the actual synthetic camera track');
  assert.equal(await remote.locator('#ktv-open-wechat').isVisible(),false);assert.match(await remote.locator('#ktv-wechat-help').innerText(),/微信|WeChat/);
  await shot(remote,'official-authorization-instructions','#ktv-remote-modal');
  const staged=(await server.api('/api/ktv/host')).session,stagedConnection=staged.connection_id,actionsBeforeReturn=[...tv.state.actions];
  await remote.evaluate(()=>{window.__returnNode=document.querySelector('#remote-menu-toggle');window.dispatchEvent(new PageTransitionEvent('pagehide',{persisted:true}));});
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),false);assert.equal(await remote.locator('#ktv-authorization-url').inputValue(),'');
  assert.equal((await server.api('/api/ktv/host')).session.status,'authorization_pending','cached navigation does not cancel a live authenticated grant');
  await remote.evaluate(()=>window.dispatchEvent(new PageTransitionEvent('pageshow',{persisted:true})));
  await remote.waitForFunction(()=>__ktvPeer.state.sessionReady);assert.equal(await remote.evaluate(()=>__returnNode===document.querySelector('#remote-menu-toggle')),true);
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),false,'restoration never reopens the scanner or authorization modal');
  assert.deepEqual(tv.state.actions,actionsBeforeReturn,'restoration does not automatically verify authorization');
  assert.equal((await server.api('/api/ktv/host')).session.connection_id,stagedConnection);
  await remote.locator('#remote-menu-toggle').click();await remote.locator('#ktv-menu-toggle').click();await remote.locator('#ktv-menu-scan').click();await remote.locator('#ktv-check:not([hidden])').waitFor();
  assert.equal(await remote.locator('#ktv-authorization-url').inputValue(),'');await remote.locator('#ktv-load-authorization').click();await remote.waitForFunction(()=>document.querySelector('#ktv-authorization-url').value.length>0);
  assert.equal(await remote.locator('#ktv-authorization-url').inputValue(),roomQr(tv.base));assert.deepEqual(tv.state.actions,actionsBeforeReturn);
  // A new authenticated epoch in this document can prove the same grant.
  await remote.evaluate(()=>__ktvPeer.resetPeer());
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.remote_presence==='away','channel loss retains the grant');
  assert.equal((await server.api('/api/ktv/host')).recovery.available,false);
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),true);
  assert.equal(await remote.locator('#ktv-check').isDisabled(),true);
  assert.equal(await remote.locator('#ktv-authorization-url').inputValue(),roomQr(tv.base));
  await connect(remote);
  await remote.waitForFunction(()=>!document.querySelector('#ktv-check').disabled);
  const rebound=(await server.api('/api/ktv/host')).session;
  assert.equal(rebound.connection_id,stagedConnection);assert.equal(rebound.request_id,staged.request_id);
  assert.equal(rebound.remote_presence,'connected');assert.deepEqual(tv.state.actions,actionsBeforeReturn);
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),true);
  assert.equal(await remote.locator('#ktv-authorization-url').inputValue(),roomQr(tv.base));
  // UA fixture checks the conditional official-link boundary, not WeChat launch.
  await remote.evaluate(()=>{const original=navigator.userAgent;Object.defineProperty(navigator,'userAgent',{configurable:true,value:original+' MicroMessenger'});document.dispatchEvent(new Event('bilikara:i18n'));});
  assert.equal(await remote.locator('#ktv-open-wechat').isVisible(),true);assert.equal(await remote.locator('#ktv-open-wechat').getAttribute('href'),roomQr(tv.base));
  tv.state.deny=true;await remote.locator('#ktv-check').click();await remote.locator('#ktv-remote-error:not([hidden])').waitFor();assert.equal((await roomState(server)).connected,false);
  tv.state.deny=false;await remote.locator('#ktv-check').click();await waitFor(async()=>(await roomState(server)).connected,'real Host registration verified');
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.status==='completed','Host completes authorization and its capability probe');
  const verifiedRoom=(await server.api('/api/internet-remote/state')).ktv_room.status;
  await remote.waitForFunction(status=>document.querySelector('#ktv-session-status').textContent===t(`ktv.room.${status}`),verifiedRoom);
  await remote.waitForFunction(()=>document.querySelector('#ktv-check').hidden);assert.equal(await remote.locator('#ktv-remote-error').isVisible(),false,'successful authoritative retry clears the previous authorization failure');
  assert.ok(tv.state.actions.includes('GetProtocolInfo'));assert.ok(tv.state.descriptions>=3);
  // An actual probe response is held after real receiver I/O. Busy state must
  // survive SSE/localization; older snapshots must not restore that busy state.
  let releaseProbe;const heldProbe=new Promise(resolve=>{releaseProbe=resolve;});t.after(()=>releaseProbe());
  const beforeProbe=await roomState(server);
  await host.route('**/api/cast/probe',async route=>{const response=await route.fetch();await heldProbe;await route.fulfill({response});});
  await host.locator('#cast-probe').click();await host.waitForFunction(()=>document.querySelector('#cast-probe').getAttribute('aria-busy')==='true');
  await host.evaluate(()=>setLanguage('ja'));assert.equal(await host.locator('#cast-probe').isDisabled(),true);
  assert.match(await host.locator('#cast-probe').innerText(),/処理中/);releaseProbe();
  await host.waitForFunction(()=>!document.querySelector('#cast-probe').hasAttribute('aria-busy'));
  await host.evaluate(old=>BilikaraCast.sync(old),{...beforeProbe,busy:true});assert.equal(await host.locator('#cast-probe').isDisabled(),false);
  assert.equal(await host.evaluate(()=>__ktvOriginalMedia.every((node,i)=>node===document.querySelectorAll('audio,video')[i])),true);
  assert.ok(!JSON.stringify(wire).includes('projection_url'));assert.ok(!JSON.stringify(wire).includes('synthetic-ktv-private'));
  assert.ok(!httpBodies.some(body=>body.includes('projection_url')||body.includes('synthetic-ktv-private')||body.includes('pixels')));
  assert.equal(await remote.evaluate(()=>[...Array(localStorage.length)].map((_,i)=>localStorage.getItem(localStorage.key(i))).some(v=>v?.includes('projection_url'))),false);
  await remote.locator('#ktv-remote-close').click();await disconnect(server);tv.state.actions=[];
  await remote.locator('#remote-menu-toggle').click();await remote.locator('#ktv-menu-toggle').click();await remote.locator('#ktv-menu-scan').click();
  await host.locator('#ktv-host-approve:not([hidden])').waitFor();await host.locator('#ktv-host-approve').click();await remote.locator('#ktv-scanner:not([hidden])').waitFor();
  await remote.locator('#ktv-advanced summary').click();await remote.locator('#ktv-room-url').fill('http://8.8.8.8/description.xml');await remote.locator('#ktv-submit-url').click();await remote.locator('#ktv-remote-error:not([hidden])').waitFor();
  assert.equal((await roomState(server)).room_name,null);
  await remote.locator('#ktv-room-url').fill(tv.description);await remote.locator('#ktv-submit-url').click();await remote.locator('#ktv-check:not([hidden])').waitFor();
  assert.equal(await remote.locator('#ktv-authorization').isVisible(),false,'ordinary DLNA has no WeChat step');
  const beforeHostCheck=await server.api('/api/ktv/host');
  await remote.evaluate(()=>{Object.defineProperty(document,'hidden',{configurable:true,value:true});document.dispatchEvent(new Event('visibilitychange'));});
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.remote_presence==='away','live channel reports hidden');
  await server.api('/api/ktv/host',{operation:'check',request_id:beforeHostCheck.session.request_id,host_epoch:beforeHostCheck.host_epoch});
  await waitFor(async()=>(await roomState(server)).connected,'ordinary DLNA through the relocated input');
  await remote.evaluate(()=>{delete document.hidden;document.dispatchEvent(new Event('visibilitychange'));});
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.remote_presence==='connected','same live channel returned');
  const afterHostCheck=await remote.evaluate(async()=>(await __ktvPeer.request('ktv.status.get',{})).data);
  assert.equal(afterHostCheck.connection_id,beforeHostCheck.session.connection_id);
  assert.equal(afterHostCheck.session.status,'completed');
  await remote.waitForFunction(status=>document.querySelector('#ktv-session-status').textContent===t(`ktv.room.${status}`),afterHostCheck.room.status);
  assert.equal(await remote.locator('#ktv-remote-error').isVisible(),false);
  assert.ok(tv.state.actions.includes('GetProtocolInfo'));assert.ok(!tv.state.actions.includes('SetDeviceAuthorization'));
  await remote.locator('#ktv-remote-close').click();await disconnect(server);tv.state.actions=[];
  await remote.locator('#remote-menu-toggle').click();await remote.locator('#ktv-menu-toggle').click();await remote.locator('#ktv-menu-scan').click();
  await host.locator('#ktv-host-approve:not([hidden])').waitFor();await host.locator('#ktv-host-approve').click();await remote.locator('#ktv-scanner:not([hidden])').waitFor();
  await remote.locator('#ktv-room-url').fill(roomQr(tv.base));await remote.locator('#ktv-submit-url').click();await remote.locator('#ktv-authorization:not([hidden])').waitFor();
  let finishRegistration;tv.state.hold=new Promise(resolve=>{finishRegistration=resolve;});t.after(()=>finishRegistration());
  await remote.locator('#ktv-check').click();await waitFor(()=>tv.state.actions.includes('SetDeviceAuthorization'),'actual DataChannel check reaches gated SOAP');
  await remote.locator('#ktv-cancel-session').click();
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.status==='canceled','Remote cancellation must reach Rust before the blocked SOAP check completes',4000);
  assert.equal((await roomState(server)).busy,true,'cancel retains the actual pending I/O lease');
  tv.state.hold=null;finishRegistration();await waitFor(async()=>!(await roomState(server)).busy,'canceled DataChannel verification rolls back');
  assert.equal(tv.state.authorized,false);assert.equal((await roomState(server)).connected,false);
  const canceledActions=[...tv.state.actions];
  await other.locator('#remote-menu-toggle').click();await other.locator('#ktv-menu-toggle').click();await other.locator('#ktv-menu-scan').click();
  await host.locator('#ktv-host-approve:not([hidden])').waitFor();await host.locator('#ktv-host-approve').click();await other.locator('#ktv-scanner:not([hidden])').waitFor();
  assert.equal(await other.locator('#ktv-check').isVisible(),false,'fresh same-user approval must scan rather than reuse the canceled candidate');
  const rejected=await other.evaluate(async()=>{
    const {data:current}=await __ktvPeer.request('ktv.status.get',{});
    try{await __ktvPeer.request('ktv.authorization.check',{request_id:current.session.request_id,host_epoch:current.host_epoch});return null;}
    catch(error){return error.code;}
  });assert.equal(rejected,'ktv_scan_required');
  assert.deepEqual(tv.state.actions,canceledActions,'rejected fresh-tab check cannot register the old room');await other.locator('#ktv-cancel-session').click();
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.status==='canceled','fresh scan canceled');
  await remote.locator('#remote-menu-toggle').click();await remote.locator('#ktv-menu-toggle').click();await remote.locator('#ktv-menu-scan').click();
  await host.locator('#ktv-host-approve:not([hidden])').waitFor();await host.locator('#ktv-host-approve').click();await remote.locator('#ktv-scanner:not([hidden])').waitFor();
  await remote.locator('#ktv-room-url').fill(roomQr(tv.base));await remote.locator('#ktv-submit-url').click();await remote.locator('#ktv-authorization:not([hidden])').waitFor();
  const actionsBeforeNavigation=[...tv.state.actions];
  async function replaceDocument(){
    const previous=await remote.evaluate(()=>__ktvPeer.peerId);
    await historySettled(remote);
    await remote.reload({waitUntil:'domcontentloaded'});await remote.waitForFunction(()=>window.__ktvPeer&&window.BilikaraKtvRemote);
    assert.notEqual(await connect(remote),previous,'a restored username cannot reuse the previous document endpoint');
    await remote.locator('#remote-menu-toggle').click();await remote.locator('#ktv-menu-toggle').click();
    assert.equal(await remote.locator('#ktv-camera-preview').evaluate(n=>n.srcObject),null);
    assert.equal(await remote.locator('#ktv-check').isVisible(),false);
    assert.equal(await remote.locator('#ktv-authorization-url').inputValue(),'');
  }
  async function approveRecovery(){
    await remote.locator('#ktv-menu-resume').click();
    await host.locator('#ktv-host-approve:not([hidden])').waitFor();
    assert.equal(await remote.locator('#ktv-check').isVisible(),false);
    await host.locator('#ktv-host-approve').click();await remote.locator('#ktv-check:not([hidden])').waitFor();
    assert.deepEqual(tv.state.actions,actionsBeforeNavigation,'explicit recovery never replays a receiver check');
  }
  // The channel is already gone when the document unloads. Exercise the real
  // Rust timer and automatic notification to the replacement document.
  await remote.evaluate(()=>__ktvPeer.resetPeer());
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.remote_presence==='away','lost unload frame starts grace');
  await replaceDocument();
  assert.equal((await server.api('/api/ktv/host')).recovery.available,false);
  assert.equal(await remote.locator('#ktv-menu-resume').isVisible(),false);
  await remote.locator('#ktv-menu-resume').waitFor({state:'visible',timeout:195000});
  const expired=await server.api('/api/ktv/host');
  assert.equal(expired.session.end_reason,'remote_away_timeout');assert.equal(expired.recovery.available,true);
  await approveRecovery();
  // Deliver the unload report over the still-open ordered control channel. A
  // subsequent status reply is a fence proving delivery before actual reload.
  await remote.evaluate(async()=>{
    BilikaraKtvRemote.suspendPage(false);
    await __ktvPeer.request('ktv.status.get',{});
  });
  await replaceDocument();
  assert.equal((await server.api('/api/ktv/host')).recovery.available,true);
  await approveRecovery();
  await remote.locator('#ktv-cancel-session').click();
  assert.ok(!JSON.stringify(wire).includes('projection_url'));assert.ok(!JSON.stringify(wire).includes('synthetic-ktv-private'));
  assert.ok(!httpBodies.some(body=>body.includes('projection_url')||body.includes('synthetic-ktv-private')||body.includes('pixels')));
  assert.equal(await remote.evaluate(()=>[localStorage,sessionStorage].some(storage=>[...Array(storage.length)].some((_,i)=>/projection_url|synthetic-ktv-private/.test(storage.getItem(storage.key(i))||'')))),false);
  assert.deepEqual(errors,[]);await shot(remote,'internet-qr-authorized','#ktv-remote-modal');
});

// Android's runtime permission Activity briefly hides the WebView while getUserMedia is pending
// (android-camera-repro.md). Real Host DOM, real MediaStream tracks; only the permission result
// and the visibility transition are scripted, since desktop engines show no permission Activity.
async function cameraHarness(context){
  await context.addInitScript(()=>{
    window.__gum={calls:0,pending:[],streams:[]};
    // WebKit does not keep a getUserMedia replaced on the navigator.mediaDevices instance between
    // tasks, so the prototype is replaced as well: every scan in this page reaches the scripted result.
    const request=()=>{__gum.calls++;return new Promise((resolve,reject)=>__gum.pending.push({resolve,reject}));};
    if(window.MediaDevices)Object.defineProperty(MediaDevices.prototype,'getUserMedia',{configurable:true,writable:true,value:request});
    if(!navigator.mediaDevices)Object.defineProperty(navigator,'mediaDevices',{configurable:true,value:{}});
    navigator.mediaDevices.getUserMedia=request; // also replaces browserContext's counting wrapper
    window.__liveStream=()=>{const c=document.createElement('canvas');c.width=64;c.height=48;c.getContext('2d').fillRect(0,0,64,48);const s=c.captureStream(5);__gum.streams.push(s);return s;};
    window.__setHidden=hidden=>{
      Object.defineProperty(document,'hidden',{configurable:true,get:()=>hidden});
      Object.defineProperty(document,'visibilityState',{configurable:true,get:()=>hidden?'hidden':'visible'});
      document.dispatchEvent(new Event('visibilitychange'));
    };
    window.__trackStates=()=>__gum.streams.map(s=>s.getTracks().map(track=>track.readyState).join());
  });
}
const preview=page=>page.evaluate(()=>{const v=document.querySelector('#ktv-host-camera-preview');return{hidden:v.hidden,attached:v.srcObject?__gum.streams.indexOf(v.srcObject):-1};});
const settled=page=>page.evaluate(()=>new Promise(resolve=>setTimeout(resolve,50)));

for(const engine of[chromium,webkit])test(`${engine.name()} Android Host keeps a camera permission request across the permission Activity and never holds a background camera`,{skip:process.platform!=='linux',timeout:90000},async t=>{
  const {server}=await startHost(t,alpha,true);
  const context=await browserContext(t,engine,server,{host:true,phone:true});await cameraHarness(context);
  const host=await context.newPage(),errors=[];host.on('pageerror',e=>errors.push(e.message));
  await host.goto(server.base);await host.waitForFunction(()=>state.hasValidStateResponse&&window.BilikaraCast);
  await host.evaluate(()=>setLanguage('en'));
  assert.equal(await host.evaluate(()=>document.documentElement.dataset.hostPlatform),'android');
  // First permission grant: the dialog's transient hidden must not void the pending request.
  await openCastMenu(host);await host.locator('#cast-open').click();
  await host.waitForFunction(()=>__gum.pending.length===1);
  await host.evaluate(()=>__setHidden(true));await settled(host);
  await host.evaluate(()=>__setHidden(false));await settled(host);
  assert.equal(await host.locator('#cast-error').isVisible(),false);
  await host.evaluate(()=>__gum.pending[0].resolve(__liveStream()));
  await host.waitForFunction(()=>!document.querySelector('#ktv-host-camera-preview').hidden);
  assert.deepEqual(await preview(host),{hidden:false,attached:0},'the first grant shows the preview without a second tap');
  assert.equal(await host.evaluate(()=>__gum.calls),1);
  assert.deepEqual(await host.evaluate(()=>__trackStates()),['live']);
  // A running camera is released as soon as the Host really goes to the background.
  await host.evaluate(()=>__setHidden(true));await settled(host);
  assert.deepEqual(await host.evaluate(()=>__trackStates()),['ended'],'background releases the running camera');
  assert.deepEqual(await preview(host),{hidden:true,attached:-1});
  assert.equal(await host.evaluate(()=>__gum.calls),1,'no camera request while in the background');
  // Returning to the still-shown scan view resumes the paused scan exactly once.
  await host.evaluate(()=>__setHidden(false));
  await host.waitForFunction(()=>__gum.pending.length===2);await settled(host);
  assert.equal(await host.evaluate(()=>__gum.calls),2,'returning resumes the scan exactly once');
  await host.evaluate(()=>__gum.pending[1].resolve(__liveStream()));
  await host.waitForFunction(()=>!document.querySelector('#ktv-host-camera-preview').hidden);
  assert.deepEqual(await preview(host),{hidden:false,attached:1},'the resumed camera is the one in the preview');
  assert.deepEqual(await host.evaluate(()=>__trackStates()),['ended','live']);
  // Closing the panel ends the scan for good: no return on reopening by itself,
  // only the panel's own opening request (no room yet).
  await host.locator('#cast-close').click();
  await host.waitForFunction(()=>document.getElementById('cast-modal').classList.contains('hidden'));
  assert.deepEqual(await host.evaluate(()=>__trackStates()),['ended','ended'],'closing releases the running camera');
  await host.evaluate(()=>__setHidden(true));await settled(host);await host.evaluate(()=>__setHidden(false));await settled(host);
  assert.equal(await host.evaluate(()=>__gum.calls),2,'a closed scan never returns');
  await host.locator('#cast-open').click();await host.waitForFunction(()=>__gum.pending.length===3);
  // Denial after the permission Activity closes still reaches the original permission hint.
  await host.evaluate(()=>__setHidden(true));await settled(host);
  await host.evaluate(()=>__setHidden(false));
  await host.evaluate(()=>__gum.pending[2].reject(new DOMException('Permission denied','NotAllowedError')));
  await host.locator('#cast-error:not([hidden])').waitFor();
  assert.equal(await host.locator('#cast-error').innerText(),await host.evaluate(()=>t('ktv.error.camera_permission')));
  assert.equal(await host.locator('#ktv-host-import').isEnabled(),true,'denial keeps the image fallback');
  await settled(host);
  assert.equal(await host.evaluate(()=>__gum.calls),3,'a denied request is not retried by itself');
  // A result that arrives while the Host is still in the background stops its tracks and is never mounted.
  await host.locator('#ktv-host-capture').click();await host.waitForFunction(()=>__gum.pending.length===4);
  await host.evaluate(()=>__setHidden(true));await settled(host);
  await host.evaluate(()=>__gum.pending[3].resolve(__liveStream()));await settled(host);
  assert.deepEqual(await host.evaluate(()=>__trackStates()),['ended','ended','ended'],'a late background grant never holds the camera');
  assert.deepEqual(await preview(host),{hidden:true,attached:-1});
  assert.equal(await host.evaluate(()=>__gum.calls),4,'no new request while still in the background');
  // That interrupted scan resumes exactly once on return.
  await host.evaluate(()=>__setHidden(false));
  await host.waitForFunction(()=>__gum.pending.length===5);await settled(host);
  assert.equal(await host.evaluate(()=>__gum.calls),5);
  // Page retirement still cancels a pending request; its later stream is stopped.
  await host.evaluate(()=>window.dispatchEvent(new Event('pagehide')));
  await host.evaluate(()=>__gum.pending[4].resolve(__liveStream()));await settled(host);
  assert.deepEqual(await host.evaluate(()=>__trackStates()),['ended','ended','ended','ended'],'pagehide cancels the pending request');
  assert.deepEqual(await preview(host),{hidden:true,attached:-1});
  assert.equal(await host.evaluate(()=>__gum.calls),5,'pagehide never resumes');
  assert.deepEqual(errors,[]);
});

for(const engine of[chromium,webkit])test(`${engine.name()} iOS Host still stops a pending camera request when hidden`,{skip:process.platform!=='linux',timeout:90000},async t=>{
  const {server}=await startHost(t,alpha,true);
  const context=await browserContext(t,engine,server,{host:true,phone:true,ios:true});await cameraHarness(context);
  const host=await context.newPage(),errors=[];host.on('pageerror',e=>errors.push(e.message));
  await host.goto(server.base);await host.waitForFunction(()=>state.hasValidStateResponse&&window.BilikaraCast);
  assert.equal(await host.evaluate(()=>document.documentElement.dataset.hostPlatform),'ios');
  await openCastMenu(host);await host.locator('#cast-open').click();
  await host.waitForFunction(()=>__gum.pending.length===1);
  await host.evaluate(()=>__setHidden(true));await settled(host);
  await host.evaluate(()=>__setHidden(false));
  await host.evaluate(()=>__gum.pending[0].resolve(__liveStream()));await settled(host);
  assert.deepEqual(await host.evaluate(()=>__trackStates()),['ended'],'iOS keeps its hide-to-stop policy');
  assert.deepEqual(await preview(host),{hidden:true,attached:-1});
  // The request canceled by hiding resumes exactly once with the shown scan
  // view (a new in-flight request), never the old stream.
  await host.waitForFunction(()=>__gum.pending.length===2);await settled(host);
  assert.equal(await host.evaluate(()=>__gum.calls),2,'the canceled request resumes exactly once');
  assert.equal(await host.locator('#cast-error').isVisible(),false,'a canceled request is not reported as a denial');
  assert.deepEqual(errors,[]);
});

// Independent GIF/BMP encoders (no image tooling in CI): 2-color GIF with LZW clear codes keeping
// 3-bit codes, and an uncompressed 24-bit BMP of the same QR modules.
function qrRaster(raw,scale=4){const code=qrcode(0,'M');code.addData(raw);code.make();const n=code.getModuleCount();
  return {size:(n+8)*scale,dark:(x,y)=>{const c=Math.floor(x/scale)-4,r=Math.floor(y/scale)-4;return r>=0&&c>=0&&r<n&&c<n&&code.isDark(r,c);}};}
function gifQr(raw){const {size,dark}=qrRaster(raw),out=[],word=v=>out.push(v&255,v>>8);
  out.push(...Buffer.from('GIF89a'));word(size);word(size);out.push(0x81,0,0,255,255,255,0,0,0,0,0,0,0,0,0,0x2c);word(0);word(0);word(size);word(size);out.push(0,2);
  const data=[];let acc=0,bits=0,count=0;const emit=code=>{acc|=code<<bits;bits+=3;while(bits>=8){data.push(acc&255);acc>>=8;bits-=8;}};
  emit(4);for(let y=0;y<size;y++)for(let x=0;x<size;x++){if(count===2){emit(4);count=0;}emit(dark(x,y)?1:0);count++;}emit(5);if(bits)data.push(acc&255);
  for(let i=0;i<data.length;i+=255){const chunk=data.slice(i,i+255);out.push(chunk.length,...chunk);}out.push(0,0x3b);return Buffer.from(out);}
function bmpQr(raw){const {size,dark}=qrRaster(raw),row=Math.ceil(size*3/4)*4,data=row*size,b=Buffer.alloc(54+data);
  b.write('BM',0);b.writeUInt32LE(54+data,2);b.writeUInt32LE(54,10);b.writeUInt32LE(40,14);b.writeInt32LE(size,18);b.writeInt32LE(size,22);b.writeUInt16LE(1,26);b.writeUInt16LE(24,28);b.writeUInt32LE(data,34);
  for(let y=0;y<size;y++)for(let x=0;x<size;x++){const v=dark(x,size-1-y)?0:255,o=54+y*row+x*3;b[o]=b[o+1]=b[o+2]=v;}return b;}
const qrFile={gif:raw=>({name:'device.gif',mimeType:'image/gif',buffer:gifQr(raw)}),bmp:raw=>({name:'device.bmp',mimeType:'image/bmp',buffer:bmpQr(raw)})};
async function scanHost(t,engine,platform){
  // Desktop uses the real desktop Host binary; the alpha fixture serves the mobile Host page.
  const {server}=platform==='desktop'?await startHost(t,desktop):await startHost(t,alpha,true),tv=await receiver(t);
  const context=await browserContext(t,engine,server,{host:true,phone:platform!=='desktop',ios:platform==='ios'});
  await context.addInitScript(()=>{const deny=()=>Promise.reject(new DOMException('denied','NotAllowedError'));
    if(window.MediaDevices)Object.defineProperty(MediaDevices.prototype,'getUserMedia',{configurable:true,writable:true,value:deny});
    if(navigator.mediaDevices)navigator.mediaDevices.getUserMedia=deny;});
  const page=await context.newPage(),errors=[];page.on('pageerror',e=>errors.push(e.message));
  await page.goto(server.base);await page.waitForFunction(()=>state.hasValidStateResponse&&window.BilikaraCast);
  await page.evaluate(()=>setLanguage('en'));return {server,tv,page,errors};
}
async function openLocalScan(page,first=true){
  if(first)await openCastMenu(page);
  await page.locator('#cast-open').click();await page.waitForFunction(()=>!document.querySelector('#cast-close').disabled);
  await page.locator('#cast-error:not([hidden])').waitFor(); // the automatic camera attempt was denied
}
// Resolve to 'prepare' when the decoded text reaches the real Host, otherwise to the visible error text.
async function importOutcome(page,act){
  await page.evaluate(()=>{document.querySelector('#cast-error').hidden=true;});
  const prepared=page.waitForRequest('**/api/purek/prepare',{timeout:8000}).then(()=>'prepare').catch(()=>null);
  await act();
  const failed=page.locator('#cast-error:not([hidden])').waitFor({timeout:8000}).then(()=>page.locator('#cast-error').innerText()).catch(()=>null);
  return (await Promise.race([prepared.then(v=>v||failed),failed.then(v=>v||prepared)]))||'nothing';
}
const sharedDecode=(page,file)=>page.evaluate(async([b64,type,name])=>{
  const file=new File([Uint8Array.from(atob(b64),c=>c.charCodeAt(0))],name,{type});let decoded=null;
  const scanner=BilikaraKtvScanner.create({video:document.createElement('video'),onDecode:raw=>{decoded=raw;},onError(){}});
  try{await scanner.file(file);return decoded;}catch(error){return 'error:'+error.code;}
},[file.buffer.toString('base64'),file.mimeType,file.name]);
const setHidden=(page,hidden)=>page.evaluate(hidden=>{
  Object.defineProperty(document,'hidden',{configurable:true,get:()=>hidden});
  Object.defineProperty(document,'visibilityState',{configurable:true,get:()=>hidden?'hidden':'visible'});
  document.dispatchEvent(new Event('visibilitychange'));},hidden);

for(const engine of[chromium,webkit])test(`${engine.name()} GIF and BMP QR images decode on Remote, desktop, iOS and direct Android Host import as before`,{skip:process.platform!=='linux',timeout:180000},async t=>{
  const raw='http://192.168.1.10:8200/description.xml';
  // Remote and desktop Host keep image/* and the shared Image/canvas decoder (desktop has no local import UI).
  const {server,page:desktop,errors}=await scanHost(t,engine,'desktop');
  assert.equal(await desktop.evaluate(()=>document.documentElement.dataset.hostPlatform),'desktop');
  assert.equal(await desktop.locator('#ktv-host-image-input').getAttribute('accept'),'image/*');
  const remote=await desktop.context().newPage();await remote.goto(server.base+'/remote');await remote.waitForFunction(()=>window.BilikaraKtvScanner);
  assert.deepEqual(await remote.evaluate(()=>[...document.querySelectorAll('#ktv-image-input,#ktv-capture-input')].map(n=>n.accept)),['image/*','image/*']);
  for(const kind of ['gif','bmp']){
    assert.equal(await sharedDecode(remote,qrFile[kind](raw)),raw,`Remote decodes ${kind}`);
    assert.equal(await sharedDecode(desktop,qrFile[kind](raw)),raw,`desktop Host decodes ${kind}`);
  }
  assert.deepEqual(errors,[]);
  // iOS Host image import and Android Host direct file input reach the real Host with the decoded text.
  for(const platform of ['ios','android'])for(const kind of ['gif','bmp']){
    const {tv,page,errors}=await scanHost(t,engine,platform);await openLocalScan(page);
    assert.equal(await page.locator('#ktv-host-image-input').getAttribute('accept'),'image/*');
    assert.equal(await importOutcome(page,()=>page.locator('#ktv-host-image-input').setInputFiles(qrFile[kind](roomQr(tv.base)))),'prepare',`${platform} ${kind} import decodes`);
    assert.deepEqual(errors,[]);
  }
});

// The emulator recheck decoded a valid GIF chosen through the Android system picker (the earlier
// failure was a zero-byte stale media entry), so the picker keeps image/* and the shared decoder.
for(const engine of[chromium,webkit])test(`${engine.name()} Android Host system picker decodes GIF and BMP QR images`,{skip:process.platform!=='linux',timeout:180000},async t=>{
  const viaPicker=async(page,act)=>{const [chooser]=await Promise.all([page.waitForEvent('filechooser'),page.locator('#ktv-host-import').click()]);
    assert.equal(await chooser.element().getAttribute('accept'),'image/*');return act(chooser);};
  for(const kind of ['gif','bmp']){
    const {tv,page,errors}=await scanHost(t,engine,'android');await openLocalScan(page);
    assert.deepEqual(await page.evaluate(()=>[...document.querySelectorAll('#ktv-host-image-input,#ktv-host-capture-input')].map(n=>n.accept)),['image/*','image/*']);
    assert.equal(await importOutcome(page,()=>viaPicker(page,chooser=>chooser.setFiles(qrFile[kind](roomQr(tv.base))))),'prepare',`picker ${kind} decodes`);
    assert.deepEqual(errors,[]);
  }
  // The system picker hides the WebView; its selection after hidden -> visible still decodes.
  const {tv,page,errors}=await scanHost(t,engine,'android');await openLocalScan(page);
  assert.equal(await importOutcome(page,()=>viaPicker(page,async chooser=>{await setHidden(page,true);await setHidden(page,false);await chooser.setFiles(qrFile.gif(roomQr(tv.base)));})),'prepare','picker GIF after hidden/visible decodes');
  assert.deepEqual(errors,[]);
});

for(const engine of[chromium,webkit])test(`${engine.name()} Desktop explicitly retrieves Remote official links and rejects late or retired handoffs`,{skip:process.platform!=='linux',timeout:90000},async t=>{
  const {server}=await startHost(t,desktop),tv=await receiver(t),client=new HttpClient(server.base);
  await client.request('/remote');await client.api('/api/remote-identity/register',{name:'授权手机'});
  const events=stream(client);t.after(()=>events.close());const presence=await events.ready();
  const send=(operation,fields={})=>client.api('/api/ktv/remote',{connection_id:presence.connection_id,request:{operation,...fields}});
  const context=await browserContext(t,engine,server,{host:true}),host=await context.newPage(),errors=[],reads=[];
  await context.addInitScript(()=>Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async text=>{window.__copiedOfficial=text;}}}));
  host.on('pageerror',error=>errors.push(error.message));
  host.on('request',r=>{if(new URL(r.url()).pathname==='/api/ktv/host'&&r.postDataJSON()?.operation==='authorization_link')reads.push(r.postDataJSON());});
  await host.goto(server.base);await host.waitForFunction(()=>state.hasValidStateResponse&&window.BilikaraCast);
  await openCastMenu(host);
  const stage=async()=>{
    const requested=await send('ktv.scan.request'),binding={request_id:requested.session.request_id,host_epoch:requested.host_epoch};
    await host.locator('#ktv-host-approve:not([hidden])').click();
    await waitFor(async()=>(await server.api('/api/ktv/host')).session.status==='accepted','Host approval has committed before Remote submission');
    await send('ktv.scan.submit',{...binding,url:roomQr(tv.base)});
    await host.locator('#ktv-host-load-authorization:not([hidden])').waitFor();return binding;
  };
  const binding=await stage();
  assert.equal(await host.locator('#ktv-host-authorization-url').inputValue(),'');assert.equal(reads.length,0,'opening or receiving SSE never fetches the official link');
  assert.equal(await host.locator('#ktv-host-local-scan').isVisible(),false,'Desktop authorization is independent of the mobile scanner');
  await host.locator('#ktv-host-load-authorization').click();
  await host.locator('#ktv-host-copy-authorization:not([hidden])').waitFor();
  assert.equal(await host.locator('#ktv-host-authorization-url').inputValue(),roomQr(tv.base));assert.equal(reads.length,1);
  await host.locator('#ktv-host-copy-authorization').click();assert.equal(await host.evaluate(()=>__copiedOfficial),roomQr(tv.base),'clipboard API fixture receives the exact current link');
  assert.deepEqual(tv.state.actions,[],'copying does not authorize the independent receiver');
  await host.locator('#cast-close').click();assert.equal(await host.locator('#ktv-host-authorization-url').inputValue(),'');
  await host.locator('#cast-open').click();await host.locator('#ktv-host-load-authorization:not([hidden])').waitFor();assert.equal(reads.length,1,'reopening does not auto-read');
  await host.locator('#ktv-host-load-authorization').click();await host.locator('#ktv-host-copy-authorization:not([hidden])').waitFor();
  await send('ktv.scan.cancel',binding);await host.waitForFunction(()=>document.querySelector('#ktv-host-authorization-url').value==='');
  assert.equal(await host.locator('#ktv-host-authorization').isVisible(),false);
  const next=await stage();let release,entered;const gate=new Promise(r=>{release=r;}),held=new Promise(r=>{entered=r;});
  t.after(()=>release());
  await host.route('**/api/ktv/host',async route=>{
    if(route.request().method()!=='POST'||route.request().postDataJSON()?.operation!=='authorization_link')return route.continue();
    const response=await route.fetch();entered();await gate;await route.fulfill({response});
  });
  await host.locator('#ktv-host-load-authorization').click();await held;
  assert.equal(await host.locator('#ktv-host-load-authorization').getAttribute('aria-busy'),'true');
  await host.locator('#ktv-host-load-authorization').evaluate(n=>n.click());assert.equal(reads.length,3,'the pending read rejects duplicate activation');
  await send('ktv.scan.cancel',next);await host.waitForFunction(()=>state.data.ktv_assistance?.session?.status==='canceled');
  release();await host.waitForFunction(()=>!document.querySelector('#ktv-host-load-authorization').hasAttribute('aria-busy'));
  assert.equal(await host.locator('#ktv-host-authorization-url').inputValue(),'','late read cannot repopulate a canceled candidate');
  await host.unroute('**/api/ktv/host');await stage();tv.state.deny=true;
  let releaseCheck;tv.state.hold=new Promise(r=>{releaseCheck=r;});t.after(()=>releaseCheck());
  await host.locator('#cast-submit').click();
  await host.waitForFunction(()=>document.querySelector('#ktv-host-session').textContent===t('ktv.session.connecting')&&!document.querySelector('#cast-submit').hasAttribute('aria-busy'));
  assert.equal(await host.locator('#cast-submit').isDisabled(),true,'an acknowledged background check stays disabled until its terminal state');
  assert.deepEqual(await host.evaluate(()=>['ktv-host-cancel','cast-cancel-operation','cast-remove'].filter(id=>document.getElementById(id).getClientRects().length)),
    ['ktv-host-cancel'],'the session alone cancels its check');
  await host.locator('#cast-submit').evaluate(n=>n.click());
  await waitFor(()=>tv.state.actions.includes('SetDeviceAuthorization'),'the admitted worker reaches the independent receiver');
  assert.equal(tv.state.actions.filter(a=>a==='SetDeviceAuthorization').length,1,'a second activation cannot fall through to unbound room connection');
  tv.state.hold=null;releaseCheck();await waitFor(async()=>(await server.api('/api/ktv/host')).session.status==='error','actual Host-bound denial');
  await host.waitForFunction(()=>document.querySelector('#ktv-host-session').textContent===t('ktv.session.error')&&!document.querySelector('#cast-submit').disabled);tv.state.deny=false;
  await host.locator('#cast-submit').click();await waitFor(async()=>(await server.api('/api/ktv/host')).session.status==='completed','Host completes the same bound request');
  await host.waitForFunction(()=>state.data.cast_connection.connected);
  assert.equal(await host.locator('#ktv-host-authorization-url').inputValue(),'');assert.equal(await host.locator('#ktv-host-authorization').isVisible(),false);
  assert.deepEqual(errors,[]);
});

for(const engine of[chromium,webkit])test(`${engine.name()} Host explains an invalid assisted check and refreshes the candidate`,{skip:process.platform!=='linux',timeout:90000},async t=>{
  const {server}=await startHost(t,desktop),tv=await receiver(t),client=new HttpClient(server.base);
  await server.api('/api/purek/prepare',{url:roomQr(tv.base)});
  await client.request('/remote');await client.api('/api/remote-identity/register',{name:'Assisting phone'});
  const events=stream(client);t.after(()=>events.close());const presence=await events.ready();
  const send=(operation,fields={})=>client.api('/api/ktv/remote',{connection_id:presence.connection_id,request:{operation,...fields}});
  const context=await browserContext(t,engine,server,{host:true}),host=await context.newPage(),checks=[];
  host.on('request',r=>{
    const path=new URL(r.url()).pathname;
    if(path==='/api/cast/connect'||path==='/api/ktv/host'&&r.postDataJSON()?.operation==='check')checks.push(path);
  });
  await host.goto(server.base);
  await host.waitForFunction(()=>state.hasValidStateResponse&&window.BilikaraCast);
  const requested=await send('ktv.scan.request');
  const binding={request_id:requested.session.request_id,host_epoch:requested.host_epoch};
  await host.locator('#ktv-host-approve:not([hidden])').waitFor();
  await host.locator('#cast-submit').click();
  await host.waitForFunction(()=>document.querySelector('#cast-error:not([hidden])')?.textContent===t('ktv.error.check_not_ready'));
  assert.deepEqual(checks,[]);
  await host.locator('#ktv-host-approve').click();
  await waitFor(async()=>(await server.api('/api/ktv/host')).session.status==='accepted','Host approval');
  await send('ktv.scan.submit',{...binding,url:roomQr(tv.base)});
  await host.locator('#ktv-host-load-authorization:not([hidden])').click();
  await host.waitForFunction(()=>document.querySelector('#ktv-host-authorization-url').value.length>0);

  // A rendered candidate can become invalid while the room projection is
  // still visible. An authoritative refresh should restore the valid binding.
  await host.evaluate(()=>{
    state.data.ktv_assistance={...state.data.ktv_assistance,candidate_owned:false};
    window.BilikaraCast.sync(state.data.cast_connection);
    document.querySelector('#cast-submit').click();
  });
  await host.waitForFunction(()=>document.querySelector('#cast-error:not([hidden])')?.textContent===t('ktv.error.scan_required'));
  assert.equal(await host.locator('#ktv-host-authorization-url').inputValue(),'');
  await host.locator('#ktv-host-load-authorization:not([hidden])').waitFor();
  assert.deepEqual(checks,[]);

  await host.route('**/api/ktv/host',async route=>{
    if(route.request().method()==='POST'&&route.request().postDataJSON()?.operation==='check')await send('ktv.scan.cancel',binding);
    await route.continue();
  });
  await host.locator('#cast-submit').click();
  await host.waitForFunction(()=>document.querySelector('#cast-error:not([hidden])')?.textContent===t('ktv.error.stale'));
  assert.deepEqual(checks,['/api/ktv/host']);
  assert.equal(await host.locator('#cast-submit').isHidden(),true,'the retired grant cannot leave a stale check action');
  assert.deepEqual(tv.state.actions,[]);
});

for(const [engine,nativeOutput] of [[chromium,false],[webkit,false],[chromium,true]])test(
  `${engine.name()} non-loopback HTTP LAN imports QR and pastes DLNA${nativeOutput?' with native output handoff':' without live camera or Internet Remote'}`,
  {skip:process.platform!=='linux'||(nativeOutput&&!process.env.BILIKARA_TEST_LIBAV_COMPANION),timeout:120000},async t=>{
  const {server}=await startHost(t,desktop),tv=await receiver(t),ip=new URL(tv.base).hostname,lanBase=server.base.replace('127.0.0.1',ip);
  const client=new HttpClient(lanBase);await client.request('/remote');await client.api('/api/remote-identity/register',{name:'示例手机'});
  const browser=await engine.launch();t.after(()=>browser.close());const context=await browser.newContext({viewport:{width:393,height:844},hasTouch:true});
  await context.addCookies([...client.cookies].map(([name,value])=>({name,value,url:lanBase})));
  const bodies=[],errors=[];await context.addInitScript(()=>{localStorage.setItem('bilikara.update.automatic','false');localStorage.setItem('bilikara.cast.view','scan');});
  await context.route('**/*',route=>new URL(route.request().url()).origin===lanBase?route.continue():route.abort());
  const page=await context.newPage();page.on('pageerror',e=>errors.push(e.message));page.on('request',r=>{if(r.postData())bodies.push(r.postData());});
  const hc=await browserContext(t,engine,server,{host:true}),host=await hc.newPage();host.on('pageerror',e=>errors.push(e.message));
  await host.goto(server.base);await host.waitForFunction(()=>state.hasValidStateResponse&&window.BilikaraCast);
  await host.evaluate(()=>setLanguage('zh'));
  assert.equal(await host.locator('#cast-modal').isVisible(),false);
  await page.goto(lanBase+'/remote');await page.waitForFunction(()=>state.data&&state.eventSource&&window.BilikaraKtvRemote);assert.equal(await page.evaluate(()=>isSecureContext),false);
  await page.evaluate(()=>setLanguage('zh'));
  await page.locator('#remote-menu-toggle').click();await page.locator('#ktv-menu-toggle').click();
  await page.locator('#ktv-menu-scan').waitFor({state:'visible'});assert.equal(await page.locator('#ktv-menu-scan').isEnabled(),true);
  assert.doesNotMatch(await page.locator('#ktv-menu-guidance').textContent(),/HTTPS/);
  const approve=async()=>{
    const pending=await waitFor(async()=>{const x=await server.api('/api/ktv/host');return x.session?.status==='approval_pending'&&x;},'LAN request awaits explicit Host approval');
    assert.ok(pending.session.request_id);
    assert.equal(await page.locator('#ktv-scanner').isVisible(),false);
    await host.locator('#cast-modal').waitFor({state:'visible'});
    // The dialog may still be open from before; the request appears in it.
    await host.locator('#ktv-host-reject').waitFor({state:'visible'});
    assert.equal(await host.locator("#ktv-host-cancel").isVisible(),false);
    await shot(host,`host-scan-approval-${engine.name()}`);
    await host.locator('#ktv-host-approve').click();
    await page.locator('#ktv-scanner').waitFor({state:'visible'});
    assert.equal(await page.locator('#ktv-capture').isEnabled(),true,'the unified action uses the system picker on HTTP');
    assert.equal(await page.locator('#ktv-photo,#ktv-camera-guidance').count(),0);
    assert.equal(await page.locator('#ktv-session-status').isVisible(),false,'Host approval is not repeated after acceptance');
    assert.deepEqual(await page.locator('#ktv-remote-modal > .ktv-actions > button:visible').allTextContents(),['取消本次协助']);
    assert.equal(await page.locator('#ktv-photo-fallback').isVisible(),true);
    assert.equal(await page.locator('#ktv-import').isEnabled(),true);
    assert.equal(await page.locator('#ktv-menu-resume').isVisible(),false);
    await host.locator('#cast-close').click();
  };
  if(nativeOutput){
    const selected=await server.api('/api/player/output',{target:'native',experimental:true});
    assert.equal(selected.media_output.target,'native');
    assert.equal(selected.cast_connection.connected,false);
  }
  await page.locator('#ktv-menu-scan').click();await approve();
  assert.equal(await page.locator('#ktv-capture-input').getAttribute('capture'),'environment');
  await page.locator('#ktv-remote-modal .remote-info-button').click();
  await page.locator('#ktv-transport-info').waitFor({state:'visible'});
  assert.match(await page.locator('#ktv-secure-fallback').innerText(),/HTTP.*未加密/);
  await shot(page,`http-lan-help-${engine.name()}`,'#ktv-remote-modal');
  await page.keyboard.press('Escape');assert.equal(await page.locator('#ktv-remote-modal').isVisible(),true);
  const code=qrcode(0,'M');code.addData(roomQr(tv.base));code.make();
  await shot(page,`scanner-http-lan-${engine.name()}`,'#ktv-remote-modal');
  assert.equal(await page.locator('#ktv-remote-title').innerText(),'投屏设备');
  assert.equal(await page.locator('#ktv-scan-view #ktv-import').getAttribute('aria-label'),'导入图片');
  assert.equal(await page.locator('#ktv-import').innerText(),'');
  assert.equal(await page.locator('.ktv-scan-reticle').count(),0);
  const gallery=await page.locator('#ktv-import').evaluate(n=>{const r=n.getBoundingClientRect(),s=getComputedStyle(n);return [r.width,r.height,s.borderRadius];});
  assert.deepEqual(gallery,[44,44,'14px']);
  const choosing=page.waitForEvent('filechooser');
  await page.locator(engine===chromium?'#ktv-capture':'#ktv-import').click();
  await (await choosing).setFiles({name:'private-image.svg',mimeType:'image/svg+xml',buffer:Buffer.from(code.createSvgTag({cellSize:4,margin:24,scalable:false}))});
  await page.locator('#ktv-authorization').waitFor({state:'visible'});
  // The live state can show this part before the answer with the link is there.
  await page.locator('#ktv-authorization-url').waitFor({state:'visible'});
  assert.equal(await page.locator('#ktv-authorization-url').inputValue(),roomQr(tv.base));
  assert.equal((await roomState(server)).connected,false);
  // A receiver that does not connect: what the Host, the phone and the receiver know of it.
  const connected=label=>waitFor(async()=>(await roomState(server)).connected,label).catch(async error=>{const s=await server.api('/api/state');
    assert.fail(`${error.message}: ${JSON.stringify({room:s.cast_connection,phase:s.cast.phase,busy:s.cast.busy,error:s.cast.last_error??null,output:s.media_output.last_error,
      phone:await page.locator('#ktv-remote-modal').innerText(),asked:tv.state.actions.slice(-12)})}`);});
  assert.equal((await client.request('/api/purek/prepare',{url:roomQr(tv.base)})).status,403);
  const projection=JSON.stringify(await client.api('/api/state'));
  assert.ok(!projection.includes('projection_url')&&!projection.includes('synthetic-ktv-private'));
  if(nativeOutput)assert.equal((await server.api('/api/state')).media_output.target,'native','scanning preserves the native output');
  await page.locator('#ktv-check').click();await connected('LAN authorized receiver check');
  if(nativeOutput)assert.equal((await server.api('/api/state')).media_output.requested_target,'cast');
  await page.waitForFunction(()=>document.querySelector('#ktv-authorization-url').value==='');
  await shot(page,`http-lan-authorized-${engine.name()}`,'#ktv-remote-modal');
  await page.locator('#ktv-remote-close').click();
  await page.locator('#remote-menu-toggle').click();await page.locator('#ktv-menu-toggle').click();
  await page.locator('#ktv-menu-scan').waitFor({state:'hidden'});
  await openCastMenu(host);await host.locator('#cast-open').scrollIntoViewIfNeeded();
  // The menu manages the device; Disconnect is in the dialog.
  await host.waitForFunction(()=>document.querySelector('#cast-open').textContent===t('cast.menuManage'));
  await host.locator('#cast-open').click();
  const disconnect=host.locator('#cast-modal button:visible',{hasText:await host.evaluate(()=>t('cast.disconnect'))});
  await disconnect.waitFor();
  await shot(host,`host-device-disconnect-${engine.name()}`);
  await disconnect.click();
  await page.locator('#ktv-menu-scan').waitFor({state:'visible'});
  assert.equal(await page.locator('#ktv-menu-scan').isEnabled(),true,'Host disconnect reopens the Remote entry through SSE');
  await page.locator('#ktv-menu-scan').click();await approve();
  await page.locator('#ktv-advanced').evaluate(n=>{n.open=true;});
  await page.locator('#ktv-room-url').fill(tv.description);
  const before=tv.state.actions.filter(x=>x==='SetDeviceAuthorization').length;
  await page.locator('#ktv-submit-url').click();await page.locator('#ktv-check').waitFor({state:'visible'});
  await page.locator('#ktv-check').click();await connected('LAN pasted DLNA connects');
  assert.equal(tv.state.actions.filter(x=>x==='SetDeviceAuthorization').length,before);
  assert.ok(bodies.some(body=>body.includes('ktv.scan.submit')));
  assert.ok(bodies.every(body=>!body.includes('private-image.svg')&&!body.includes('pixels')&&!body.includes('image/svg')&&!body.includes('data:image')));
  assert.equal(await page.evaluate(()=>[localStorage,sessionStorage].some(storage=>Object.keys(storage).some(key=>/synthetic-ktv-private|projection_url/.test(storage.getItem(key)||'')))),false);
  assert.equal(await page.locator('#ktv-camera-preview').evaluate(n=>n.srcObject),null);assert.deepEqual(errors,[]);
});

// A phone browser that moves the Remote page to another App (WeChat for the
// official authorization) hides the page and loses its event stream. Rust keeps
// the presence and session through a bounded away grace; the same live page
// rebinds on return and reports its check. Expiry is covered by Rust unit tests.
async function awayAssistance(t){
  const {server}=await startHost(t,desktop),tv=await receiver(t);
  const hc=await browserContext(t,chromium,server,{host:true}),host=await hc.newPage(),errors=[];
  host.on('pageerror',e=>errors.push(e.message));await host.goto(server.base);await host.waitForFunction(()=>state.hasValidStateResponse&&window.BilikaraCast);
  await host.evaluate(()=>setLanguage('zh'));
  const client=new HttpClient(server.base);await client.request('/remote');await client.api('/api/remote-identity/register',{name:'Phone'});
  const rc=await browserContext(t,chromium,server);await rc.addCookies([...client.cookies].map(([name,value])=>({name,value,url:server.base})));
  const remote=await rc.newPage();remote.on('pageerror',e=>errors.push(e.message));
  await remote.goto(server.base+'/remote');await remote.waitForFunction(()=>state.data&&state.eventStreamHealthy&&window.BilikaraKtvRemote);
  await remote.evaluate(()=>setLanguage('zh'));
  const connection=await waitFor(async()=>(await server.api('/api/ktv/host')).devices[0]?.connection_id,'Remote presence');
  await server.api('/api/ktv/host',{operation:'invite',connection_id:connection});
  await remote.locator('#ktv-accept').click();await remote.locator('#ktv-scanner:not([hidden])').waitFor();
  await remote.locator('#ktv-advanced summary').click();await remote.locator('#ktv-room-url').fill(roomQr(tv.base));await remote.locator('#ktv-submit-url').click();
  await remote.locator('#ktv-authorization:not([hidden])').waitFor();
  const request=(await server.api('/api/ktv/host')).session.request_id;
  await openCastMenu(host);await host.locator('#cast-open').click();await host.locator('#ktv-host-session').waitFor({state:'visible'});
  return {server,tv,host,remote,connection,request,errors};
}
// Leave for another App: hide the page, cut its stream and keep it from
// reconnecting while the browser is in the background.
async function leave(server,remote,{beacon=true}={}){
  if(!beacon)await remote.route('**/api/ktv/away',route=>route.abort());
  await remote.route('**/api/events**',route=>route.abort());
  await remote.evaluate(()=>{
    Object.defineProperty(document,'visibilityState',{configurable:true,get:()=>'hidden'});
    Object.defineProperty(document,'hidden',{configurable:true,get:()=>true});
    document.dispatchEvent(new Event('visibilitychange'));
    const source=state.eventSource;source.close();source.dispatchEvent(new Event('error'));
  });
  await waitFor(async()=>(await server.api('/api/state')).remote_access?.connected_count===0,'Host observed the lost Remote stream');
}
// Return: visible again; a stream frozen in the background is dead and
// reconnects at once with the new foreground sequence.
async function returnToPage(remote){
  await remote.evaluate(()=>{
    const source=state.eventSource;if(source&&source.readyState!==2){source.close();source.dispatchEvent(new Event('error'));}
    delete document.visibilityState;delete document.hidden;document.dispatchEvent(new Event('visibilitychange'));
  });
}
const reconnectingText=remote=>remote.evaluate(()=>t('ktv.session.reconnecting'));

test('chromium LAN Remote moved to another App keeps its assistance and reports the check after returning',{skip:process.platform!=='linux',timeout:150000},async t=>{
  const {server,tv,host,remote,connection,request,errors}=await awayAssistance(t);
  // The hide beacon is lost: the Host learns from the stream alone.
  await leave(server,remote,{beacon:false});
  // Formerly the session became "disconnected" within seconds of this point.
  await new Promise(resolve=>setTimeout(resolve,8000));
  const away=await server.api('/api/ktv/host');
  assert.equal(away.session.request_id,request);assert.equal(away.session.status,'authorization_pending');
  assert.equal(away.session.remote_presence,'away');assert.equal(away.session.end_reason,undefined,'no end reason while the session is kept');
  assert.equal(away.candidate_owned,true,'the staged candidate survives the away grace');
  assert.deepEqual(away.devices,[],'an away page is not offered for new invitations');
  assert.ok((await roomState(server)).room_name,'the staged room is kept');
  await host.waitForFunction(()=>document.querySelector('#ktv-host-session').textContent===t('ktv.session.remoteAway'));
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),true,'the Remote keeps its assistance dialog');
  assert.equal(await remote.locator('#ktv-session-status').textContent(),await reconnectingText(remote));
  assert.equal(await remote.locator('#ktv-check').isDisabled(),true,'no request is sent while the stream is lost');
  // Still hidden, the browser's own retry reconnects the stream in the
  // background: its background sequence keeps the page away.
  await remote.unroute('**/api/events**');
  await waitFor(async()=>(await server.api('/api/state')).remote_access?.connected_count===1,'background stream retry',30000);
  const background=await server.api('/api/ktv/host');
  assert.equal(background.session.connection_id,connection);assert.equal(background.session.remote_presence,'away','a background stream does not mark the page visible');
  assert.deepEqual(background.devices,[]);
  // Return while every status read fails: the reconnecting foreground stream
  // alone carries the visible sequence, and the page keeps its connection.
  let failedReads=0;
  await remote.route('**/api/ktv/remote',route=>{failedReads++;return route.fulfill({status:503,contentType:'application/json',body:JSON.stringify({ok:false,code:'unavailable',error:'fixture'})});});
  await returnToPage(remote);
  await waitFor(async()=>(await server.api('/api/ktv/host')).session?.remote_presence==='connected','the foreground stream rebinds',15000);
  await waitFor(()=>failedReads>0,'a failed foreground status read');
  const back=await server.api('/api/ktv/host');
  assert.equal(back.session.request_id,request);assert.equal(back.session.connection_id,connection,'the same presence, not a new connection');
  await remote.waitForFunction(()=>!document.querySelector('#ktv-check').disabled&&!document.querySelector('#ktv-check').hidden);
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),true,'failed reads do not close the assistance');
  await host.waitForFunction(()=>document.querySelector('#ktv-host-session').textContent===t('ktv.session.authorization_pending'));
  await remote.unroute('**/api/ktv/remote');
  await remote.locator('#ktv-check').click();
  await waitFor(async()=>(await roomState(server)).connected,'the returned Remote reports its check');
  assert.equal(tv.state.authorized,true);
  assert.equal((await server.api('/api/ktv/host')).session.status,'completed');
  assert.deepEqual(errors,[]);
});

test('chromium LAN Remote keeps a rebound connection when a status read fails after the stream returns',{skip:process.platform!=='linux',timeout:150000},async t=>{
  const {server,tv,remote,connection,request,errors}=await awayAssistance(t);
  await leave(server,remote);
  assert.equal((await server.api('/api/ktv/host')).session.remote_presence,'away');
  // Hold the first foreground status read; let the stream rebind first.
  let release,held=false;const gate=new Promise(resolve=>{release=resolve;});
  await remote.route('**/api/ktv/remote',async route=>{if(held)return route.continue();held=true;await gate;
    return route.fulfill({status:503,contentType:'application/json',body:JSON.stringify({ok:false,code:'unavailable',error:'fixture'})});});
  await remote.unroute('**/api/events**');
  await returnToPage(remote);
  await waitFor(()=>held,'the foreground status read is held');
  await waitFor(async()=>(await server.api('/api/ktv/host')).session?.remote_presence==='connected','the stream rebinds first',15000);
  await remote.waitForFunction(()=>!document.querySelector('#ktv-check').disabled&&!document.querySelector('#ktv-check').hidden);
  // The late failure arrives after the rebind.
  release();await new Promise(resolve=>setTimeout(resolve,1500));
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),true,'a late failed read does not retire the rebound connection');
  assert.equal(await remote.locator('#ktv-check').isDisabled(),false);
  assert.equal((await server.api('/api/ktv/host')).session.connection_id,connection);
  await remote.unroute('**/api/ktv/remote');
  // Later frames for the same connection are still accepted.
  await remote.locator('#ktv-check').click();
  await waitFor(async()=>(await roomState(server)).connected,'the Remote reports its check after the late failure');
  assert.equal((await server.api('/api/ktv/host')).session.request_id,request);
  await remote.waitForFunction(()=>document.querySelector('#ktv-session-status').textContent!==t('ktv.session.reconnecting'));
  assert.equal(tv.state.authorized,true);assert.deepEqual(errors,[]);
});

test('chromium LAN Remote names a Host cancellation during its away grace instead of an expiry',{skip:process.platform!=='linux',timeout:150000},async t=>{
  const {server,host,remote,connection,request,errors}=await awayAssistance(t);
  await remote.locator('#remote-toast-message').evaluate(message=>{
    const toast=message.closest('#app-toast');
    window.__toasts=[];
    new MutationObserver(()=>{
      if(!toast.classList.contains('hidden')&&message.textContent)__toasts.push(message.textContent);
    }).observe(toast,{subtree:true,childList:true,characterData:true,attributes:true,attributeFilter:['class']});
  });
  await leave(server,remote);
  const snapshot=await waitFor(async()=>{
    const view=await server.api('/api/ktv/host');
    return view.session?.request_id===request&&view.session.remote_presence==='away'&&view;
  },'the assistance is in its away grace before the Host cancels');
  await server.api('/api/ktv/host',{operation:'cancel',request_id:request,host_epoch:snapshot.host_epoch});
  await host.waitForFunction(()=>document.querySelector('#ktv-host-session').textContent===t('ktv.session.canceled'));
  await remote.unroute('**/api/events**');
  await returnToPage(remote);
  const [cancelled,expired]=await remote.evaluate(()=>[t('ktv.error.host_cancelled'),t('ktv.error.away_expired')]);
  await remote.waitForFunction(text=>__toasts.includes(text),cancelled,{timeout:15000});
  assert.ok(!(await remote.evaluate(()=>__toasts)).includes(expired),'a Host cancellation is not reported as an expiry');
  const rebound=await waitFor(async()=>(await server.api('/api/ktv/host')).devices[0]?.connection_id,'the returning page is registered');
  assert.notEqual(rebound,connection,'the returning page has a new connection');
  assert.equal(await remote.locator('#ktv-remote-modal').evaluate(n=>n.open),false);
  assert.deepEqual(errors,[]);
});
