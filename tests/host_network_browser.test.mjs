import assert from 'node:assert/strict';
import {mkdirSync, readFileSync} from 'node:fs';
import path from 'node:path';
import {createRequire} from 'node:module';
import test from 'node:test';
import {chromium} from 'playwright';
import {dictionary, idle, openManage} from './cast_browser_support.mjs';

async function screenshot(locator, name) {
  const directory = process.env.BILIKARA_TEST_SCREENSHOT_DIR;
  if (!directory) return;
  mkdirSync(directory, {recursive:true});
  await locator.screenshot({path:path.join(directory, name + '.png'), animations:'disabled'});
}

test('Host access menu refreshes once and accepted network generations recover the signaling socket', async t => {
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({viewport:{width:1440,height:900}});
  await page.addInitScript(() => {
    window.sockets = [];
    window.WebSocket = class extends EventTarget {
      static OPEN = 1;
      readyState = 1;
      frames = [];
      constructor() { super(); sockets.push(this); }
      send(frame) { this.frames.push(JSON.parse(frame)); }
      close() { this.readyState = 3; this.dispatchEvent(new CloseEvent('close', {code:1000})); }
    };
  });
  const qr = createRequire(import.meta.url)('../static/qrcode-generator.js')(0, 'M');
  const url = 'http://192.0.2.1:23456/remote';
  qr.addData(url);
  qr.make();
  const image = 'data:image/svg+xml;base64,' + Buffer.from(qr.createSvgTag()).toString('base64');
  let snapshot = {state_revision:1, revision:1, playback_generation:1, playback_mode:'local',
    playback_program:null, current_item:null, playlist:[], history:[],
    player_settings:{volume_percent:60, muted:false, song_advance_delay_seconds:0, key_shift:0, av_offset_ms:0},
    remote_access:null};
  let releaseRefresh, calls = 0;
  const held = new Promise(resolve => { releaseRefresh = resolve; });
  t.after(() => releaseRefresh());
  await page.route('**/*', async route => {
    const url = new URL(route.request().url());
    if (url.origin === 'https://rtc.kevinx96.icu' && url.pathname === '/v1/rooms') {
      const now = Date.now();
      return route.fulfill({json:{room_id:'R'.repeat(27),created_at:now,expires_at:now+3600000}});
    }
    if (url.origin === 'https://rtc.kevinx96.icu' && route.request().method() === 'DELETE') return route.fulfill({status:204});
    if (url.origin !== 'http://localhost') return route.abort();
    if (url.pathname.startsWith('/api/')) {
      if (url.pathname === '/api/internet-remote/qr') return route.fulfill({json:{ok:true,data:{image}}});
      if (url.pathname === '/api/network/refresh') {
        assert.equal(route.request().method(),'POST');
        calls++;
        await held;
        return route.fulfill({json:{ok:true,data:{network:snapshot.network,remote_access:snapshot.remote_access}}});
      }
      return route.fulfill({json:{ok:true,data:snapshot}});
    }
    const file = url.pathname === '/' ? 'index.html' : url.pathname.slice(1);
    const types = {html:'text/html',js:'text/javascript',css:'text/css',json:'application/json',svg:'image/svg+xml'};
    try { return await route.fulfill({body:readFileSync(new URL('../static/'+file,import.meta.url)),contentType:types[file.split('.').pop()]}); }
    catch { return route.fulfill({status:404,body:''}); }
  });
  await page.goto('http://localhost/');
  await page.waitForFunction(() => state.hasValidStateResponse);
  const menu = page.locator('#remote-mini-popover'), button = page.locator('#host-network-refresh');
  await page.evaluate(() => { document.documentElement.dataset.nativeHost = 'true'; });
  await page.locator('#remote-mini-trigger').click();
  assert.equal(await button.isVisible(),false);
  async function generation(value) {
    snapshot = {...snapshot,revision:snapshot.revision+1,state_revision:snapshot.state_revision+1,
      remote_access:{preferred_url:url,qr_image:image,connected_count:0},
      network:{generation:value,port:{status:'fallback',previous:23455,value:23456}}};
    await page.evaluate(value => {
      if (!acceptHostStateSnapshot(value)) throw Error('Rejected test snapshot');
      render();
    }, snapshot);
  }
  await generation(1);
  assert.equal((await button.boundingBox()).height,32);
  const toast = page.locator('#app-toast');
  assert.equal(await toast.innerText(), await page.evaluate(() => t('network.portFallback',{previous:23455,port:23456})));
  await page.evaluate(() => setAppMessage('later notification'));
  await generation(1);
  assert.equal(await toast.innerText(),'later notification');
  await page.locator('#remote-popover-qr-image').waitFor({state:'visible'});
  const localTitle=menu.locator('.remote-access-entry--local .remote-access-copy-title');
  const titleStyle=()=>localTitle.evaluate(node=>{
    const style=getComputedStyle(node);
    return [style.fontSize,style.fontWeight,style.lineHeight,style.color];
  });
  const expandedTitle=await titleStyle();
  const trigger=page.locator('#remote-mini-trigger');
  await trigger.click();
  await page.mouse.move(0,0);
  await trigger.hover();
  await localTitle.waitFor({state:'visible'});
  assert.deepEqual(await titleStyle(),expandedTitle,'local scan title keeps the expanded hierarchy in hover preview');
  await screenshot(menu,'host-network-preview');
  await trigger.click();
  await screenshot(page.locator('#internet-remote-local-content').locator('..'),'host-network-refresh');
  await button.click();
  await page.waitForFunction(() => document.querySelector('#host-network-refresh').disabled);
  assert.equal(await button.getAttribute('aria-busy'),'true');
  assert.equal(await button.innerText(), await page.evaluate(() => t('network.refreshing')));
  await button.dispatchEvent('click');
  releaseRefresh();
  await idle(page,'#host-network-refresh');
  assert.equal(calls,1);
  assert.equal(await button.isEnabled(),true);
  assert.equal(await button.innerText(),await page.evaluate(() => t('network.refresh')));

  await page.locator('#internet-remote-restart').click();
  await page.waitForFunction(() => sockets.length === 1);
  await generation(1);
  assert.equal(await page.evaluate(() => sockets.length),1);
  await page.evaluate(() => sockets[0].close());
  await generation(2);
  assert.equal(await page.evaluate(() => sockets.length),2);
  await generation(3);
  await generation(4);
  assert.equal(await page.evaluate(() => sockets.length),2);
  await page.waitForFunction(() => sockets.length === 3);
  assert.deepEqual(await page.evaluate(() => sockets.flatMap(s => s.frames)),[]);
  await page.locator('#internet-remote-stop').click();
  await generation(5);
  assert.equal(await page.evaluate(() => sockets.length),3);
});

test('waiting cast keeps both actions available without a room name, then releases them on recovery', async t => {
  const page = await openManage(t,{language:'en'});
  await page.evaluate(() => fixture.update({cast:{phase:'waiting_network',renderers:[],waiting_network:{remaining_ms:600000,attempts:0,limit_ms:600000}}}));
  assert.match(await page.locator('#cast-status').innerText(),/10/);
  await screenshot(page.locator('#cast-modal .cast-card'),'host-network-wait');
  for (const [id, operation] of [['cast-wait-reconnect','retry-now'],['cast-wait-disconnect','disconnect']]) {
    const button = page.locator('#'+id);
    await button.click();
    assert.equal(await button.getAttribute('aria-busy'),'true');
    assert.deepEqual(await page.evaluate(() => fixture.calls.at(-1)),{path:'/api/cast/'+operation,payload:{}});
    await page.evaluate(() => fixture.resolve({operation_id:0}));
    await idle(page,'#'+id);
  }
  await page.evaluate(() => fixture.update({cast:{phase:'idle',waiting_network:null,error_code:'cast_network_wait_expired'}}));
  assert.equal(await page.locator('#cast-wait-actions').isVisible(),false);
  assert.equal(await page.locator('#cast-status').innerText(),dictionary.en['cast.error.cast_network_wait_expired']);
});

test('manual discovery and connections can replace a network wait but not a reconnect backoff', async t => {
  const page = await openManage(t,{language:'en'});
  const cases = [
    ['#cast-discover', 'discover', {}],
    ['[data-cast-connect="two"]', 'connect', {device_key:'two'}],
    // The scan view has no Retry now, so the prepared room keeps its check there.
    ['#cast-submit', 'connect', {address_confirmed:false}],
  ];
  for (const [i, [selector, operation, payload]] of cases.entries()) {
    await page.evaluate(i => fixture.update({
      cast_connection:{connected:false,room_name:'Fixture room',busy:false},
      cast:{phase:'recovering',selected:'one',busy:true,connected:false,operation_id:i,
        auto_reconnect:{attempt:1,limit:3},waiting_network:null}
    }), i);
    if (selector === '#cast-submit') {
      await page.locator('#cast-view-scan').click();
      await idle(page,'#cast-open');
    }
    const button = page.locator(selector);
    assert.ok(await button.isDisabled(), selector);
    await page.evaluate(() => fixture.update({cast:{phase:'waiting_network',busy:false,auto_reconnect:null,
      waiting_network:{remaining_ms:600000,attempts:0,limit_ms:600000}}}));
    assert.ok(await button.isVisible() && await button.isEnabled(), selector);
    assert.ok(await page.locator('[data-cast-device="one"] [data-cast-choice="mode"]').isDisabled());
    await button.click();
    assert.equal(await button.getAttribute('aria-busy'),'true');
    assert.ok(await button.isDisabled());
    await button.evaluate(node => node.click());
    const calls = await page.evaluate(() => fixture.calls);
    assert.equal(calls.length, i+1);
    assert.deepEqual(calls.at(-1), {path:'/api/cast/'+operation, payload});
    const scan = operation === 'discover';
    await page.evaluate(({id,scan}) => {
      fixture.update({cast:{phase:scan?'discovering':'connecting',busy:true,operation_id:id,waiting_network:null},
        cast_connection:{busy:true}});
      fixture.resolve({accepted:true,operation_id:id});
    }, {id:i+1,scan});
    assert.equal(await page.locator('#cast-wait-actions').isVisible(), false);
    assert.equal(await button.getAttribute('aria-busy'),'true');
    assert.ok(await button.isDisabled());
    await page.evaluate(({scan,key}) => fixture.update({
      cast:{phase:scan?'idle':'active',connected:!scan,selected:key,busy:false},
      cast_connection:{connected:!scan,busy:false}
    }), {scan,key:payload.device_key || 'one'});
    await idle(page,selector);
    assert.equal(await button.isEnabled(), true, 'a new search, or the end of the connection');
  }
});

test('a network wait has one action that reconnects and one that ends it', async t => {
  const page = await openManage(t,{language:'en'});
  const visible = () => page.evaluate(() => [...document.querySelectorAll('#cast-wait-reconnect, #cast-wait-disconnect, #cast-cancel-operation, #cast-remove, #cast-submit, [data-cast-connect]')]
    .filter(button => button.getClientRects().length).map(button => button.id || button.dataset.castConnect));
  const wait = selected => page.evaluate(selected => fixture.update({
    cast_connection:{connected:false,room_name:'Fixture room',busy:false},
    cast:{phase:'waiting_network',selected,busy:false,connected:false,waiting_network:{remaining_ms:600000,attempts:0,limit_ms:600000}}
  }), selected);
  await wait('one');
  assert.deepEqual(await visible(), ['cast-wait-reconnect','cast-wait-disconnect','two'], 'another device can still be chosen');
  await wait('two');
  assert.deepEqual(await visible(), ['cast-wait-reconnect','cast-wait-disconnect','one']);
  await page.evaluate(() => fixture.update({cast:{phase:'idle',waiting_network:null}}));
  assert.deepEqual(await visible(), ['one','two','cast-remove','cast-submit'], 'everything returns with the end of the wait');
});

test('network wait allows a gated receiver scan without bypassing authorization', async t => {
  const page = await openManage(t,{platform:'android',width:360,height:740});
  await page.evaluate(() => fixture.update({cast:{phase:'waiting_network',busy:false,
    waiting_network:{remaining_ms:600000},authorization_required:[{device_key:'gated',address:'192.168.0.5:1234'}]}}));
  const button = page.locator('[data-cast-gated-scan]');
  assert.ok(await button.isEnabled());
  assert.ok(await button.isVisible());
  // The mobile fixture already opens the scanner on entering Manage.
  const before = await page.evaluate(() => fixtureScanOpens);
  const busy = await button.evaluate(node => {
    node.click();
    node.click();
    return [node.disabled, node.getAttribute('aria-busy')];
  });
  assert.deepEqual(busy,[true,'true']);
  await idle(page,'[data-cast-gated-scan]');
  assert.equal(await page.evaluate(() => fixtureScanOpens),before+1);
  assert.deepEqual(await page.evaluate(() => fixture.calls),[]);
  assert.equal(await page.locator('[data-cast-gated] [data-cast-connect]').count(),0);
});

test('a retained cast retries in place and starts a fresh connection after its network wait expires', async t => {
  const page = await openManage(t,{language:'en'});
  await page.evaluate(() => fixture.update({
    cast_connection:{room_name:'Fixture room',connected:false},
    cast:{phase:'waiting_network',busy:false,connected:false,waiting_network:{remaining_ms:1000}}
  }));
  const retry = page.locator('#cast-wait-reconnect'), reconnect = page.locator('#cast-submit');
  assert.equal(await reconnect.isVisible(),false);
  await retry.click();
  assert.deepEqual(await page.evaluate(() => fixture.calls),[{path:'/api/cast/retry-now',payload:{}}]);
  await page.evaluate(() => {
    fixture.update({cast:{phase:'recovering',error_code:'cast_network_wait_expired',waiting_network:null,operation_id:1}});
    fixture.resolve({accepted:true,operation_id:1});
  });
  await idle(page,'#cast-wait-reconnect');
  assert.equal(await retry.isVisible(),false);
  assert.equal(await reconnect.innerText(),dictionary.en['cast.reconnect']);
  await reconnect.click();
  assert.deepEqual(await page.evaluate(() => fixture.calls.at(-1)),{path:'/api/cast/connect',payload:{address_confirmed:false}});
  await page.evaluate(() => {
    fixture.update({cast:{phase:'active',connected:true,operation_id:2},cast_connection:{connected:true}});
    fixture.resolve({accepted:true,operation_id:2});
  });
  await idle(page,'#cast-submit');
});

test('recovering without a cleanup error offers neither immediate retry nor a fresh connection', async t => {
  const page = await openManage(t,{language:'en'});
  await page.evaluate(() => fixture.update({
    cast_connection:{room_name:'Fixture room',connected:false},
    cast:{phase:'recovering',error_code:null,busy:false,connected:false}
  }));
  assert.equal(await page.locator('#cast-wait-actions').isVisible(),false);
  assert.notEqual(await page.locator('#cast-open').textContent(),dictionary.en['cast.reconnect']);
  assert.equal(await page.locator('#cast-submit').isEnabled(),false);
});

test('Wi-Fi settings follow Host capability and show Windows switching progress and recovery results', async t => {
  const page = await openManage(t,{language:'en'});
  const field = page.locator('#cast-wifi-settings'), toggle = page.locator('#cast-wifi-toggle');
  await page.locator('#cast-close').click();
  assert.equal(await field.isVisible(),false);
  await page.evaluate(() => fixture.update({network:{switch_capability:'needs_permission'}}));
  assert.equal(await field.isVisible(),true);
  assert.equal(await toggle.isChecked(),false);
  assert.equal(await page.locator('#cast-location-settings').isVisible(),true);
  await page.evaluate(() => fixture.update({network:{switch_capability:'supported'}}));
  await toggle.locator('..').click();
  assert.deepEqual(await page.evaluate(() => fixture.calls.at(-1)),{path:'/api/network/settings',payload:{auto_switch_same_ssid:true}});
  await page.evaluate(() => {
    fixture.update({remote_access:{connected_count:2},network:{switch_capability:'supported',settings:{auto_switch_same_ssid:true}}});
    fixture.resolve({settings:{auto_switch_same_ssid:true}});
  });
  await idle(page,'#cast-wifi-toggle');
  assert.equal(await toggle.isChecked(),true);
  await page.locator('#cast-modal').waitFor({state:'hidden'});
  await screenshot(field.locator('..'),'host-network-switch');
  await page.locator('#cast-open').click();
  assert.match(await page.locator('#cast-switch-warning').innerText(),/2/);
  await page.evaluate(() => fixture.update({network:{switch_capability:'supported',switch:{phase:'searching',attempt:2,total:4}}}));
  assert.match(await page.locator('#cast-switch-status').innerText(),/2 of 4/);
  await page.evaluate(() => fixture.update({network:{switch_capability:'supported',switch:{phase:'done',result:'restore_failed'}}}));
  assert.equal(await page.locator('#cast-switch-status').innerText(),dictionary.en['cast.autoSwitch.restoreFailed']);
  await page.evaluate(() => fixture.update({network:{switch_capability:'supported',switch:{phase:'searching',attempt:1,total:2}}}));
  await page.locator('#cast-close').click();
  assert.equal(await page.evaluate(() => fixture.calls.at(-1).path),'/api/cast/disconnect');
  await page.evaluate(() => { fixture.update({network:{switch_capability:'unsupported'}}); fixture.resolve({operation_id:0}); });
  assert.equal(await field.isVisible(),false);
});

test('360px Android empty discovery shows localized router, same-name and pairing guidance', async t => {
  const page = await openManage(t,{platform:'android',width:360,height:740});
  await page.evaluate(() => {
    window.BilikaraAndroidPlatform = {
      requestWifiDetectionPermission:async () => window.permission,
      openWifiSettings:async () => { window.openedWifi = true; },
      openLocationSettings:async () => { window.openedLocation = true; }
    };
  });
  for (const language of ['zh','en','ja']) {
    await page.evaluate(language => {
      fixture.language(language);
      fixture.update({network:{switch_capability:'unsupported',same_ssid:null},cast:{phase:'idle',renderers:[],authorization_required:[],discovery_outcome:'empty',discovery_hint:'generic'}});
    },language);
    const hint = page.locator('#cast-empty-hint');
    const copy = dictionary[language];
    assert.equal(await hint.innerText(),[copy['cast.emptyHint.generic'],copy['cast.emptyHint.cast_connection']].join(' '));
    await page.evaluate(() => fixture.update({cast:{discovery_hint:'same_ssid_multi_ap'},
      network:{switch_capability:'unsupported',same_ssid:{source:'android_scan',status:'ok',ap_count:3,strongest_band:'5'}}}));
    const message = await hint.innerText();
    assert.ok(message.includes(copy['cast.emptyHint.sameSsid'].replace('{count}','3')));
    assert.ok((await page.locator('#cast-detection-status').innerText()).includes(copy['cast.emptyHint.band'].replace('{band}','5')));
    assert.ok(message.includes(copy['cast.emptyHint.cast_connection']));
    assert.ok(!message.includes(copy['cast.emptyHint.enable']));
    const bounds = await hint.boundingBox();
    assert.ok(bounds.x >= 0 && bounds.x + bounds.width <= 360);
    assert.equal(await hint.evaluate(n => n.scrollWidth <= n.clientWidth),true);
    if (language === 'zh') await screenshot(page.locator('#cast-modal .cast-card'),'host-network-android');
  }
  await page.locator('#cast-open-wifi').click();
  assert.equal(await page.evaluate(() => window.openedWifi),true);
  await page.evaluate(() => fixture.update({cast:{discovery_outcome:'gated_only'}}));
  assert.equal(await page.locator('#cast-empty-hint').isVisible(),false);
  assert.equal(await page.locator('#cast-open-wifi').isVisible(),false);
  await page.evaluate(() => {
    fixture.update({cast:{discovery_outcome:'empty',discovery_hint:'generic'},network:{switch_capability:'unsupported',same_ssid:null}});
    window.permission = {granted:false,can_ask_again:false};
  });
  const detect = page.locator('#cast-detect-wifi'), status = page.locator('#cast-detection-status');
  await detect.click();
  assert.equal(await status.innerText(),dictionary.ja['network.sameSsid.permissionSettings']);
  await page.evaluate(() => { window.permission = {granted:true,location_enabled:false}; });
  await detect.click();
  assert.equal(await status.innerText(),dictionary.ja['network.sameSsid.locationOff']);
  await page.locator('#cast-open-location').click();
  assert.equal(await page.evaluate(() => window.openedLocation),true);
  assert.equal(await page.evaluate(() => fixture.calls.length),0);
  await page.evaluate(() => { window.permission = {granted:true,location_enabled:true}; });
  await detect.click();
  await detect.dispatchEvent('click');
  assert.equal(await detect.getAttribute('aria-busy'),'true');
  assert.deepEqual(await page.evaluate(() => fixture.calls),[{path:'/api/network/same-ssid/detect',payload:{}}]);
  await page.evaluate(() => {
    fixture.update({network:{switch_capability:'unsupported',same_ssid:{status:'throttled',ap_count:3,strongest_band:'5'}}});
    fixture.resolve({accepted:true});
  });
  await idle(page,'#cast-detect-wifi');
  assert.equal(await status.innerText(),dictionary.ja['network.sameSsid.throttled']);
  await page.evaluate(() => {
    fixture.update({network:{switch_capability:'unsupported',same_ssid:null}});
    window.BilikaraAndroidPlatform.requestWifiDetectionPermission = async () => {throw Error('Unsupported platform action');};
  });
  await detect.click();
  assert.equal(await detect.isVisible(), false);
  await page.locator('#cast-close').click();
  assert.equal(await page.locator('#cast-wifi-settings').isVisible(),false);
});
