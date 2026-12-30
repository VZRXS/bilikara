// Every scan entry routes a LeBo H5 casting link (https://h5.hpplay.com.cn/…)
// to an open-link handoff, never to Pure K pairing or "use Pure K" guidance.
// Host and Remote run their production modules; HTTP and native shells are fixtures.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {chromium} from 'playwright';
import {openManage,read,dictionary,installCameraFixture,secureFixtureOrigin} from './cast_browser_support.mjs';

// Synthetic code with the real LeBo structure; the scene value is fake.
const LEBO='https://h5.hpplay.com.cn/webapps/h5/mapp/#/qrCode?L=1&from=lebo&wr=1&scene=fixtureScene0';
const PURE_K=/纯\s*K|Pure K|純\s*K/;
const pairing=calls=>calls.filter(call=>['/api/purek/prepare','/api/purek/decode','/api/cast/connect'].includes(call.path));

async function hostCard(page,language){
  const card=await page.locator('#ktv-host-qr-result').evaluate(node=>{
    const r=node.getBoundingClientRect();
    return {visible:!node.hidden&&r.width>0&&r.height>0,text:node.innerText,
      hint:!node.querySelector('#ktv-host-qr-hint').hidden&&node.querySelector('#ktv-host-qr-hint').getBoundingClientRect().height>0};
  });
  assert.equal(card.visible,true,'open-link card is rendered');
  assert.equal(card.hint,true,'LeBo guidance line is rendered');
  assert.ok(card.text.includes('https://h5.hpplay.com.cn'),card.text);
  assert.ok(card.text.includes(dictionary[language]['qr.leboHint']),card.text);
  assert.doesNotMatch(card.text,PURE_K);
  assert.equal(await page.locator('#ktv-host-qr-open').isVisible(),true);
  assert.equal(await page.locator('#cast-error').isVisible(),false);
}

test('desktop Host: a pasted LeBo H5 link shows the open-link card and opens it in the system browser', async t => {
  for(const language of ['zh','en','ja']){
    const page=await openManage(t,{platform:'desktop',width:700,language});
    await page.evaluate(()=>{
      document.documentElement.dataset.nativeHost='true';
      window.BilikaraDesktopPlatform={openExternal:async url=>{fixture.calls.push({openExternal:url});}};
    });
    await page.locator('#cast-dlna-entry > summary').click();
    await page.locator('#cast-dlna-url').fill(LEBO);
    await page.locator('#cast-dlna-connect').click();
    await hostCard(page,language);
    assert.deepEqual(await page.evaluate(()=>fixture.calls),[],'no pairing or receiver request');
    await page.locator('#ktv-host-qr-open').click();
    await page.waitForFunction(()=>fixture.calls.length>0);
    assert.deepEqual(await page.evaluate(()=>fixture.calls),[{openExternal:LEBO}]);
    assert.equal(await page.locator('#ktv-host-qr-result').isVisible(),false);
  }
});

test('desktop Host: a LAN DLNA description address still takes the direct receiver path', async t => {
  const page=await openManage(t,{platform:'desktop',width:700,language:'zh'});
  await page.locator('#cast-dlna-entry > summary').click();
  await page.locator('#cast-dlna-url').fill('http://192.168.1.20:8200/description.xml');
  await page.locator('#cast-dlna-connect').click();
  await page.waitForFunction(()=>fixture.calls.length>0);
  assert.deepEqual(await page.evaluate(()=>fixture.calls.map(call=>call.path)),['/api/purek/prepare']);
  assert.equal(await page.locator('#ktv-host-qr-result').isVisible(),false);
});

test('mobile Host: a scanned LeBo H5 code shows the open-link card with guidance and no pairing', async t => {
  const page=await openManage(t,{platform:'android',width:390,language:'zh'});
  await page.evaluate(lebo=>{
    document.documentElement.dataset.nativeHost='true';
    window.BilikaraAndroidPlatform={openQrWebLink:async url=>{fixture.calls.push({openQr:url});return{opened:true};}};
    return fixtureDecode(lebo);
  },LEBO);
  await hostCard(page,'zh');
  assert.deepEqual(pairing(await page.evaluate(()=>fixture.calls)),[]);
  await page.locator('#ktv-host-qr-open').click();
  await page.waitForFunction(()=>fixture.calls.length>0);
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{openQr:LEBO}]);
});

test('mobile Host: a LeBo app-scheme code gets neutral app guidance, never Pure K, and no pairing', async t => {
  for(const language of ['zh','en','ja']){
    const page=await openManage(t,{platform:'android',width:390,language});
    await page.evaluate(()=>{fixture.qrCodes['lelink:']='purek_qr_lebo';return fixtureDecode('lelink://pair?token=fixture');});
    const error=await page.locator('#cast-error').innerText();
    assert.equal(error,dictionary[language]['cast.receiverError.qr_lebo']);
    assert.doesNotMatch(error,PURE_K);
    assert.equal(await page.locator('#ktv-host-qr-open').isVisible(),false);
    assert.deepEqual(pairing(await page.evaluate(()=>fixture.calls)),[]);
  }
});

test('every vendor guidance string avoids Pure K and points to Find devices', () => {
  for(const [language,labels] of Object.entries(dictionary)){
    for(const key of ['cast.receiverError.qr_lebo','cast.receiverError.qr_youzi','cast.receiverError.qr_dangbei','qr.leboHint']){
      assert.ok(labels[key],`${language} ${key}`);
      assert.doesNotMatch(labels[key],PURE_K,`${language} ${key}`);
      assert.ok(labels[key].includes(labels['cast.discover']),`${language} ${key} names ${labels['cast.discover']}`);
    }
  }
});

test('mobile Host: a pasted LeBo H5 link in the manual field shows the card and opens through the native bridge', async t => {
  const page=await openManage(t,{platform:'android',width:390,language:'zh'});
  await page.evaluate(()=>{
    document.documentElement.dataset.nativeHost='true';
    window.BilikaraAndroidPlatform={openQrWebLink:async url=>{fixture.calls.push({openQr:url});return{opened:true};}};
  });
  await page.locator('#cast-dlna-entry > summary').click();
  await page.locator('#cast-dlna-url').fill(LEBO);
  await page.locator('#cast-dlna-connect').click();
  await hostCard(page,'zh');
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[]);
  await page.locator('#ktv-host-qr-open').click();
  await page.waitForFunction(()=>fixture.calls.length>0);
  assert.deepEqual(await page.evaluate(()=>fixture.calls),[{openQr:LEBO}]);
});

test('mobile Host: real camera and photo import of a LeBo H5 code reach the open-link card', async t => {
  // Camera: Manage opens the production scanner on the canvas camera stream.
  const camera=await openManage(t,{platform:'android',width:390,language:'zh',realScanner:true,cameraQr:LEBO});
  await camera.waitForFunction(()=>!document.getElementById('ktv-host-qr-result').hidden,null,{timeout:15000});
  assert.ok(await camera.evaluate(()=>fixtureCameraCalls)>=1);
  await hostCard(camera,'zh');
  assert.deepEqual(pairing(await camera.evaluate(()=>fixture.calls)),[]);
  // Photo import: the production gallery input and image decoder.
  const imported=await openManage(t,{platform:'android',width:390,language:'zh',realScanner:true});
  await imported.evaluate(async lebo=>{
    const input=document.getElementById('ktv-host-image-input'),data=new DataTransfer();
    data.items.add(await fixtureQrFile(lebo));input.files=data.files;input.dispatchEvent(new Event('change'));
  },LEBO);
  await imported.waitForFunction(()=>!document.getElementById('ktv-host-qr-result').hidden,null,{timeout:15000});
  await hostCard(imported,'zh');
  assert.deepEqual(pairing(await imported.evaluate(()=>fixture.calls)),[]);
});

test('LeBo handoff boundary: other hpplay pages keep the ordinary web or Rust path', async t => {
  const page=await openManage(t,{platform:'android',width:390,language:'zh'});
  await page.evaluate(()=>fixtureDecode('https://www.hpplay.com.cn/help'));
  assert.equal(await page.locator('#ktv-host-qr-open').isVisible(),true,'ordinary web card');
  assert.equal(await page.locator('#ktv-host-qr-hint').isVisible(),false,'no LeBo casting guidance');
  await page.locator('#cast-dlna-entry > summary').click();
  await page.locator('#cast-dlna-url').fill('http://h5.hpplay.com.cn:8080/webapps/h5/mapp/#/qrCode?scene=fixture');
  await page.locator('#cast-dlna-connect').click();
  await page.waitForFunction(()=>fixture.calls.length>0);
  assert.deepEqual(await page.evaluate(()=>fixture.calls.map(call=>call.path)),['/api/purek/prepare'],'Rust still validates it');
});

// Remote assistance: the production KTV dialog markup, scanner and Remote module.
const remoteHtml=read('remote.html');
const slice=(start,end)=>{const a=remoteHtml.indexOf(start),b=remoteHtml.indexOf(end,a);assert.ok(a>=0&&b>a,start);return remoteHtml.slice(a,b+end.length);};
const CONNECTION='a'.repeat(64),REQUEST='b'.repeat(64);
const frame=(revision,status)=>({connection_id:CONNECTION,host_epoch:'fixture',revision,room:{status:'disconnected'},
  capabilities:{scan:true,submit:true,resume:false},session:{request_id:REQUEST,connection_id:CONNECTION,status,remaining_seconds:120,kind:'scan'}});
// Rust's answer to the bound cancel: the same request, now canceled.
const defaultReply=request=>request.operation==='ktv.scan.cancel'?{ok:true,data:frame(3,'canceled')}:{ok:false,code:'purek_qr_invalid'};
async function openRemote(t,{language='zh',mode='lan',hostReply=defaultReply,cameraQr=null}={}){
  const browser=await chromium.launch({headless:true});t.after(()=>browser.close());
  const page=await browser.newPage({viewport:{width:393,height:844},hasTouch:true});
  if(cameraQr!==null)await secureFixtureOrigin(page);
  const errors=[];page.on('pageerror',error=>errors.push(error.message));t.after(()=>assert.deepEqual(errors,[]));
  await page.setContent(`<html><head><style>${['accent-palette.css','remote.css','ui-surfaces.css','ktv-remote.css'].map(read).join('\n')}</style></head>
    <body><div id="remote-menu-panel">${slice('<section class="remote-menu-section" aria-labelledby="ktv-menu-title">','</section>')}</div>
    <button id="remote-menu-toggle"></button>${slice('<dialog id="ktv-remote-modal"','</dialog>')}</body></html>`);
  await page.exposeFunction('fixtureHostReply',request=>hostReply(request));
  await page.evaluate(({dictionary,language,mode})=>{
    window.state={clientId:'fixture-client'};window.fixturePosts=[];window.fixtureBodies=[];
    window.t=(key,values={})=>Object.entries(values).reduce((text,[name,value])=>text.replaceAll(`{${name}}`,String(value)),dictionary[language][key]||key);
    window.setFormMessage=()=>{};window.setRemoteMenuOpen=()=>{};window.closeRemoteContextualInfo=()=>{};window.trapFocusWithin=()=>{};
    // LAN posts over HTTP; the public Remote's transport maps the same POST to its DataChannel.
    window.clientHeaders=headers=>headers;window.BilikaraRemoteTransport={mode};
    window.fetch=async(path,init)=>{
      fixtureBodies.push(init.body);const body=JSON.parse(init.body);fixturePosts.push(body.request.operation);
      const payload=await fixtureHostReply(body.request);
      return {ok:payload.ok,json:async()=>payload};
    };
    document.querySelectorAll('[data-i18n]').forEach(node=>{node.textContent=t(node.dataset.i18n);});
  },{dictionary,language,mode});
  if(cameraQr!==null)await installCameraFixture(page,cameraQr);
  await page.addScriptTag({content:read('export-guard.js')});
  await page.addScriptTag({content:read('ktv-scanner.js')});
  await page.addScriptTag({content:read('ktv-remote.js')});
  // Rust's accepted invitation, delivered on the private stream.
  await page.evaluate(([pending,accepted])=>{BilikaraKtvRemote.presence(pending);BilikaraKtvRemote.presence(accepted);},[frame(1,'pending'),frame(2,'accepted')]);
  await page.locator('#ktv-advanced > summary').click();
  return page;
}
async function remoteCard(page,language){
  await page.waitForFunction(()=>!document.getElementById('ktv-qr-web').hidden,null,{timeout:15000});
  await page.waitForFunction(()=>!document.querySelector('#ktv-remote-modal [aria-busy="true"]'));
  // Measure the settled dialog, not its opening motion.
  await page.evaluate(()=>Promise.allSettled(document.getAnimations().filter(a=>a.effect?.getTiming().iterations!==Infinity).map(a=>a.finished)));
  const card=await page.locator('#ktv-qr-web').evaluate(node=>{
    const open=node.querySelector('#ktv-qr-web-open'),r=open.getBoundingClientRect();
    return {visible:node.getBoundingClientRect().height>0,text:node.innerText,href:open.getAttribute('href'),target:open.target,rel:open.rel,
      openSize:[r.width,r.height],hint:!node.querySelector('#ktv-qr-web-hint').hidden};
  });
  assert.equal(card.visible,true);
  assert.equal(card.href,LEBO);
  assert.equal(card.target,'_blank');assert.match(card.rel,/noopener/);
  assert.ok(card.openSize[0]>0&&card.openSize[1]>=44,JSON.stringify(card.openSize));
  assert.equal(card.hint,true);
  assert.ok(card.text.includes(dictionary[language]['qr.leboHint']),card.text);
  assert.doesNotMatch(card.text,PURE_K);
  assert.equal(await page.locator('#ktv-remote-error').isVisible(),false);
  // Only the bound cancel reaches the Host; the LeBo link never does.
  assert.deepEqual(await page.evaluate(()=>fixturePosts),['ktv.scan.cancel']);
  assert.equal(await page.evaluate(()=>fixtureBodies.some(body=>body.includes('hpplay'))),false);
}

test('Remote assistance: a LeBo H5 code opens on the phone and is never submitted to the Host', async t => {
  for(const language of ['zh','en','ja']){
    const page=await openRemote(t,{language});
    await page.locator('#ktv-room-url').fill(LEBO);
    await page.locator('#ktv-submit-url').click();
    await remoteCard(page,language);
  }
});

for(const mode of ['lan','internet'])
test(`${mode==='lan'?'LAN':'public'} Remote handoff ends the assistance and re-enables Find devices on the desktop Host`, async t => {
  const host=await openManage(t,{platform:'desktop',width:700,language:'zh'});
  const session=status=>({host_epoch:'fixture',revision:status==='accepted'?6:7,devices:[],session:{request_id:REQUEST,connection_id:CONNECTION,status,kind:'scan',remaining_seconds:120}});
  await host.evaluate(value=>fixture.update({ktv_assistance:value}),session('accepted'));
  assert.equal(await host.locator('#cast-discover').isDisabled(),true,'an accepted assistance blocks Find devices');
  // The Host's Rust state follows the Remote's bound cancel.
  const remote=await openRemote(t,{mode,hostReply:async request=>{
    if(request.operation!=='ktv.scan.cancel')return {ok:false,code:'ktv_stale'};
    assert.deepEqual(Object.keys(request).sort(),['host_epoch','operation','request_id']);
    await host.evaluate(value=>fixture.update({ktv_assistance:value}),session('canceled'));
    return {ok:true,data:frame(3,'canceled')};
  }});
  await remote.locator('#ktv-room-url').fill(LEBO);
  await remote.locator('#ktv-submit-url').click();
  await remoteCard(remote,'zh');
  assert.equal(await remote.locator('#ktv-cancel-session').isVisible(),false,'nothing left to cancel');
  assert.equal(await remote.locator('#ktv-qr-web-open').isVisible(),true,'the card survives the canceled frame');
  assert.equal(await host.locator('#cast-discover').isEnabled(),true,'Find devices is available again');
  assert.equal(await host.locator('#cast-discover').innerText(),dictionary.zh['cast.discover']);
});

test('Remote assistance: real camera and photo import of a LeBo H5 code reach the open-link card', async t => {
  const camera=await openRemote(t,{cameraQr:LEBO});
  await camera.locator('#ktv-capture').click();
  await remoteCard(camera,'zh');
  assert.ok(await camera.evaluate(()=>fixtureCameraCalls)>=1);
  const imported=await openRemote(t,{cameraQr:''});
  await imported.evaluate(async lebo=>{
    const input=document.getElementById('ktv-image-input'),data=new DataTransfer();
    data.items.add(await fixtureQrFile(lebo));input.files=data.files;input.dispatchEvent(new Event('change'));
  },LEBO);
  await remoteCard(imported,'zh');
});

for(const [label,raw] of [['Pure K codes','http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678'],
  ['unrelated or look-alike web links','https://wx.chunk.cn.example.com/projection/login'],
  ['other hpplay pages','https://www.hpplay.com.cn/help']])
test(`Remote assistance: ${label} are still submitted to the Host for Rust validation`, async t => {
  const page=await openRemote(t,{hostReply:()=>({ok:false,code:'ktv_stale'})});
  await page.locator('#ktv-room-url').fill(raw);
  await page.locator('#ktv-submit-url').click();
  await page.waitForFunction(()=>fixturePosts.length>0);
  assert.deepEqual(await page.evaluate(()=>fixturePosts),['ktv.scan.submit']);
  assert.equal(await page.locator('#ktv-qr-web').isVisible(),false);
});

for(const [scheme,vendor] of [['lelink','lebo'],['youzi','youzi'],['dangbei','dangbei']])
test(`Remote assistance: a ${scheme}: app code shows the neutral app guidance from the Host`, async t => {
  const page=await openRemote(t,{hostReply:()=>({ok:false,code:'purek_qr_'+vendor})});
  await page.locator('#ktv-room-url').fill(scheme+'://pair?token=fixture');
  await page.locator('#ktv-submit-url').click();
  await page.waitForFunction(()=>!document.getElementById('ktv-remote-error').hidden);
  const error=await page.locator('#ktv-remote-error').innerText();
  assert.equal(error,dictionary.zh['cast.receiverError.qr_'+vendor]);
  assert.doesNotMatch(error,PURE_K);
  assert.equal(await page.locator('#ktv-qr-web').isVisible(),false);
});

// Cancel confirmation and scan-stage guards for the LeBo handoff.
const pureK='http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678';
const authorizing=revision=>({...frame(revision,'authorization_pending'),candidate_owned:true,room:{status:'authorization_pending',connection_type:'purek',room_kind:'home'}});
async function homeConnectionCheck(page){
  const check=page.locator('#ktv-check');
  await check.waitFor({state:'visible'});
  assert.equal(await check.innerText(),dictionary.zh['ktv.check']);
  assert.equal(await page.locator('#ktv-authorization').isVisible(),false,'home pairing omits WeChat authorization');
}
for(const mode of ['lan','internet'])
test(`${mode==='lan'?'LAN':'public'} Remote: a failed handoff cancel is visible and later Pure K states of the request still apply`, async t => {
  const page=await openRemote(t,{mode,hostReply:request=>request.operation==='ktv.scan.cancel'?{ok:false,code:'ktv_busy'}
    :request.operation==='ktv.scan.submit'?{ok:true,data:authorizing(3)}:{ok:false,code:'ktv_stale'}});
  await page.locator('#ktv-room-url').fill(LEBO);
  await page.locator('#ktv-submit-url').click();
  await page.waitForFunction(()=>!document.getElementById('ktv-remote-error').hidden);
  const error=await page.locator('#ktv-remote-error').innerText();
  assert.equal(error,dictionary.zh['ktv.error.handoff_cancel']);
  assert.doesNotMatch(error,PURE_K);
  assert.equal(await page.locator('#ktv-qr-web-open').isVisible(),true,'the link stays available');
  assert.equal(await page.locator('#ktv-cancel-session').isVisible(),true,'the assistance can still be ended');
  // Continuing with a Pure K code: the reply and later pushes are not swallowed.
  await page.locator('#ktv-room-url').fill(pureK);
  await page.locator('#ktv-submit-url').click();
  await homeConnectionCheck(page);
  assert.deepEqual(await page.evaluate(()=>fixturePosts),['ktv.scan.cancel','ktv.scan.submit']);
  assert.equal(await page.locator('#ktv-qr-web').isVisible(),false);
  await page.evaluate(value=>BilikaraKtvRemote.presence(value),{...authorizing(4),session:{...authorizing(4).session,status:'error',error_code:'purek_authorization'}});
  assert.equal(await page.locator('#ktv-check').isVisible(),true,'a later pushed state of the same request applies');
  assert.equal(await page.locator('#ktv-remote-error').isVisible(),true);
});

for(const mode of ['lan','internet'])
test(`${mode==='lan'?'LAN':'public'} Remote: a receiver out of the Host's reach is tried again until the assistance ends`, async t => {
  const page=await openRemote(t,{mode,hostReply:request=>request.operation==='ktv.scan.cancel'?{ok:true,data:frame(7,'canceled')}:{ok:false,code:'ktv_stale'}});
  const later=page.locator('#ktv-network-retry'),error=page.locator('#ktv-remote-error');
  const show=(revision,status,fields={})=>page.evaluate(value=>BilikaraKtvRemote.presence(value),
    {...authorizing(revision),session:{...authorizing(revision).session,status,...fields}});
  const unreached={error_code:'cast_network',network_retry:true};
  await show(3,'error',unreached);
  assert.equal(await error.innerText(),dictionary.zh['cast.receiverError.network']);
  assert.equal(await later.innerText(),dictionary.zh['cast.networkRetry']);
  // The Host tries again and gets there, or not.
  await show(4,'connecting');
  assert.equal(await later.isVisible(),false);
  assert.equal(await error.isVisible(),false);
  await show(5,'error',unreached);
  assert.equal(await later.isVisible(),true);
  await page.locator('#ktv-cancel-session').click();
  await later.waitFor({state:'hidden'});
  assert.deepEqual(await page.evaluate(()=>fixturePosts),['ktv.scan.cancel']);
});

test('Remote: retrying the handoff after a failed cancel ends the assistance, and only then ignores late active frames', async t => {
  let attempts=0;
  const page=await openRemote(t,{hostReply:request=>request.operation!=='ktv.scan.cancel'?{ok:false,code:'ktv_stale'}
    :++attempts===1?{ok:false,code:'ktv_busy'}:{ok:true,data:frame(3,'canceled')}});
  for(let i=0;i<2;i++){
    await page.locator('#ktv-room-url').fill(LEBO);
    await page.locator('#ktv-submit-url').click();
    await page.waitForFunction(()=>!document.querySelector('#ktv-remote-modal [aria-busy="true"]'));
  }
  assert.deepEqual(await page.evaluate(()=>fixturePosts),['ktv.scan.cancel','ktv.scan.cancel']);
  assert.equal(await page.locator('#ktv-cancel-session').isVisible(),false);
  assert.equal(await page.locator('#ktv-remote-error').isVisible(),false);
  assert.equal(await page.locator('#ktv-qr-web-open').isVisible(),true);
  // A stale active push for the confirmed-closed request cannot reopen it.
  await page.evaluate(value=>BilikaraKtvRemote.presence(value),frame(9,'accepted'));
  assert.equal(await page.locator('#ktv-cancel-session').isVisible(),false);
});

test('Remote: a late LeBo scan callback after the request entered authorization never cancels it', async t => {
  const page=await openRemote(t,{hostReply:()=>({ok:false,code:'ktv_stale'})});
  await page.evaluate(value=>BilikaraKtvRemote.presence(value),authorizing(3));
  await homeConnectionCheck(page);
  // The scanner UI is hidden now; deliver the late callback through the same submit path.
  await page.evaluate(lebo=>{document.getElementById('ktv-room-url').value=lebo;document.getElementById('ktv-submit-url').click();},LEBO);
  await page.waitForFunction(()=>!document.querySelector('#ktv-remote-modal [aria-busy="true"]'));
  assert.deepEqual(await page.evaluate(()=>fixturePosts),[],'no cancel and no submit');
  assert.equal(await page.locator('#ktv-qr-web').isVisible(),false);
  await homeConnectionCheck(page);
});

// Same-QR suppression (115): the Host refuses an assisted Submit of the
// unchanged code with purek_qr_unchanged; the phone explains it.
test('Remote assistance: an unchanged room QR asks the phone to wait for the room code to change', async t => {
  for(const language of ['zh','en','ja']){
    const page=await openRemote(t,{language,hostReply:()=>({ok:false,code:'purek_qr_unchanged'})});
    await page.locator('#ktv-room-url').fill('http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678');
    await page.locator('#ktv-submit-url').click();
    await page.waitForFunction(()=>!document.getElementById('ktv-remote-error').hidden);
    assert.deepEqual(await page.evaluate(()=>fixturePosts),['ktv.scan.submit']);
    assert.equal(await page.locator('#ktv-remote-error').innerText(),dictionary[language]['cast.receiverError.qr_unchanged']);
  }
});

// Same-QR suppression on the assistance session (115): the Host snapshot and the
// approved Remote's private frame carry session.error_code. The rejected rescan
// keeps the candidate, status and deadline and only bumps the revision; a later
// successful submission clears the code. Only error_code drives the hint.
test('Host assistance shows the unchanged-QR hint from session.error_code without treating the session as new', async t => {
  for(const language of ['zh','en','ja']){
    const host=await openManage(t,{platform:'desktop',width:700,language});
    const hint=host.locator('#ktv-host-session-error');
    const session=(revision,error_code)=>({host_epoch:'fixture',revision,devices:[],candidate_owned:true,
      session:{request_id:REQUEST,connection_id:CONNECTION,status:'accepted',kind:'scan',remaining_seconds:120,...(error_code?{error_code}:{})}});
    await host.evaluate(value=>fixture.update({ktv_assistance:value}),session(6));
    const status=await host.locator('#ktv-host-session').innerText();
    assert.equal(await hint.isVisible(),false);
    await host.evaluate(value=>fixture.update({ktv_assistance:value}),session(7,'purek_qr_unchanged'));
    assert.equal(await hint.isVisible(),true,`${language} hint shown`);
    assert.equal(await hint.innerText(),dictionary[language]['cast.receiverError.qr_unchanged']);
    assert.equal(await host.locator('#ktv-host-session').innerText(),status,'the accepted session is unchanged');
    assert.equal(await host.locator('#ktv-host-cancel').isVisible(),true,'the same session stays cancelable');
    // Rust: a successful new code moves the session on and clears the code.
    await host.evaluate(value=>fixture.update({ktv_assistance:{...value,session:{...value.session,status:'authorization_pending'}}}),session(8));
    assert.equal(await hint.isVisible(),false,`${language} a new code clears the hint`);
  }
});

test('Remote assistance shows the unchanged-QR hint from its private frame and keeps scanning', async t => {
  for(const language of ['zh','en','ja']){
    const page=await openRemote(t,{language,cameraQr:''});
    const flag=revision=>{const accepted=frame(revision,'accepted');return {...accepted,session:{...accepted.session,error_code:'purek_qr_unchanged'}};};
    await page.evaluate(value=>BilikaraKtvRemote.presence(value,true),flag(3));
    const error=page.locator('#ktv-remote-error'),hint=dictionary[language]['cast.receiverError.qr_unchanged'];
    assert.equal(await error.isVisible(),true,`${language} hint shown`);
    assert.equal(await error.innerText(),hint);
    assert.equal(await page.locator('#ktv-scanner').isVisible(),true,'the same accepted scan continues');
    // A new local attempt replaces the hint with its own result; neither its
    // repaint nor a repeated frame of the same session brings the hint back.
    await page.evaluate(async()=>{
      const canvas=document.createElement('canvas');canvas.width=canvas.height=96;const context=canvas.getContext('2d');context.fillStyle='#fff';context.fillRect(0,0,96,96);
      const blob=await new Promise(resolve=>canvas.toBlob(resolve,'image/png'));const data=new DataTransfer();
      data.items.add(new File([blob],'blank.png',{type:'image/png'}));
      const input=document.getElementById('ktv-image-input');input.files=data.files;input.dispatchEvent(new Event('change'));
    });
    await page.waitForFunction(hint=>{const node=document.getElementById('ktv-remote-error');return !node.hidden&&node.textContent!==hint&&!document.querySelector('#ktv-remote-modal [aria-busy="true"]');},hint);
    const local=await error.innerText();
    assert.ok(local.length>0,`${language} the local failure is shown`);
    await page.evaluate(value=>BilikaraKtvRemote.presence(value,true),flag(4));
    assert.equal(await error.innerText(),local,`${language} a repeated frame keeps the newer local failure`);
    // A new submission gets its own answer from the Host.
    await page.locator('#ktv-room-url').fill('http://192.168.1.2:8080/description.xml');
    await page.locator('#ktv-submit-url').click();
    await page.waitForFunction(()=>!document.querySelector('#ktv-remote-modal [aria-busy="true"]'));
    assert.equal(await error.innerText(),dictionary[language]['cast.receiverError.qr_invalid'],`${language} the new submission shows its own result`);
    await page.evaluate(value=>BilikaraKtvRemote.presence(value,true),flag(5));
    assert.equal(await error.innerText(),dictionary[language]['cast.receiverError.qr_invalid'],`${language} an old flagged frame does not replace it`);
    // Rust: a successful new code moves the session on and clears the code.
    await page.evaluate(value=>BilikaraKtvRemote.presence(value,true),frame(6,'authorization_pending'));
    assert.equal(await error.isVisible(),false,`${language} success clears the message`);
  }
});

// The submission's own 409 purek_qr_unchanged can beat its private frame. It
// is recorded as shown for that request, so the first late flagged frame does
// not paint it back over the next attempt's result (after, or during it).
test('Remote assistance: a direct unchanged-QR reply is shown once, and its late frame never covers the next result', async t => {
  for(const [language,during] of [['zh',false],['en',false],['ja',false],['zh',true]]){
    let submits=0,releaseSecond=null;
    const page=await openRemote(t,{language,hostReply:async request=>{
      if(request.operation!=='ktv.scan.submit')return {ok:false,code:'ktv_stale'};
      submits++;
      if(submits===1)return {ok:false,code:'purek_qr_unchanged'};
      if(during)await new Promise(resolve=>{releaseSecond=resolve;});
      return {ok:false,code:'purek_qr_invalid'};
    }});
    const error=page.locator('#ktv-remote-error'),flagged={...frame(3,'accepted')};
    flagged.session={...flagged.session,error_code:'purek_qr_unchanged'};
    const url=page.locator('#ktv-room-url'),submit=page.locator('#ktv-submit-url');
    const idle=()=>page.waitForFunction(()=>!document.querySelector('#ktv-remote-modal [aria-busy="true"]'));
    await url.fill('http://conn.dolphinstar.cn/Remote?url=http://192.168.1.8:49152&token=1234abcd-5678');
    await submit.click();await idle();
    assert.equal(await error.innerText(),dictionary[language]['cast.receiverError.qr_unchanged'],`${language} direct reply`);
    await url.fill('http://192.168.1.2:8080/description.xml');
    await submit.click();
    if(during){
      await page.waitForFunction(()=>Boolean(document.querySelector('#ktv-remote-modal [aria-busy="true"]')));
      for(let i=0;i<200&&!releaseSecond;i++)await new Promise(resolve=>setTimeout(resolve,25));
      // The first flagged frame lands while the second attempt is in flight.
      await page.evaluate(value=>BilikaraKtvRemote.presence(value,true),flagged);
      releaseSecond();
      await idle();
    }else{
      await idle();
      await page.evaluate(value=>BilikaraKtvRemote.presence(value,true),flagged);
    }
    assert.equal(submits,2);
    assert.equal(await error.isVisible(),true);
    assert.equal(await error.innerText(),dictionary[language]['cast.receiverError.qr_invalid'],`${language}${during?' during':''}: the late frame keeps the newer result`);
    // Rust clearing the code later still retires only its own message.
    await page.evaluate(value=>BilikaraKtvRemote.presence(value,true),frame(4,'authorization_pending'));
    assert.equal(await error.isVisible(),false,`${language} the success frame clears the message`);
  }
});
